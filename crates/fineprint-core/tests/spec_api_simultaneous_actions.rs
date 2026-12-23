// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live matches in which every player mills, discards, sacrifices or is dealt damage at once
//! (REQ-EVENT-001, REQ-EVENT-002, REQ-ZONE-001, REQ-CORE-001; CR 101.4, 608.2e, 608.2f), and
//! "one or more" triggers that count once per batch or, with `batchBy: "PLAYER"`, once per
//! affected player (CR 603.2c, 700.1). Black-box: written from the #381 brief only.
//!
//! Every script runs with each seat active, and again (player 2 active) with a save, a restore
//! into a new engine and a refused answer at every prompt from the first cast on.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const WATCH: &str = "test.simultaneous_watch";
const ACT: &str = "test.simultaneous_act";

/// A free synthetic card with `abilities`.
fn free_card(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes = vec![];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    d.seal().expect("seal")
}

/// What one match showed.
#[derive(Debug, PartialEq)]
struct Outcome {
    /// The omniscient state once the script has resolved.
    state: Value,
    /// Every question other than priority.
    asked: Vec<PendingChoiceRequest>,
    /// The active player's position in `players`.
    active: usize,
}

impl Outcome {
    /// The life of the active player, then of the other one.
    fn life(&self) -> [i64; 2] {
        [self.active, 1 - self.active]
            .map(|i| self.state["players"][i]["life"].as_i64().expect("life"))
    }
    /// The number of cards in `zone` of the active player, then of the other one.
    fn zone(&self, zone: &str) -> [usize; 2] {
        [self.active, 1 - self.active].map(|i| {
            self.state["zones"][zone][format!("PLAYER_{}", i + 1)]
                .as_array()
                .expect("a zone")
                .len()
        })
    }
    /// The rule and chooser of every question other than priority; the active player is 0.
    fn questions(&self) -> Vec<(&str, usize)> {
        self.asked
            .iter()
            .map(|q| {
                let i = usize::from(q.chooser != PlayerId::new(self.active as u64 + 1));
                (q.reason.cr.as_str(), i)
            })
            .collect()
    }
}

/// The id of the card `name` in the hand of player `seat`.
fn in_hand(state: &Value, seat: u64, name: &str) -> String {
    state["zones"]["hands"][format!("PLAYER_{seat}")]
        .as_array()
        .expect("a hand")
        .iter()
        .find(|c| c["cardDefId"] == name)
        .unwrap_or_else(|| panic!("{name} is not in hand"))["objectId"]
        .as_str()
        .expect("an id")
        .to_owned()
}

