// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Paying "unless you pay" costs with a mana part and a waterbend part while something resolves,
//! and what counts as waterbending wherever a waterbend cost is paid
//! (REQ-CAST-001, REQ-DSL-014; CR 106.6, 118.12, 118.12a, 601.2g, 701.67a, 701.67c). Synthetic
//! cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, PendingChoiceRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// "You gain 100 life unless you pay `cost`."
fn unless(cost: Value) -> Value {
    json!([{"op": "UNLESS", "payer": you(), "cost": cost, "body": [gain(100)]}])
}
fn waterbend(mana: &str) -> Value {
    json!({"cost": "WATERBEND", "mana": mana})
}
/// The payments, by the ability of the console that demands them.
fn demands() -> [(&'static str, Value); 4] {
    [
        ("mana", json!([mana("{1}")])),
        ("water", json!([waterbend("{1}")])),
        ("both", json!([mana("{1}"), waterbend("{1}")])),
        ("turned", json!([waterbend("{1}"), mana("{1}")])),
    ]
}
/// The amount of mana in a payment.
fn size(id: &str) -> usize {
    if matches!(id, "both" | "turned") {
        2
    } else {
        1
    }
}
fn cards() -> Vec<CardDefinitionDSL> {
    let abilities = demands().map(|(id, cost)| (id, unless(cost)));
    let watch = json!({"kind": "TRIGGERED", "abilityId": "w",
        "trigger": {"mode": "EVENT", "event": {"kind": "WATERBEND"}}, "effect": [gain(1000)]});
    vec![
        console(&abilities),
        card("test.watcher", "Enchantment", &[], "{0}", json!([watch])),
        card("test.trinket", "Artifact", &[], "{0}", json!([])),
        creature("test.bear", 2),
        rock("test.rock", "{C}"),
        card(
            "test.spell",
            "Sorcery",
            &[],
            "{1}",
            json!([{"kind": "SPELL", "abilityId": "run",
            "effect": [gain(5)]}]),
        ),
        card(
            "test.fountain",
            "Artifact",
            &[],
            "{0}",
            json!([activated(
                "go",
                json!([mana("{0}")]),
                json!([
                {"op": "WATERBEND", "cost": [mana("{1}")]}, gain(5)])
            )]),
        ),
        card(
            "test.device",
            "Artifact",
            &[],
            "{0}",
            json!([activated("go", json!([mana("{1}")]), json!([gain(5)]))]),
        ),
    ]
}

/// What a resolution did: whether the cost was paid, whether that was waterbending, and the
/// questions player 1 was asked meanwhile.
struct Outcome {
    paid: bool,
    waterbent: bool,
    asked: Vec<PendingChoiceRequest>,
}

/// How player 1 answers a payment question.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    /// The suggested automatic payment as soon as there is one.
    Automatic,
    /// Every mana ability and object by hand first.
    Manual,
}

/// The board: the watcher, the console and `others`.
fn board(others: &[&str]) -> Table {
    let mut t = game(cards());
    field(&mut t, "test.watcher");
    field(&mut t, CONSOLE);
    for id in others {
        field(&mut t, id);
    }
    t
}
/// The console itself is an artifact: tapped, it cannot help with a waterbend cost.
fn tap_console(t: &mut Table) {
    use fineprint_core::sandbox::{PermanentMutation, SandboxCommand};
    let object = found(t, "battlefield", CONSOLE);
    arrange(
        t,
        SandboxCommand::MutatePermanent {
            object,
            mutations: vec![PermanentMutation::SetTapped(true)],
        },
    );
}

