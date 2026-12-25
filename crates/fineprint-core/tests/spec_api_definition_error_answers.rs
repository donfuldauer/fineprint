// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Really invalid answers that are only noticed after the first check: each is refused, the same
//! question stays open, nothing changes, and the right answer then works with no effect lost
//! (REQ-API-002). Public API only; synthetic cards only.
//!
//! Not here: "a gift is chosen with no opponent left". The match ends when the last opponent
//! leaves, so the public API never asks that question. The limit of a library search is tested
//! in-crate.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::format::preset;
use fineprint_dsl::card::LayoutBehavior;
use support::*;

/// Answers with the default until `stop`.
fn until_question(l: &mut Live, stop: impl Fn(&PendingChoiceRequest) -> bool) {
    for _ in 0..80 {
        let q = l.t.request();
        if stop(&q) {
            return;
        }
        let a = match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => R::SubmitAttackers {
                attacks: attackers.iter().map(|a| (a.0, a.1[0])).collect(),
            },
            _ => scripted_answer(&q),
        };
        l.send(a);
    }
    panic!("the question is not asked: {:?}", l.t.request());
}

/// REQ-API-002, REQ-EVENT-001, CR 615.7: a prevention shield of 4 is divided among two sources
/// that deal 2 and 7. A share of 3 or 4 for the first is refused; a right division prevents 4.
#[test]
fn req_api_002_a_share_above_the_damage_of_a_source() {
    let grown = |id: &str, n: i64| {
        bear(
            id,
            json!([haste(), enters(json!([put_on_self("+1/+1", lit(n))]))]),
        )
    };
    let shield = json!([{"op": "PREVENT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "recipients": foes(), "amount": lit(4)}, gain(1)]);
    for share in [0, 1, 2] {
        let mut l = open(&[
            grown("test.a", 0),
            grown("test.b", 5),
            ritual("test.shield", shield.clone()),
        ]);
        for id in ["test.a", "test.b", "test.shield"] {
            l.play(id);
        }
        until_question(&mut l, |q| {
            matches!(q.payload, ChoicePayload::DivideValue { .. })
        });
        let q = l.t.request();
        let ChoicePayload::DivideValue { total, recipients } = &q.payload else {
            unreachable!()
        };
        assert_eq!((*total, recipients.len()), (4, 2));
        let small = found(&l.t, "battlefield", "test.a");
        let split = |first: u64| R::SubmitDivision {
            assignments: recipients
                .iter()
                .map(|(t, _)| {
                    (
                        *t,
                        if *t == ChoiceTarget::Object(small) {
                            first
                        } else {
                            4 - first
                        },
                    )
                })
                .collect(),
        };
        for wrong in [3, 4] {
            l.refused(&split(wrong));
        }
        l.refused(&R::SubmitDivision {
            assignments: vec![],
        });
        l.send(split(share));
        l.until(2, "PRECOMBAT_MAIN", P2, false);
        assert_eq!((l.life(), l.counted()), ((21, 20 - 9 + 4), (0, 0)));
    }
}

/// An "agenda" with this keyword.
fn agenda(id: &str, word: &str) -> CardDefinitionDSL {
    let mut d = bear(id, json!([keyword("agenda", word, Value::Null)]));
    d.layout = LayoutBehavior::Intrigue;
    d.color_identity = fineprint_dsl::card::ColorBitmask::NONE;
    let f = &mut d.faces[0];
    f.card_types = vec!["Intrigue".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = None;
    d.seal().unwrap()
}

/// REQ-API-002, CR 702.106a: a secretly chosen name that no card has, or the same name twice, is
/// refused; two right names are then stored.
#[test]
fn req_api_002_a_secret_name_that_is_unknown_or_repeated() {
    let agendas = ["test.one", "test.two"];
    let (mut engine, _) = register(&[
        agenda(agendas[0], "HIDDEN_AGENDA"),
        agenda(agendas[1], "DOUBLE_AGENDA"),
        bear("test.bear", json!([])),
    ]);
    let mut config = cfg();
    config.format = preset("intrigue").unwrap();
    config.format.deck.min_main = 15;
    config.format.deck.max_copies = 100;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(FILLER, 20)]); 3];
    config.decks[1].sideboard = deck(&agendas.map(|id| (id, 1))).main;
    let session = start(&mut engine, config, 3);
    let mut l = Live::of(engine, session);
    let mut names = 0;
    while !has_priority(&l.t) {
        let q = l.t.request();
        if q.choice_type != ChoiceType::ChooseCardName {
            l.send(scripted_answer(&q));
            continue;
        }
        assert_eq!(q.chooser, P2);
        names += 1;
        for wrong in ["no such name", "", "TEST.BEAR"] {
            l.refused(&R::SubmitCardName { name: wrong.into() });
        }
        l.refused(&R::PassPriority);
        l.send(R::SubmitCardName {
            name: FILLER.into(),
        });
        let q = l.t.request();
        // The second name of the same object may not repeat the first.
        if names == 2 {
            assert_eq!(q.choice_type, ChoiceType::ChooseCardName);
            l.refused(&R::SubmitCardName {
                name: FILLER.into(),
            });
            l.send(R::SubmitCardName {
                name: "test.bear".into(),
            });
            names += 1;
        }
        assert!(names <= 3, "asked again: {q:?}");
    }
    assert_eq!(names, 3);
    let v = l.t.view();
    let mut stored: Vec<String> = v["zones"]["command"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|o| ["chosenName", "chosenName2"].map(|k| o["memory"][k]["value"].clone()))
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect();
    stored.sort();
    assert_eq!(stored, ["test.bear", FILLER, FILLER]);
    assert_eq!(l.counted(), (0, 0));
}

/// REQ-API-002, CR 103.6: three cards of the opening hand may begin on the battlefield. Once the
/// first is there, the next one's entry exiles the rest of the hand instead, so a third is no longer
/// eligible: that order is refused, and an order in which every action is possible is accepted.
#[test]
fn req_api_002_pregame_cards_that_exclude_each_other() {
    let all = ["test.greedy", "test.plain_a", "test.plain_b"];
    let begins = keyword("begin", "BEGIN_ON_BATTLEFIELD", Value::Null);
    let away = json!({"op": "MOVE", "objects": {"zones": ["HAND"], "pred": "OWNED_BY",
        "player": you()}, "toZone": "EXILE"});
    let mut swap = replacing(
        "swap",
        "ZONE_CHANGE",
        anything(),
        json!([{"op": "INSTEAD", "instructions": [away]}]),
    );
    swap["match"]["filters"] = json!({"to": "BATTLEFIELD"});
    let ask = || {
        let (mut engine, _) = register(&[
            card(all[0], "Artifact", &[], "{99}", json!([begins, swap])),
            card(all[1], "Artifact", &[], "{99}", json!([begins])),
            card(all[2], "Artifact", &[], "{99}", json!([begins])),
        ]);
        let mut config = cfg();
        config.format.deck.min_main = 1;
        config.format.deck.max_copies = 100;
        config.format.deck.max_main = Some(100);
        config.format.starting_hand_size = 3;
        config.format.card_policy.on_unsupported = PolicyAction::Warn;
        config.starting_player = Some(P1);
        config.decks = vec![deck(&all.map(|id| (id, 1))), deck(&[(FILLER, 10)])];
        let session = start(&mut engine, config, 7);
        let mut l = Live::of(engine, session);
        until_question(&mut l, |q| q.choice_type == ChoiceType::PregameAction);
        l
    };
    let ids = |l: &Live| {
        let hand = &l.t.view()["zones"]["hands"]["PLAYER_1"];
        all.map(|id| {
            let card = hand
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["cardDefId"] == id)
                .unwrap();
            let id = card["objectId"]
                .as_str()
                .unwrap()
                .trim_start_matches("OBJ_")
                .to_owned();
            ObjectId::new(id.parse().unwrap())
        })
    };
    let pick = |objects: &[ObjectId]| R::SubmitPregame {
        objects: objects.to_vec(),
    };
    // The right order, and what is on the battlefield and in exile afterwards.
    for (order, there, gone) in [
        (vec![1, 2, 0], 3, 0),
        (vec![1, 0, 2], 2, 1),
        (vec![0], 1, 0),
    ] {
        let mut l = ask();
        let cards = ids(&l);
        l.refused(&pick(&cards));
        l.refused(&pick(&[cards[0], cards[2], cards[1]]));
        l.refused(&pick(&[cards[1], cards[1]]));
        l.refused(&pick(&[ObjectId::new(9999)]));
        l.send(pick(&order.iter().map(|i| cards[*i]).collect::<Vec<_>>()));
        let count = |zone: &str| all.iter().map(|id| l.t.count(zone, id)).sum::<usize>();
        assert_eq!(
            (count("battlefield"), count("exile")),
            (there, gone),
            "{order:?}"
        );
        until_question(&mut l, |q| q.choice_type == ChoiceType::PriorityAction);
        assert_eq!(l.counted(), (0, 0));
    }
}