/// Player `seat` starts and casts, in turn 1, an artifact with the ability `watch` (unless
/// null), then a sorcery with the effect `act`; `choose` may answer a question. Each player has
/// a library of three cards and a hand of five before casting.
fn play(
    watch: &Value,
    act: &Value,
    seat: u64,
    restore: bool,
    choose: &dyn Fn(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> Outcome {
    let abilities = if watch.is_null() {
        json!([])
    } else {
        json!([watch])
    };
    let cards = vec![
        free_card(WATCH, "Artifact", abilities),
        free_card(
            ACT,
            "Sorcery",
            json!([{"kind":"SPELL","abilityId":"run","effect":act}]),
        ),
    ];
    let active = PlayerId::new(seat);
    let mut config = cfg();
    config.starting_player = Some(active);
    config.format.starting_hand_size = 5;
    config.format.deck.max_copies = 4;
    config.decks = vec![deck(&[(WATCH, 4), (ACT, 4)]); 2];
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut s = start(&mut engine, config, 78);
    let mut script = [WATCH, ACT].into_iter().peekable();
    let mut asked = vec![];
    for _ in 0..200 {
        let req = pending(&engine, s).expect("a decision");
        let priority = matches!(req.payload, ChoicePayload::PriorityAction { .. });
        let state = if priority {
            json!(engine.get_omniscient_state(s).expect("state"))
        } else {
            Value::Null
        };
        let open = priority && state["zones"]["stack"] == json!([]);
        let mut answer = scripted_answer(&req);
        if !priority {
            answer = choose(&req).unwrap_or(answer);
            if !matches!(req.payload, ChoicePayload::MulliganDecision { .. }) {
                asked.push(req.clone());
            }
        } else if open && req.chooser == active {
            let Some(name) = script.peek() else {
                assert_eq!(state["turnInfo"]["turnNumber"], 1);
                let active = seat as usize - 1;
                return Outcome {
                    state,
                    asked,
                    active,
                };
            };
            let id = in_hand(&state, seat, name);
            if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
                && let Some(cast) = actions.iter().find(|a| {
                    matches!(a, ChoiceResponse::InitiateCast { object, .. }
                        if id == format!("OBJ_{}", object.get()))
                })
            {
                answer = cast.clone();
                script.next();
            }
        }
        // From the first cast on: nothing under test has happened before it.
        if restore && script.len() < 2 {
            s = reload(&mut engine, s, &req);
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("the script does not resolve: {act}");
}

/// Refuses an illegal answer, then replaces the engine by a new one restored from its save.
fn reload(
    engine: &mut RulesEngine,
    s: MatchSessionId,
    req: &PendingChoiceRequest,
) -> MatchSessionId {
    let before = bytes(engine, s);
    let invalid = if req.validate(&ChoiceResponse::PassPriority).is_ok() {
        ChoiceResponse::Yes
    } else {
        ChoiceResponse::PassPriority
    };
    let bad = respond(engine, s, req.chooser, req.request_id, invalid);
    assert!(matches!(bad, Err(ApiError::IllegalResponse(_))), "{bad:?}");
    let mut restored = RulesEngine::new();
    let s = restored.deserialize_state(&before).expect("restore");
    assert_eq!(pending(&restored, s).as_ref(), Some(req));
    assert_eq!(before, bytes(&restored, s));
    *engine = restored;
    s
}

/// Runs the script for both seats and checks each outcome; with player 2 active (never the
/// lowest seat) the reloading match must give the same outcome. A reload costs a replay of the
/// match so far, so one seat keeps the file fast.
fn check_with(
    watch: &Value,
    act: &Value,
    choose: &dyn Fn(&PendingChoiceRequest) -> Option<ChoiceResponse>,
    assertions: impl Fn(&Outcome),
) {
    for seat in [1, 2] {
        let o = play(watch, act, seat, false, choose);
        if seat == 2 {
            let reloaded = play(watch, act, seat, true, choose);
            assert_eq!(o, reloaded, "a reload changes the match");
        }
        assertions(&o);
    }
}

fn check(watch: &Value, act: &Value, assertions: impl Fn(&Outcome)) {
    check_with(watch, act, &|_| None, assertions);
}

// =============================================================================================
// Scripts
// =============================================================================================

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn opponent() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}
fn that_player() -> Value {
    json!({"ref":"THAT_PLAYER"})
}
fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn gain(player: Value, n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":player,"amount":lit(n)})
}
fn lose(player: Value, n: i64) -> Value {
    json!({"op":"LOSE_LIFE","player":player,"amount":lit(n)})
}
fn mill(player: Value, n: i64) -> Value {
    json!({"op":"MILL","player":player,"count":lit(n)})
}
fn discard(player: Value, n: i64) -> Value {
    json!({"op":"DISCARD","player":player,"count":lit(n)})
}
fn tokens(player: Value, n: i64) -> Value {
    json!({"op":"CREATE_TOKEN","controller":player,"count":lit(n),
        "inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],
            "power":4,"toughness":4}})
}
fn damage(recipients: Value, n: i64) -> Value {
    json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":recipients,"amount":lit(n)})
}

/// A "one or more" matcher on `kind`, grouped by player or not.
fn one_or_more(kind: &str, by_player: bool) -> Value {
    let mut m = json!({"kind":kind,"batch":"ONE_OR_MORE"});
    if by_player {
        m["batchBy"] = json!("PLAYER");
    }
    m
}
fn triggered(event: Value, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":"w","trigger":{"mode":"EVENT","event":event},
        "effect":[effect]})
}
fn delayed(event: Value, one_shot: bool, effect: Value) -> Value {
    json!({"op":"CREATE_DELAYED_TRIGGER","trigger":{"mode":"EVENT","event":event},
        "oneShot":one_shot,"effect":[effect]})
}