/// Resolves the ability `id` of the console, trying to pay.
fn resolve(t: &mut Table, id: &str, style: Style) -> Outcome {
    let before = t.life(1) - 1;
    let c = found(t, "battlefield", CONSOLE);
    activate(t, c, id);
    finish(t);
    assert_eq!(stack(t), 1);
    let mut asked = vec![];
    for _ in 0..60 {
        if has_priority(t) {
            if stack(t) == 0 {
                let gained = t.life(1) - before;
                assert!([0, 100, 1000].contains(&gained), "{id}: {gained}");
                return Outcome {
                    paid: gained != 100,
                    waterbent: gained == 1000,
                    asked,
                };
            }
            submit(t, R::PassPriority);
            continue;
        }
        let q = t.request();
        asked.push(q.clone());
        let answer = match &q.payload {
            ChoicePayload::PayManaAndCosts {
                auto_pay,
                mana_abilities,
                methods,
                optional,
                ..
            } => {
                let by_hand = !mana_abilities.is_empty() || !methods.is_empty();
                if *auto_pay && (style == Style::Automatic || !by_hand) {
                    R::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    }
                } else if by_hand {
                    R::PayCosts {
                        auto_pay: false,
                        methods: vec![],
                        mana_abilities: mana_abilities.clone(),
                    }
                } else {
                    // By hand there is nothing left to pay with: an incomplete payment.
                    assert!(*optional, "{q:?}");
                    if style == Style::Manual {
                        R::PayCosts {
                            auto_pay: false,
                            methods: vec![],
                            mana_abilities: vec![],
                        }
                    } else {
                        R::DeclineOptionalPayment
                    }
                }
            }
            // Objects to tap: as many as the question allows.
            ChoicePayload::SelectObjectsFromZone { candidates } => R::SubmitObjectSelection {
                objects: candidates
                    .iter()
                    .copied()
                    .take(usize::try_from(q.max).unwrap())
                    .collect(),
            },
            _ => reply(&q, true),
        };
        submit(t, answer);
    }
    panic!("{id} does not resolve: {asked:?}");
}
/// Whether a question of the resolution claims that the pool can pay.
fn claims(o: &Outcome) -> bool {
    o.asked.iter().any(|q| {
        q.validate(&R::Yes).is_ok()
            || matches!(
                q.payload,
                ChoicePayload::PayManaAndCosts { auto_pay: true, .. }
            )
    })
}

/// REQ-CAST-001, REQ-DSL-014, CR 118.12a, 701.67a, 701.67c: unrestricted mana pays every part, and
/// paying a waterbend cost with mana only is waterbending too.
#[test]
fn req_cast_001_unrestricted_mana_pays_every_part() {
    for style in [Style::Automatic, Style::Manual] {
        for (id, _) in demands() {
            let mut t = board(&[]);
            tap_console(&mut t);
            pool(&mut t, units(size(id), &[]));
            let o = resolve(&mut t, id, style);
            assert!(o.paid, "{id} {style:?}: {:?}", o.asked);
            assert_eq!(o.waterbent, id != "mana", "{id} {style:?}");
            assert_eq!(mana_left(&t), 0, "{id} {style:?}");
        }
    }
}

/// REQ-DSL-014, CR 701.67c: control. The watcher sees the payment of a "waterbend {1}" instruction
/// with mana.
#[test]
fn req_dsl_014_watcher_sees_a_waterbend_instruction() {
    let mut t = board(&[]);
    let it = field(&mut t, "test.fountain");
    pool(&mut t, units(1, &[]));
    activate(&mut t, it, "go");
    complete(&mut t);
    assert_eq!(t.life(1), 1025);
}