// ---------------------------------------------------------------------------------------------
// Actions that can't be carried out.

const BEAR: &str = "test.bear";
const GIANT: &str = "test.giant";
const DORK: &str = "test.dork";

fn sacrifice(what: Value) -> Value {
    json!({"cost": "SACRIFICE", "selector": what, "count": lit(1)})
}
fn tap_creature() -> Value {
    json!({"cost": "TAP_OBJECTS", "selector": of_type("Creature"), "count": lit(1)})
}
fn pay_life(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": lit(n)})
}
/// "`cost`: Add {C}."
fn mana_ability(id: &str, cost: Value) -> Value {
    let effect = json!([{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
        "params": {"mana": "{C}"}}]);
    let mut a = activated(id, cost, effect);
    a["isManaAbility"] = json!(true);
    a
}
fn activation(object: ObjectId, id: &str) -> R {
    R::Activate {
        object,
        ability_id: id.into(),
    }
}
/// What the players and the public zones look like, without the hash.
fn board(l: &Live) -> Value {
    let v = l.t.view();
    json!([v["zones"], v["players"], v["turnInfo"]])
}
/// The ability `good` ("pay 1 life: gain 3 life") works, and the match goes on.
#[track_caller]
fn good_works(l: &mut Live, it: ObjectId) {
    let life = l.t.life(1);
    l.activate(it, "good");
    assert_eq!((stack(&l.t), l.t.life(1)), (1, life - 1));
    l.resolve();
    assert_eq!((l.t.life(1), l.counted()), (life + 2, (0, 0)));
    l.goes_on();
}
fn good() -> Value {
    activated("good", json!([pay_life(1)]), json!([gain(3)]))
}