/// `kind`, an effect in which every player does it (each player two events where possible), and
/// the life every player loses to that effect itself.
fn each_player_actions() -> Vec<(&'static str, Value, i64)> {
    let sacrifice = json!({"op":"SACRIFICE","player":everyone(),"selector":creatures(),
        "count":lit(2)});
    vec![
        ("MILLED", json!([mill(everyone(), 2)]), 0),
        ("DISCARDED", json!([discard(everyone(), 2)]), 0),
        (
            "SACRIFICED",
            json!([tokens(you(), 2), tokens(opponent(), 2), sacrifice]),
            0,
        ),
        ("DAMAGE_DEALT", json!([damage(everyone(), 3)]), 3),
    ]
}

// =============================================================================================
// One simultaneous event
// =============================================================================================

/// The issue's reproduction script: a lasting delayed trigger on "one or more cards milled",
/// then a mill of one card.
fn watched(player: Value) -> Value {
    json!([
        delayed(one_or_more("MILLED", false), false, gain(you(), 1)),
        mill(player, 1),
    ])
}

/// REQ-EVENT-002, CR 603.2c. Control: one player milling triggers the watcher once.
#[test]
fn one_player_mills_once() {
    check(&Value::Null, &watched(you()), |o| {
        assert_eq!(o.life(), [21, 20]);
        assert_eq!(o.zone("libraries"), [2, 3]);
    });
}

/// REQ-EVENT-001, REQ-EVENT-002, CR 101.4, CR 608.2f, CR 603.2c: one simultaneous mill triggers
/// it once.
#[test]
fn each_player_mill_is_one_event() {
    check(&Value::Null, &watched(everyone()), |o| {
        assert_eq!(o.life(), [21, 20]);
        assert_eq!(o.zone("libraries"), [2, 2]);
    });
}

/// REQ-EVENT-001, REQ-EVENT-002, CR 603.2c, CR 700.1, CR 101.4: "one or more cards are put into
/// graveyards" sees one event in an each-player mill, discard and sacrifice.
#[test]
fn put_into_graveyards_triggers_once_for_each_player_actions() {
    let watch = triggered(one_or_more("PUT_INTO_GRAVEYARD", false), gain(you(), 1));
    // The sorcery itself is put into a graveyard after its effect: one more event.
    check(&watch, &json!([gain(you(), 0)]), |o| {
        assert_eq!(o.life(), [21, 20], "control: only the sorcery");
    });
    for (kind, act, _) in each_player_actions() {
        if kind != "DAMAGE_DEALT" {
            check(&watch, &act, |o| assert_eq!(o.life(), [22, 20], "{kind}"));
        }
    }
}

/// REQ-EVENT-001, REQ-DSL-010, CR 121.2, CR 121.2c: draws stay one card per event, and an
/// explicit FOR_EACH over the players stays one event per iteration.
#[test]
fn draws_and_for_each_stay_sequential() {
    let draw = json!([{"op":"DRAW","player":everyone(),"count":lit(2)}]);
    let watch = |kind| triggered(one_or_more(kind, false), gain(you(), 1));
    check(&watch("DRAWN"), &draw, |o| assert_eq!(o.life(), [24, 20]));

    let each = json!([{"op":"FOR_EACH","iterator":everyone(),"bind":"$p",
        "body":[mill(json!({"ref":"BOUND","var":"$p"}), 2)]}]);
    check(&watch("MILLED"), &each, |o| {
        assert_eq!(o.life(), [22, 20]);
        assert_eq!(o.zone("libraries"), [1, 1]);
    });
    check(&watch("MILLED"), &json!([mill(everyone(), 2)]), |o| {
        assert_eq!(o.life(), [21, 20], "control: one instruction, one event");
    });
}

/// REQ-ZONE-001, REQ-CORE-001, CR 101.4, CR 404.3, CR 701.9b: in an each-player discard both
/// players choose before either orders their graveyard, the active player first; an each-player
/// mill asks only for the orders, the active player first.
#[test]
fn choices_then_orders_are_asked_in_apnap_order() {
    check(&Value::Null, &json!([discard(everyone(), 2)]), |o| {
        let q = o.questions();
        assert_eq!(q.len(), 4, "{q:?}");
        assert_eq!(q.iter().map(|q| q.1).collect::<Vec<_>>(), [0, 1, 0, 1]);
        assert_eq!(q[2..], [("CR 404.3", 0), ("CR 404.3", 1)]);
        for q in &o.asked[..2] {
            assert!(matches!(
                q.payload,
                ChoicePayload::SelectObjectsFromZone { .. }
            ));
        }
        // The active player has cast two of their five cards.
        assert_eq!(o.zone("hands"), [1, 3]);
        assert_eq!(o.zone("graveyards"), [3, 2]);
    });
    check(&Value::Null, &json!([mill(everyone(), 2)]), |o| {
        assert_eq!(o.questions(), [("CR 404.3", 0), ("CR 404.3", 1)]);
        assert_eq!(o.zone("graveyards"), [3, 2]);
    });
}

