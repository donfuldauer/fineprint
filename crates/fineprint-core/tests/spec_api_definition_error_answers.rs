// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Really invalid answers that are only noticed after the first check: each is refused, the same
//! question stays open, nothing changes, and the right answer then works with no effect lost
//! (REQ-API-002). Public API only; synthetic cards only.
//!
//! Not here: "a gift is chosen with no opponent left". The match ends when the last opponent
//! leaves, so the public API never asks that question.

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

/// REQ-API-002, REQ-CAST-001, CR 601.2h, 734.1: an ability is on offer although its two costs need
/// the same permanent. Taking it is refused, or reversed as a whole: either way nothing is paid,
/// player 1 keeps priority, and every other action still works.
#[test]
fn req_api_002_a_listed_action_that_is_impossible() {
    let sacrifice = json!({"cost": "SACRIFICE", "selector": of_type("Creature"), "count": lit(1)});
    let twice = json!([{"cost": "COMPOSITE", "costs": [sacrifice, sacrifice]}]);
    let life = json!([{"cost": "PAY_LIFE", "amount": lit(1)}, sacrifice, sacrifice]);
    for cost in [twice, life] {
        let mut l = open(&[
            thing(json!([
                activated("bad", cost, json!([gain(100)])),
                activated("good", json!([tap()]), json!([gain(1)]))
            ])),
            bear("test.bear", json!([])),
        ]);
        l.play(THING);
        l.play("test.bear");
        let it = found(&l.t, "battlefield", THING);
        let bad = R::Activate {
            object: it,
            ability_id: "bad".into(),
        };
        if actions(&l.t).contains(&bad) {
            let q = l.t.request();
            let (e, s) = (&mut l.t.engine, l.t.session);
            if respond(e, s, q.chooser, q.request_id, bad.clone()).is_ok() {
                for _ in 0..20 {
                    if has_priority(&l.t) {
                        break;
                    }
                    let q = l.t.request();
                    l.send(scripted_answer(&q));
                }
            } else {
                l.refused(&bad);
            }
        }
        assert_eq!((stack(&l.t), l.life(), l.counted()), (0, (20, 20), (0, 0)));
        assert_eq!(l.t.count("battlefield", "test.bear"), 1);
        assert_eq!(l.t.request().chooser, P1);
        l.activate(it, "good");
        l.resolve();
        assert_eq!(l.t.life(1), 21);
        l.goes_on();
    }
}

/// REQ-API-002: about 256 cards can be cast in one search. The next cast is refused, the search goes
/// on, and none of the spells is lost.
///
/// Each answer runs the search again from its start, so this takes minutes; run it by name with
/// `--ignored`. It passes before and after #412.
#[test]
#[ignore = "takes about six minutes: every one of 256 casts runs the search again"]
fn req_api_002_more_casts_than_a_search_allows() {
    const FREE: &str = "test.free";
    let permission = fixed(
        "cast.search",
        json!([{"type": "RULE", "kind": "CAST_PERMISSION",
        "action": "CAST", "from": ["LIBRARY"], "duringSearch": true}]),
    );
    let free = card(
        FREE,
        "Sorcery",
        &[],
        "{0}",
        json!([
        {"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}, permission]),
    );
    let search = json!([{"op": "SEARCH_LIBRARY", "player": you(), "count": lit(1),
        "selector": {"zones": ["LIBRARY"]}, "toZone": "HAND"}, gain(1000)]);
    let mut l = open(&[free, ritual("test.search", search)]);
    for _ in 0..258 {
        l.arrange(SandboxCommand::SpawnCard {
            card_def_id: FREE.into(),
            zone: ZoneId::Library(P1),
            position: fineprint_core::zones::Position::Top,
            owner: P1,
            controller: P1,
            face_down: false,
        });
    }
    l.begin("test.search");
    l.advance();
    l.advance();
    let mut casts = 0;
    let mut full = false;
    for _ in 0..1200 {
        let q = l.t.request();
        let action = match &q.payload {
            ChoicePayload::PriorityAction { actions, .. } => actions
                .iter()
                .find(|a| matches!(a, R::InitiateCast { .. }))
                .cloned(),
            _ => None,
        };
        let Some(action) = action else {
            l.advance();
            continue;
        };
        let (e, s) = (&mut l.t.engine, l.t.session);
        if respond(e, s, q.chooser, q.request_id, action.clone()).is_err() {
            l.refused(&action);
            full = true;
            break;
        }
        casts += 1;
    }
    assert!(full && (200..=256).contains(&casts), "{casts} casts");
    // The search ends, and every spell is on the stack.
    for _ in 0..12 {
        if has_priority(&l.t) && l.t.life(1) != 20 {
            break;
        }
        l.advance();
    }
    assert_eq!(
        (l.t.life(1), stack(&l.t), l.counted()),
        (1020, casts, (0, 0))
    );
}
