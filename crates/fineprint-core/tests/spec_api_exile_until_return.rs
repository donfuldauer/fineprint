// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards an ended "exile until" returns enter the battlefield like any other card
//! (REQ-DSL-010, CR 610.3, 610.3d, 614.12).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget, PendingChoiceRequest};
use fineprint_core::events::{GameEvent, Outcome};
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const RELIC: &str = "test.return_relic";
const JAIL: &str = "test.return_jail";
const BREAK: &str = "test.return_break";

fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.subtypes = vec![];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    match ty {
        "Luminary" => f.loyalty = Some(3),
        "Battle" => f.defense = Some(4),
        _ => (),
    }
    d.seal().unwrap()
}

fn of(ty: &str) -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":ty}})
}

/// Exiles every permanent of type `ty` until it leaves the battlefield.
fn jail(ty: &str) -> CardDefinitionDSL {
    card(
        JAIL,
        "Artifact",
        json!([{
            "kind":"TRIGGERED","abilityId":"jail",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "effect":[{"op":"EXILE_UNTIL","objects":of(ty),
                "duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}}]}]),
    )
}

/// The first player holds every one of the cards.
fn game(relic: CardDefinitionDSL, ty: &str, relics: u32) -> (RulesEngine, MatchSessionId) {
    let cards = vec![relic, jail(ty), breaker()];
    match_of(cards, &[(RELIC, relics), (JAIL, 2), (BREAK, 5 - relics)])
}

fn breaker() -> CardDefinitionDSL {
    card(
        BREAK,
        "Instant",
        json!([{"kind":"SPELL","abilityId":"break",
            "effect":[{"op":"DESTROY","objects":of("Artifact")}]}]),
    )
}

fn match_of(cards: Vec<CardDefinitionDSL>, list: &[(&str, u32)]) -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(cards);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format.deck.max_copies = 10;
    c.format.deck.max_main = Some(20);
    c.format.starting_hand_size = 7;
    c.starting_player = Some(fineprint_base::ids::PlayerId::new(1));
    c.decks = vec![deck(list); 2];
    let id = start(&mut e, c, 7);
    (e, id)
}

fn zones(e: &RulesEngine, id: MatchSessionId) -> Value {
    json!(e.get_player_view(id, Viewer::Spectator).unwrap())["zones"].clone()
}

/// The counters of each of the relics on the battlefield.
fn counters(e: &RulesEngine, id: MatchSessionId) -> Vec<Value> {
    zones(e, id)["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["cardDefId"] == RELIC)
        .map(|o| o["counters"].clone())
        .collect()
}

/// Casts `name` from the first hand and passes until the stack is empty again.
/// Returns the number of relics that each executed batch of returns moved.
fn cast(e: &mut RulesEngine, id: MatchSessionId, name: &str) -> usize {
    cast_with(e, id, name, |_| None)
}

/// [`cast`], with `reply` answering the requests it recognises.
fn cast_with(
    e: &mut RulesEngine,
    id: MatchSessionId,
    name: &str,
    reply: impl Fn(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> usize {
    let mut done = false;
    let mut returned = 0;
    for _ in 0..60 {
        let q = pending(e, id).unwrap();
        let mut answer = reply(&q).unwrap_or_else(|| scripted_answer(&q));
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload {
            let v = json!(e.get_player_view(id, Viewer::Player(q.chooser)).unwrap());
            if done && v["zones"]["stack"] == json!([]) {
                return returned;
            }
            let held = |object: u64| {
                let hands = v["zones"]["hands"].as_object().unwrap();
                hands
                    .values()
                    .flat_map(|h| h.as_array().unwrap())
                    .any(|h| h["cardDefId"] == name && h["objectId"] == format!("OBJ_{object}"))
            };
            if !done
                && let Some(a) = actions.iter().find(
                    |a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if held(object.get())),
                )
            {
                answer = a.clone();
                done = true;
            }
        }
        let step = respond(e, id, q.chooser, q.request_id, answer).unwrap();
        returned += step
            .events
            .iter()
            .filter(|e| {
                matches!(e.instance.event(), GameEvent::ZoneChange { .. })
                    && matches!(e.outcome, Outcome::ZoneChange(m)
                        if m.from == ZoneId::Exile && m.to == ZoneId::Battlefield)
            })
            .count();
    }
    panic!("could not cast {name}: {}", zones(e, id));
}

/// REQ-DSL-010 (CR 610.3, 306.5b, 310.4b, 614.1c): printed loyalty and defense and an
/// "enters with counters" replacement apply to the returned card as to a cast one.
#[test]
fn req_dsl_010_exile_until_return_gets_its_entry_counters() {
    let bloom = json!([{"kind":"REPLACEMENT","abilityId":"bloom",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2}}]}]);
    for (ty, abilities, expected) in [
        ("Luminary", json!([]), json!({"loyalty":3})),
        ("Battle", json!([]), json!({"defense":4})),
        ("Enchantment", bloom, json!({"charge":2})),
    ] {
        let (mut e, id) = game(card(RELIC, ty, abilities), ty, 3);
        cast(&mut e, id, RELIC);
        assert_eq!(
            counters(&e, id),
            std::slice::from_ref(&expected),
            "{ty}: cast"
        );
        cast(&mut e, id, JAIL);
        assert!(counters(&e, id).is_empty(), "{ty}: exiled");
        assert_eq!(cast(&mut e, id, BREAK), 1, "{ty}");
        assert_eq!(counters(&e, id), [expected], "{ty}: returned");
        let copy = e
            .deserialize_state(&e.serialize_state(id).unwrap())
            .unwrap();
        assert_eq!(zones(&e, copy), zones(&e, id));
    }
}

/// REQ-DSL-010 (CR 610.3d, 603.6a): the cards one event returns enter together, so each of
/// them sees both enter.
#[test]
fn req_dsl_010_exile_until_returns_of_one_event_are_simultaneous() {
    // Whenever an enchantment enters, put a charge counter on this one.
    let watcher = json!([{"kind":"TRIGGERED","abilityId":"watch",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":of("Enchantment")}},
        "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
            "count":{"LITERAL":1}}]}]);
    let (mut e, id) = game(card(RELIC, "Enchantment", watcher), "Enchantment", 3);
    cast(&mut e, id, RELIC);
    cast(&mut e, id, RELIC);
    cast(&mut e, id, JAIL);
    assert_eq!(cast(&mut e, id, BREAK), 2);
    assert_eq!(counters(&e, id), [json!({"charge":2}), json!({"charge":2})]);
}

/// REQ-DSL-010 (CR 303.4f, 514.2, 610.3): an Aura returned as a turn ends has its owner choose
/// what it enchants, although the turn boundary itself cannot ask.
#[test]
fn req_dsl_010_exile_until_end_of_turn_returns_an_aura_to_a_chosen_host() {
    const HOST: &str = "test.return_host";
    let mut host = card(HOST, "Creature", json!([]));
    host.faces[0].power = Some(serde_json::from_value(json!({"LITERAL":2})).unwrap());
    host.faces[0].toughness = host.faces[0].power.clone();
    let mut aura = card(
        RELIC,
        "Enchantment",
        json!([{"kind":"KEYWORD","abilityId":"enchant","keyword":"ENCHANT",
            "params":{"object":{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}}}]),
    );
    aura.faces[0].subtypes = vec!["Aura".into()];
    let blink = card(
        JAIL,
        "Instant",
        json!([{"kind":"SPELL","abilityId":"blink","effect":[{"op":"EXILE_UNTIL",
            "objects":of("Enchantment"),"duration":{"kind":"UNTIL_END_OF_TURN"}}]}]),
    );
    let cards = vec![host.seal().unwrap(), aura.seal().unwrap(), blink];
    let (mut e, id) = match_of(cards, &[(HOST, 3), (RELIC, 1), (JAIL, 3)]);
    for name in [HOST, HOST, RELIC, JAIL] {
        cast(&mut e, id, name);
    }
    let relic = |e: &RulesEngine| {
        let all = zones(e, id)["battlefield"].clone();
        all.as_array()
            .unwrap()
            .iter()
            .find(|o| o["cardDefId"] == RELIC)
            .cloned()
    };
    assert_eq!(relic(&e), None);
    for _ in 0..40 {
        let q = pending(&e, id).unwrap();
        if q.reason.cr != "CR 303.4f" {
            respond(&mut e, id, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
            continue;
        }
        let ChoicePayload::ChooseTargets { slots, .. } = &q.payload else {
            panic!("{q:?}")
        };
        let &[_, last] = slots[0].legal.as_slice() else {
            panic!("two hosts: {slots:?}")
        };
        let ChoiceTarget::Object(host) = last else {
            panic!("{last:?}")
        };
        let targets = vec![vec![last]];
        let answer = ChoiceResponse::SelectTargets { targets };
        respond(&mut e, id, q.chooser, q.request_id, answer).unwrap();
        let attached = relic(&e).unwrap()["attachedTo"].to_string();
        assert!(
            attached.contains(&format!("OBJ_{}\"", host.get())),
            "{attached}"
        );
        return;
    }
    panic!("no host was chosen: {}", zones(&e, id));
}

/// REQ-NFR-006, REQ-CORE-006, REQ-API-005 (CR 610.3): a scheduled return is part of the match
/// checkpoint. Both matches differ only in the mode of one resolved ability.
#[test]
fn req_nfr_006_pending_return_changes_the_checkpoint() {
    let exile = |duration: &str| json!([{"op":"EXILE_UNTIL","objects":of("Enchantment"),"duration":{"kind":duration}}]);
    let modal = card(
        JAIL,
        "Artifact",
        json!([{"kind":"TRIGGERED","abilityId":"jail",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "effect":[{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":[
                {"id":"until","effect":exile("WHILE_SOURCE_ON_BATTLEFIELD")},
                {"id":"forever","effect":exile("PERMANENT")}]}]}]),
    );
    let run = |mode: u32| {
        let cards = vec![
            card(RELIC, "Enchantment", json!([])),
            modal.clone(),
            breaker(),
        ];
        let (mut e, id) = match_of(cards, &[(RELIC, 3), (JAIL, 2), (BREAK, 2)]);
        cast(&mut e, id, RELIC);
        cast_with(&mut e, id, JAIL, |q| {
            matches!(q.payload, ChoicePayload::ChooseModes { .. })
                .then(|| ChoiceResponse::SelectModes { modes: vec![mode] })
        });
        (e, id)
    };
    let ((mut a, i), (mut b, j)) = (run(0), run(1));
    assert_eq!(zones(&a, i)["exile"], zones(&b, j)["exile"]);
    let checkpoints = (
        a.replay_checkpoint(i).unwrap(),
        b.replay_checkpoint(j).unwrap(),
    );
    // The positions play out differently.
    assert_eq!((cast(&mut a, i, BREAK), cast(&mut b, j, BREAK)), (1, 0));
    assert_ne!(checkpoints.0, checkpoints.1);
}

/// REQ-DSL-010, REQ-FMT-003 (CR 610.3, 800.4a, glossary "Leaves the Battlefield"): a permanent
/// also leaves the battlefield when its owner leaves the game, which returns the cards it
/// exiled. In the control the permanent is destroyed.
#[test]
fn req_fmt_003_departing_owner_ends_exile_until() {
    use fineprint_base::ids::PlayerId;
    let has = |v: &Value, name: &str| v.as_array().unwrap().iter().any(|o| o["cardDefId"] == name);
    for concede in [false, true] {
        let mut e = RulesEngine::new();
        let cards = vec![
            card(RELIC, "Enchantment", json!([])),
            jail("Enchantment"),
            breaker(),
        ];
        assert!(e.register_card_definitions(cards).rejected.is_empty());
        let mut f = fineprint_core::format::preset("multiplayer").unwrap();
        f.banlist_ref = None;
        f.deck.max_copies = 60;
        let decks = [BREAK, JAIL, RELIC].map(|n| deck(&[(n, 60)]));
        let mut c = config_with(f, decks.to_vec());
        c.starting_player = Some(PlayerId::new(3));
        let id = start(&mut e, c, 7);
        let mut casts = vec![(3, RELIC), (2, JAIL)];
        if !concede {
            casts.push((1, BREAK));
        }
        let mut casts = casts.into_iter().peekable();
        for _ in 0..400 {
            let q = pending(&e, id).unwrap();
            let mut answer = scripted_answer(&q);
            if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
                && zones(&e, id)["stack"] == json!([])
            {
                let Some(&(seat, _)) = casts.peek() else {
                    break;
                };
                if q.chooser == PlayerId::new(seat)
                    && let Some(a) = actions
                        .iter()
                        .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                {
                    answer = a.clone();
                    casts.next();
                }
            }
            respond(&mut e, id, q.chooser, q.request_id, answer).unwrap();
        }
        assert_eq!(casts.next(), None);
        if concede {
            let z = zones(&e, id);
            assert!(
                has(&z["exile"], RELIC) && has(&z["battlefield"], JAIL),
                "{z}"
            );
            e.concede(id, PlayerId::new(2)).unwrap();
        }
        let z = zones(&e, id);
        assert!(!has(&z["battlefield"], JAIL), "{z}");
        assert!(has(&z["battlefield"], RELIC), "concede {concede}: {z}");
        let copy = e
            .deserialize_state(&e.serialize_state(id).unwrap())
            .unwrap();
        assert_eq!(zones(&e, copy), z);
    }
}