// =============================================================================================
// batchBy PLAYER
// =============================================================================================

/// REQ-EVENT-002, CR 603.2c, CR 700.1, CR 701.9a, CR 701.17b, CR 701.21a, CR 120.3a: with
/// `batchBy` an ability triggers once per affected player, two events of one player counting
/// once; without it, once for the batch.
#[test]
fn batch_by_player_triggers_once_per_affected_player() {
    for (kind, act, loss) in each_player_actions() {
        for (by_player, triggers) in [(true, 2), (false, 1)] {
            let watch = triggered(one_or_more(kind, by_player), gain(you(), 10));
            check(&watch, &act, |o| {
                assert_eq!(
                    o.life(),
                    [20 - loss + 10 * triggers, 20 - loss],
                    "{kind} by player: {by_player}"
                );
            });
        }
    }
}

/// REQ-EVENT-002, CR 603.2c: THAT_PLAYER is the player of the trigger's own group: every player
/// is affected once, and only the affected player when just one is.
#[test]
fn batch_by_player_that_player_is_the_player_of_the_group() {
    for (kind, act, loss) in each_player_actions() {
        let watch = triggered(one_or_more(kind, true), lose(that_player(), 1));
        check(&watch, &act, |o| {
            assert_eq!(o.life(), [19 - loss, 19 - loss], "{kind}");
        });
    }
    let watch = |kind| triggered(one_or_more(kind, true), lose(that_player(), 1));
    for (kind, act, want) in [
        ("MILLED", mill(opponent(), 2), [20, 19]),
        ("MILLED", mill(you(), 2), [19, 20]),
        ("DISCARDED", discard(opponent(), 1), [20, 19]),
        ("DAMAGE_DEALT", damage(opponent(), 3), [20, 16]),
    ] {
        check(&watch(kind), &json!([act]), |o| {
            assert_eq!(o.life(), want, "{kind}");
        });
    }
}

/// REQ-EVENT-002, CR 603.2c, CR 701.17b: a player who mills nothing is not affected.
#[test]
fn batch_by_player_skips_a_player_who_mills_nothing() {
    let watch = triggered(one_or_more("MILLED", true), lose(that_player(), 1));
    // The opponent's library is empty before the each-player mill; that first mill is one event
    // of its own.
    let act = json!([mill(opponent(), 9), mill(everyone(), 9)]);
    check(&watch, &act, |o| {
        assert_eq!(o.zone("libraries"), [0, 0]);
        assert_eq!(o.life(), [19, 19], "one trigger each");
    });
}

/// REQ-EVENT-002, CR 603.2c, CR 120.3a: a captured recipient is the group's player, with a
/// filter on the recipient and a subject filter on the source.
#[test]
fn batch_by_player_captures_the_recipient_of_the_group() {
    let mut event = one_or_more("DAMAGE_DEALT", true);
    event["filters"] = json!({"recipient":{"pred":"IS_PLAYER"}});
    event["bind"] = json!({"recipient":"$P"});
    let bound = json!({"ref":"BOUND","var":"$P"});
    check(
        &triggered(event.clone(), lose(bound.clone(), 1)),
        &json!([damage(everyone(), 3)]),
        |o| assert_eq!(o.life(), [16, 16]),
    );
    for (kind, triggers) in [("Sorcery", 1), ("Artifact", 0)] {
        let mut event = event.clone();
        event["subject"] = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":kind}});
        check(
            &triggered(event, lose(bound.clone(), 1)),
            &json!([damage(everyone(), 3)]),
            |o| assert_eq!(o.life(), [17 - triggers; 2], "source is a {kind}"),
        );
    }
}