/// REQ-CAST-001, REQ-DSL-014, CR 601.2h, 602.2b, 701.67a, 701.67c: a waterbend activation cost and a
/// waterbend additional cost of a spell are waterbending too, exactly once for each payment,
/// however it was paid: with mana, by tapping, or both.
#[test]
fn req_dsl_014_waterbend_costs_of_spells_and_abilities_waterbend_once() {
    let mut failures = vec![];
    for is_spell in [false, true] {
        for (amount, tapped) in [(1, 0), (2, 0), (1, 1), (2, 2), (2, 1)] {
            let cost = json!([waterbend(&format!("{{{amount}}}"))]);
            let probe = if is_spell {
                let run = json!({"kind": "SPELL", "abilityId": "run", "effect": [gain(5)]});
                let mut more = fixed(
                    "more",
                    json!([{"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE",
                        "keyword": "EXTRA", "optional": false, "cost": cost}]),
                );
                more["functionsIn"] = json!(["STACK"]);
                card("test.probe", "Sorcery", &[], "{0}", json!([run, more]))
            } else {
                let go = activated("go", cost, json!([gain(5)]));
                card("test.probe", "Enchantment", &[], "{0}", json!([go]))
            };
            let mut all = cards();
            all.push(probe);
            let mut t = game(all);
            field(&mut t, "test.watcher");
            for helper in &["test.trinket", "test.bear"][..tapped] {
                field(&mut t, helper);
            }
            pool(&mut t, units(amount - tapped, &[]));
            if is_spell {
                let it = in_hand(&mut t, "test.probe");
                cast(&mut t, it, "NORMAL");
            } else {
                let it = field(&mut t, "test.probe");
                activate(&mut t, it, "go");
            }
            complete(&mut t);
            let board = t.view()["zones"]["battlefield"].clone();
            let used = board
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["status"]["tapped"] == true)
                .count();
            let result = (t.life(1), used, mana_left(&t));
            // 5 from the spell or ability, 1000 for waterbending once.
            if result != (1025, tapped, 0) {
                failures.push(format!(
                    "spell {is_spell}, {amount} with {tapped} tapped: {result:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// REQ-CAST-001, CR 118.12a, 701.67a: the same with mana made during the payment.
#[test]
fn req_cast_001_mana_abilities_pay_every_part() {
    for (id, _) in demands() {
        let rocks = vec!["test.rock"; size(id)];
        let mut t = board(&rocks);
        tap_console(&mut t);
        let o = resolve(&mut t, id, Style::Manual);
        assert!(o.paid, "{id}: {:?}", o.asked);
        assert_eq!(o.waterbent, id != "mana", "{id}");
    }
}

/// REQ-CAST-001, CR 106.6, 118.12, 118.12a, 701.67a: nothing is cast or activated while an effect
/// resolves, so mana for casting spells or for activating abilities pays neither the mana part nor
/// the waterbend part, by hand or automatically, and no question claims that it can.
#[test]
fn req_cast_001_restricted_mana_pays_no_part() {
    let mut failures = vec![];
    for only in [&["spell"][..], &["ability"], &["spell", "ability"]] {
        for style in [Style::Automatic, Style::Manual] {
            for (id, _) in demands() {
                let mut t = board(&[]);
                tap_console(&mut t);
                pool(&mut t, units(4, only));
                let o = resolve(&mut t, id, style);
                if o.paid || claims(&o) || mana_left(&t) != 4 {
                    failures.push(format!(
                        "{only:?} {style:?} {id}: paid {}, claimed {}, {} left",
                        o.paid,
                        claims(&o),
                        mana_left(&t)
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// REQ-CAST-001, CR 106.6, 118.12a: restricted mana does not even pay one of the two parts beside
/// unrestricted mana for the other.
#[test]
fn req_cast_001_restricted_mana_does_not_help_with_one_part() {
    let mut failures = vec![];
    for only in ["spell", "ability"] {
        for id in ["both", "turned"] {
            for free_first in [true, false] {
                let mut t = board(&[]);
                tap_console(&mut t);
                let mut mixed = units(1, &[]);
                mixed.extend(units(1, &[only]));
                if !free_first {
                    mixed.reverse();
                }
                pool(&mut t, mixed);
                let o = resolve(&mut t, id, Style::Automatic);
                if o.paid || claims(&o) {
                    failures.push(format!("{only} {id}, free first: {free_first}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// REQ-CAST-001, CR 106.6: control. The same restricted mana does pay for what it is made for.
#[test]
fn req_cast_001_restricted_mana_pays_for_its_own_purpose() {
    for (only, casts) in [("spell", true), ("ability", false)] {
        let mut t = board(&[]);
        let spell = in_hand(&mut t, "test.spell");
        let device = field(&mut t, "test.device");
        pool(&mut t, units(1, &[only]));
        assert_eq!(offered(&t, spell), casts, "{only}");
        assert_eq!(ability_offered(&t, device, "go"), !casts, "{only}");
    }
}

/// REQ-CAST-001, REQ-DSL-014, CR 701.67a, 701.67c: untapped artifacts and creatures are tapped for
/// the generic mana of the waterbend part, also beside restricted mana, and that is waterbending.
#[test]
fn req_dsl_014_artifacts_and_creatures_are_tapped_for_the_waterbend_part() {
    for only in [&[][..], &["spell"], &["ability"]] {
        for helper in ["test.trinket", "test.bear"] {
            let mut t = board(&[helper]);
            tap_console(&mut t);
            pool(&mut t, units(1, only));
            // Restricted mana cannot pay it, so tapping is the only way.
            let o = resolve(&mut t, "water", Style::Automatic);
            assert!(o.paid && o.waterbent, "{helper} {only:?}: {:?}", o.asked);
            let tapped = &t.objects("battlefield", helper)[0]["status"]["tapped"];
            if !only.is_empty() {
                assert_eq!(*tapped, true, "{helper} {only:?}");
                assert_eq!(mana_left(&t), 1, "{helper} {only:?}");
            }
        }
    }
}

/// REQ-CAST-001, REQ-DSL-014, CR 701.67a, 701.67b: tapping pays for the waterbend part only: the mana
/// part still needs mana that may be spent on it.
#[test]
fn req_dsl_014_tapping_does_not_pay_the_mana_part() {
    let mut failures = vec![];
    for id in ["both", "turned"] {
        for (only, pays) in [(&[][..], true), (&["spell"], false), (&["ability"], false)] {
            let mut t = board(&["test.trinket", "test.bear"]);
            tap_console(&mut t);
            pool(&mut t, units(1, only));
            let o = resolve(&mut t, id, Style::Automatic);
            if o.paid != pays || o.waterbent != pays {
                failures.push(format!("{id} {only:?}: paid {}", o.paid));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    // Control: without any mana the mana part cannot be paid by tapping.
    let mut t = board(&["test.trinket", "test.bear"]);
    let o = resolve(&mut t, "mana", Style::Automatic);
    assert!(!o.paid);
}