const TITAN: &str = "test.titan";

/// Two creatures are sacrificed for the first cost and a large one for the second.
fn two_and_a_large_one() -> Value {
    let mut two = sacrifice(of_type("Creature"));
    two["count"] = lit(2);
    json!([two, sacrifice(within("BATTLEFIELD", power("GE", lit(3))))])
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h, 734.1, 734.2: abilities that are on offer and then can't
/// be paid for, because the first payment, or what the player picks for it, takes away what the
/// second one needs. The engine accepts the action in every case and reverses it as a whole; it
/// refuses none of them. Nothing is paid, player 1 has priority, no fault is reported, and every
/// action offered before is offered again.
#[test]
fn req_cast_001_an_offered_activation_that_proves_impossible_is_reversed() {
    let creature = || of_type("Creature");
    // "If a creature or an enchantment would be put into a graveyard, exile all of them instead."
    let either = json!({"op": "OR", "conditions": [has_type("Creature"), has_type("Enchantment")]});
    let mut sweep = replacing(
        "sweep",
        "ZONE_CHANGE",
        either.clone(),
        json!([{"op": "INSTEAD", "instructions": [
            {"op": "MOVE", "objects": within("BATTLEFIELD", either), "toZone": "EXILE"}]}]),
    );
    sweep["match"]["filters"] = json!({"to": "GRAVEYARD"});
    let sweeper = || card("test.sweeper", "Artifact", &[], "{0}", json!([sweep]));
    let aura = card("test.enchantment", "Enchantment", &[], "{0}", json!([]));
    let small = || bear(BEAR, json!([]));
    let giant = || support::creature(GIANT, 5);
    let titan = || support::creature(TITAN, 5);
    let dork = bear(DORK, json!([haste(), mana_ability("make", json!([tap()]))]));

    // The cost, the board, the number of questions, and what is picked or tapped for mana.
    let cases = [
        (
            "each sacrifice exiles what the other one needs",
            json!([sacrifice(creature()), sacrifice(of_type("Enchantment"))]),
            vec![sweeper(), small(), aura],
            0,
            "",
        ),
        (
            "the same with a choice of the first one",
            json!([sacrifice(creature()), sacrifice(creature())]),
            vec![sweeper(), small(), giant()],
            1,
            BEAR,
        ),
        (
            "both large creatures are given to the first cost",
            two_and_a_large_one(),
            vec![small(), giant(), titan()],
            2,
            "test.giant test.titan",
        ),
        (
            "the only creature is tapped for mana",
            json!([mana("{1}"), tap_creature()]),
            vec![dork, rock("test.rock", "{C}")],
            2,
            DORK,
        ),
    ];
    each_case(
        cases.map(|(name, cost, cards, asked, pick)| (name.to_owned(), (cost, cards, asked, pick))),
        |(cost, cards, asked, pick)| {
            let mut all = cards.clone();
            all.push(thing(json!([
                activated("bad", cost, json!([gain(100)])),
                good()
            ])));
            let mut l = open(&all);
            for c in &all {
                l.play(&c.card_def_id);
            }
            let it = found(&l.t, "battlefield", THING);
            let bad = activation(it, "bad");
            let offers = actions(&l.t);
            assert!(offers.contains(&bad), "not offered: {offers:?}");
            let before = board(&l);

            l.send(bad.clone());
            let mut questions = 0;
            while !has_priority(&l.t) {
                questions += 1;
                assert!(questions <= asked, "asked: {:?}", l.t.request());
                let picked = || {
                    let names = pick.split(' ');
                    let ids = names.map(|name| found(&l.t, "battlefield", name));
                    ids.collect::<Vec<_>>()
                };
                let a = match l.t.request().payload {
                    ChoicePayload::SelectObjectsFromZone { candidates } => {
                        let objects = picked();
                        assert!(objects.iter().all(|id| candidates.contains(id)));
                        R::SubmitObjectSelection { objects }
                    }
                    ChoicePayload::OrderCards { .. } => l.t.request().default_on_timeout,
                    // The mana is there: the payment as proposed.
                    ChoicePayload::PayManaAndCosts { auto_pay: true, .. } => {
                        l.t.request().default_on_timeout
                    }
                    ChoicePayload::PayManaAndCosts { mana_abilities, .. } => {
                        let source = mana_abilities.into_iter().find(|a| picked() == [a.0]);
                        R::PayCosts {
                            auto_pay: false,
                            methods: vec![],
                            mana_abilities: vec![source.expect("a source of mana")],
                        }
                    }
                    other => panic!("{other:?}"),
                };
                l.send(a);
            }
            assert_eq!(questions, asked);
            assert_eq!(l.t.request().chooser, P1);
            assert_eq!((stack(&l.t), l.life(), l.counted()), (0, (20, 20), (0, 0)));
            assert_eq!(board(&l), before, "something was paid");
            assert_eq!(actions(&l.t), offers);
            good_works(&mut l, it);
        },
    );
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h, 734.1: the same action can be taken again with a pick
/// that leaves enough for the second cost, and is then paid and carried out.
#[test]
fn req_cast_001_a_reversed_activation_can_be_redone() {
    let mut l = open(&[
        bear(BEAR, json!([])),
        support::creature(GIANT, 5),
        support::creature(TITAN, 5),
        thing(json!([activated(
            "bad",
            two_and_a_large_one(),
            json!([gain(100)])
        )])),
    ]);
    for id in [BEAR, GIANT, TITAN, THING] {
        l.play(id);
    }
    let it = found(&l.t, "battlefield", THING);
    for (picks, on_stack, left) in [([GIANT, TITAN], 0, 1), ([BEAR, GIANT], 1, 0)] {
        l.send(activation(it, "bad"));
        let objects = picks.map(|id| found(&l.t, "battlefield", id)).to_vec();
        l.send(R::SubmitObjectSelection { objects });
        while let ChoicePayload::OrderCards { .. } = l.t.request().payload {
            l.send(l.t.request().default_on_timeout);
        }
        assert!(has_priority(&l.t));
        assert_eq!(stack(&l.t), on_stack, "{picks:?}");
        for id in [BEAR, GIANT, TITAN] {
            assert_eq!(l.t.count("battlefield", id), left, "{picks:?}: {id}");
        }
    }
    l.resolve();
    assert_eq!((l.t.life(1), l.counted()), (120, (0, 0)));
    l.goes_on();
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h: an ability whose costs can each be paid alone, but not
/// together, is not on offer. Taking it all the same is refused with nothing changed, and the
/// ability next to it works.
///
/// No offered action was found that the engine refuses: the offered ones that prove impossible are
/// accepted and then reversed (see above), and no mana ability with such costs is on offer. So the
/// refusal of an action that is on offer is not covered here; it is tested in-crate.
#[test]
fn req_api_002_costs_that_exclude_each_other_are_not_offered() {
    let creature = || sacrifice(of_type("Creature"));
    let counter = json!({"cost": "REMOVE_COUNTERS", "from": itself(), "kind": "charge",
        "amount": lit(1)});
    let back = json!({"cost": "RETURN_TO_HAND", "selector": itself()});
    let discard = json!({"cost": "DISCARD", "selector": {"zones": ["HAND"]}, "count": lit(1)});
    let own = || sacrifice(itself());
    // The costs, and whether the ability is a mana ability.
    let cases = [
        ("one creature twice", vec![creature(), creature()], false),
        (
            "life and one creature twice",
            vec![pay_life(1), creature(), creature()],
            false,
        ),
        ("more life than there is", vec![pay_life(11); 2], false),
        ("one tap twice", vec![tap(); 2], false),
        ("itself twice", vec![own(), own()], false),
        ("itself in two ways", vec![own(), back], false),
        ("one counter twice", vec![counter.clone(), counter], false),
        ("one hand card twice", vec![discard.clone(), discard], false),
        ("its own mana and its tap", vec![mana("{1}"), tap()], false),
        ("mana: one tap twice", vec![tap(); 2], true),
        ("mana: itself twice", vec![own(), own()], true),
    ];
    each_case(
        cases.map(|(name, costs, makes)| (name.to_owned(), (costs, makes))),
        |(costs, makes)| {
            let ability = |id: &str, cost: Value| {
                if makes {
                    mana_ability(id, cost)
                } else {
                    activated(id, cost, json!([gain(100)]))
                }
            };
            let counted = json!([{"op": "MODIFY_EVENT",
                "set": {"counterKind": "charge", "counterCount": 1}}]);
            let mut abilities = vec![
                ability("bad", json!(costs)),
                ability("whole", json!([{"cost": "COMPOSITE", "costs": costs}])),
                good(),
                mana_ability("make", json!([tap()])),
                replacing("counter", "ENTERS", itself(), counted),
            ];
            for (n, cost) in costs.iter().enumerate() {
                abilities.push(ability(&format!("part{n}"), json!([cost])));
            }
            let mut l = open(&[thing(json!(abilities)), bear(BEAR, json!([]))]);
            l.play(BEAR);
            l.play(THING);
            let it = found(&l.t, "battlefield", THING);
            let offers = actions(&l.t);
            for n in 0..costs.len() {
                let part = activation(it, &format!("part{n}"));
                assert!(offers.contains(&part), "part {n} alone: {offers:?}");
            }
            for id in ["bad", "whole"] {
                assert!(!ability_offered(&l.t, it, id), "{id}: {offers:?}");
                l.refused(&activation(it, id));
            }
            assert_eq!(actions(&l.t), offers);
            assert_eq!(l.t.count("battlefield", BEAR), 1);
            good_works(&mut l, it);
        },
    );
}