/// REQ-EVENT-002, CR 603.2c: damage to permanents only affects no player: with `batchBy` the
/// ability does not trigger, without it once for the batch.
#[test]
fn batch_by_player_ignores_damage_to_permanents() {
    let act = json!([
        tokens(you(), 1),
        tokens(opponent(), 1),
        damage(creatures(), 1)
    ]);
    for (by_player, life) in [(true, 20), (false, 21)] {
        let watch = triggered(one_or_more("DAMAGE_DEALT", by_player), gain(you(), 1));
        check(&watch, &act, |o| assert_eq!(o.life(), [life, 20]));
    }
}

/// REQ-EVENT-002, CR 603.2c: an intervening "if" about THAT_PLAYER is checked for each
/// group's own player.
#[test]
fn batch_by_player_intervening_if_about_that_player() {
    let mut watch = triggered(one_or_more("MILLED", true), lose(that_player(), 1));
    watch["interveningIf"] = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"PLAYER_ATTR":{"ref":"THAT_PLAYER","attr":"LIFE"}},"rhs":lit(22)});
    for (rich, want) in [
        (you(), [24, 20]),
        (opponent(), [20, 24]),
        (everyone(), [24, 24]),
    ] {
        let act = json!([gain(rich, 5), mill(everyone(), 2)]);
        check(&watch, &act, |o| assert_eq!(o.life(), want));
    }
    check(&watch, &json!([mill(everyone(), 2)]), |o| {
        assert_eq!(o.life(), [20, 20]);
    });
}

/// REQ-EVENT-002, CR 603.2c, CR 101.4: with a limit of once each turn only the first player in
/// batch order, the active player, triggers it.
#[test]
fn batch_by_player_limit_takes_the_first_player_of_the_batch() {
    for kind in ["MILLED", "DISCARDED"] {
        let mut watch = triggered(one_or_more(kind, true), lose(that_player(), 1));
        watch["limit"] = json!({"perTurn":1});
        let act = json!([
            mill(everyone(), 2),
            discard(everyone(), 1),
            mill(everyone(), 1)
        ]);
        check(&watch, &act, |o| assert_eq!(o.life(), [19, 20], "{kind}"));
    }
}

/// REQ-EVENT-002, CR 603.7b, CR 603.2c: a delayed trigger that lasts triggers for every
/// affected player.
#[test]
fn batch_by_player_lasting_delayed_trigger_triggers_per_player() {
    let act = json!([
        delayed(one_or_more("MILLED", true), false, lose(that_player(), 1)),
        mill(everyone(), 2),
        mill(opponent(), 1),
    ]);
    check(&Value::Null, &act, |o| assert_eq!(o.life(), [19, 18]));
}

/// REQ-EVENT-002, CR 603.7b: a delayed trigger without a stated duration triggers once; when
/// the groups of two players match, its controller chooses which one causes it.
#[test]
fn batch_by_player_one_shot_delayed_trigger_controller_chooses() {
    let once = |player: Value| {
        json!([
            delayed(one_or_more("MILLED", true), true, lose(that_player(), 1)),
            mill(player, 2),
            mill(everyone(), 1),
        ])
    };
    let is_choice = |q: &PendingChoiceRequest| q.reason.cr == "CR 603.7b";
    for (pick, want) in [(0, [19, 20]), (1, [20, 19])] {
        let choose = |q: &PendingChoiceRequest| {
            is_choice(q).then(|| ChoiceResponse::SelectModes { modes: vec![pick] })
        };
        check_with(&Value::Null, &once(everyone()), &choose, |o| {
            let asked: Vec<_> = o.asked.iter().filter(|q| is_choice(q)).collect();
            assert_eq!(asked.len(), 1, "{:?}", o.questions());
            assert_eq!(asked[0].chooser, PlayerId::new(o.active as u64 + 1));
            assert_eq!((asked[0].min, asked[0].max), (1, 1));
            assert_eq!(o.life(), want, "group {pick}");
        });
    }
    // One player's group only: nothing to choose, and the later mill no longer triggers it.
    check(&Value::Null, &once(opponent()), |o| {
        assert!(!o.asked.iter().any(is_choice), "{:?}", o.questions());
        assert_eq!(o.life(), [20, 19]);
    });
}
