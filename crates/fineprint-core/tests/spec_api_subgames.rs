// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ZONE-002. Explicit child play, nested return and save replay.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine, StepResult};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType, PendingChoiceRequest};
use fineprint_core::events::{ExecutedEvent, GameEvent};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

/// REQ-ZONE-002, REQ-API-002. Multiple nested children must unwind only
/// one parent at a time, with no concession leaking into the parent.
#[test]
fn req_zone_002_play_two_children_and_resume() {
    nested(false);
}

/// REQ-API-004. A sampled child must also unwind both enclosing games.
#[test]
fn req_api_004_fork_two_children_and_resume() {
    nested(true);
}

fn nested(fork: bool) {
    let mut engine = RulesEngine::new();
    let mut spell = def(GREEN_2_2);
    spell.card_def_id = "test.inner_spell".into();
    let face = &mut spell.faces[0];
    face.card_types = vec!["Instant".into()];
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    face.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"inner","effect":[
            {"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}},
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }))
        .unwrap(),
    ];
    let mut cfg = cfg();
    cfg.format.deck.max_copies = 24;
    cfg.format.deck.max_main = Some(24);
    cfg.decks = vec![deck(&[(&spell.card_def_id, 24)]); 2];
    assert!(
        engine
            .register_card_definitions(vec![spell.seal().unwrap()])
            .rejected
            .is_empty()
    );
    assert!(engine.create_match(cfg.clone(), 7).is_err());
    cfg.format.format_id = "subgame".into();
    cfg.format.starting_hand_size = 7;
    cfg.format.deck_lists_open = fork;
    let mut id = start(&mut engine, cfg, 7);
    for depth in 1..=2 {
        let mut cast = false;
        for _ in 0..30 {
            let q = pending(&engine, id).unwrap();
            if q.reason.cr.starts_with(&format!("Subgame {depth} ")) {
                break;
            }
            let mut response = scripted_answer(&q);
            if !cast
                && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                response = a.clone();
                cast = true;
            }
            respond(&mut engine, id, q.chooser, q.request_id, response).unwrap();
        }
        let q = pending(&engine, id).unwrap();
        assert!(
            q.reason.cr.starts_with(&format!("Subgame {depth} ")),
            "{q:?}"
        );
        assert!(matches!(q.payload, ChoicePayload::MulliganDecision { .. }));
        let save = bytes(&engine, id);
        id = engine.deserialize_state(&save).unwrap();
        assert_eq!(pending(&engine, id).unwrap(), q);
    }
    if fork {
        let viewer = pending(&engine, id).unwrap().chooser;
        id = engine
            .fork_match(
                id,
                fineprint_core::api::ForkOptions {
                    determinize_for: Some(viewer),
                    ..Default::default()
                },
            )
            .unwrap();
        id = engine.deserialize_state(&bytes(&engine, id)).unwrap();
    }
    for remaining in [1, 0] {
        let q = pending(&engine, id).unwrap();
        let result = engine.concede(id, q.chooser).unwrap();
        assert!(result.game_over.is_none());
        let next = result.pending.unwrap();
        assert_eq!(next.reason.cr.starts_with("Subgame "), remaining == 1);
        let save = bytes(&engine, id);
        id = engine.deserialize_state(&save).unwrap();
        assert_eq!(pending(&engine, id).unwrap(), next);
    }
}

/// A subgame match whose only card resolves `before`, a child game, then `after`.
fn inner(before: Value, after: Value) -> (RulesEngine, MatchSessionId) {
    inner_with_seats(before, after, 2)
}

fn inner_with_seats(before: Value, after: Value, seats: u8) -> (RulesEngine, MatchSessionId) {
    let mut spell = def(GREEN_2_2);
    spell.card_def_id = "test.inner_spell".into();
    let face = &mut spell.faces[0];
    face.card_types = vec!["Instant".into()];
    face.subtypes = vec![];
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let child = json!({"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}});
    face.abilities = serde_json::from_value(
        json!([{"kind":"SPELL","abilityId":"inner","effect":[before, child, after]}]),
    )
    .unwrap();
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![spell.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut cfg = cfg();
    cfg.format.deck.max_copies = 24;
    cfg.format.deck.max_main = Some(24);
    cfg.decks = vec![deck(&[("test.inner_spell", 24)]); usize::from(seats)];
    cfg.format.players.max = seats.into();
    cfg.format.format_id = "subgame".into();
    cfg.format.starting_hand_size = 7;
    let id = start(&mut engine, cfg, 7);
    (engine, id)
}

fn life(op: &str, amount: i64) -> Value {
    json!({"op":op,"player":{"ref":"CONTROLLER"},"amount":{"LITERAL":amount}})
}

fn in_child(q: &PendingChoiceRequest) -> bool {
    q.reason.cr.starts_with("Subgame ")
}

/// Answers `skip` requests, then casts once. Returns every step up to the child's first request.
fn enter(e: &mut RulesEngine, id: MatchSessionId, skip: usize) -> Vec<StepResult> {
    let mut steps = vec![];
    let mut cast = false;
    for n in 0..1000 {
        let q = pending(e, id).unwrap();
        if in_child(&q) {
            return steps;
        }
        let mut answer = scripted_answer(&q);
        if n >= skip
            && !cast
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            answer = a.clone();
            cast = true;
        }
        steps.push(respond(e, id, q.chooser, q.request_id, answer).unwrap());
    }
    panic!("no child game")
}

fn life_changes(events: &[ExecutedEvent]) -> Vec<i64> {
    events
        .iter()
        .filter_map(|e| match e.instance.event() {
            GameEvent::LifeChange { delta, .. } => Some(*delta),
            _ => None,
        })
        .collect()
}

/// REQ-API-001, REQ-NET-004 (CR 730.1a, 730.5): each step reports the events it executed, and
/// only those, when it starts or ends a child game, whichever event log is longer.
#[test]
fn req_api_001_events_across_child_boundaries() {
    for (skip, concede) in [(0, false), (230, false), (0, true), (230, true)] {
        let (mut e, id) = inner(life("LOSE_LIFE", 2), life("GAIN_LIFE", 1));
        let mut steps = enter(&mut e, id, skip);
        let entry = steps.pop().unwrap();
        assert_eq!(life_changes(&entry.events), [-2], "before the child");
        let drawn = entry
            .events
            .iter()
            .filter(|e| matches!(e.instance.event(), GameEvent::Draw { .. }))
            .count();
        assert_eq!(drawn, 14, "the opening hands of the child");
        let shown = json!(entry.domain_events).to_string();
        assert_eq!(shown.matches("CardsDrawn").count(), 14, "{shown}");
        let back = if concede {
            let q = pending(&e, id).unwrap();
            e.concede(id, q.chooser).unwrap()
        } else {
            (0..1000)
                .map(|_| step(&mut e, id))
                .find(|r| !in_child(r.pending.as_ref().unwrap()))
                .expect("the child ends")
        };
        assert!(!in_child(back.pending.as_ref().unwrap()));
        assert_eq!(life_changes(&back.events), [1], "{skip} {concede}");
        // Nothing but the last step of the child and the rest of the parent's resolution.
        let kinds: Vec<_> = back
            .events
            .iter()
            .map(|e| match e.instance.event() {
                GameEvent::StepBegins { .. } => "step",
                GameEvent::LifeChange { .. } => "life",
                GameEvent::ZoneChange { .. } => "move",
                other => panic!("{other:?}"),
            })
            .collect();
        let expected = ["step", "life", "move"];
        assert_eq!(kinds, expected[usize::from(concede)..], "{skip} {concede}");
        let shown = json!(back.domain_events).to_string();
        assert_eq!(shown.matches("LifeChanged").count(), 1, "{shown}");
        let next = step(&mut e, id);
        assert!(life_changes(&next.events).is_empty());
    }
}

/// REQ-API-001 (CR 608.2, 730.5): a choice after the child in the same resolution does not
/// report the part before the child a second time.
#[test]
fn req_api_001_events_of_a_resolution_split_by_a_child_and_a_choice() {
    let may = json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[life("GAIN_LIFE", 1)]});
    let (mut e, id) = inner(life("LOSE_LIFE", 2), may);
    let entry = enter(&mut e, id, 0).pop().unwrap();
    assert_eq!(life_changes(&entry.events), [-2]);
    let q = pending(&e, id).unwrap();
    let back = e.concede(id, q.chooser).unwrap();
    assert!(back.events.is_empty(), "{:?}", back.events);
    let q = back.pending.unwrap();
    assert!(q.validate(&ChoiceResponse::Yes).is_ok(), "{q:?}");
    let done = respond(&mut e, id, q.chooser, q.request_id, ChoiceResponse::Yes).unwrap();
    assert_eq!(life_changes(&done.events), [1]);
}

/// REQ-LOOP-001, REQ-API-002 (CR 730.1b, 733.2b): a shortcut proposed in a child game ends with
/// it when a player concedes.
#[test]
fn req_loop_001_child_departure_drops_its_shortcut() {
    let (mut e, id) = inner(life("LOSE_LIFE", 2), life("GAIN_LIFE", 1));
    enter(&mut e, id, 0);
    let q = run_until(&mut e, id, |q| {
        matches!(
            q.payload,
            ChoicePayload::PriorityAction {
                can_propose_shortcut: true,
                ..
            }
        )
    });
    assert!(in_child(&q));
    let plain = e.deserialize_state(&bytes(&e, id)).unwrap();
    let expected = e.concede(plain, q.chooser).unwrap().pending.unwrap();
    assert!(!in_child(&expected));
    let steps = vec![(q.chooser, ChoiceResponse::PassPriority)];
    let proposed = e.propose_shortcut(id, q.chooser, steps).unwrap();
    assert_eq!(
        proposed.pending.unwrap().choice_type,
        ChoiceType::ShortcutResponse
    );
    let next = e.concede(id, q.chooser).unwrap().pending.unwrap();
    assert_eq!(
        (next.choice_type, next.chooser, &next.payload),
        (expected.choice_type, expected.chooser, &expected.payload)
    );
    let copy = e.deserialize_state(&bytes(&e, id)).unwrap();
    assert_eq!(pending(&e, copy).unwrap(), next);
}

/// Runs to the first priority decision that offers a cast and returns its chooser.
fn caster(e: &mut RulesEngine, id: MatchSessionId) -> PlayerId {
    run_until(e, id, |q| {
        matches!(&q.payload, ChoicePayload::PriorityAction { actions, .. }
            if actions.iter().any(|a| matches!(a, ChoiceResponse::InitiateCast { .. })))
    })
    .chooser
}

/// REQ-ZONE-002, REQ-API-003 (CR 730.1a): a sandbox edit at an earlier decision of the turn
/// does not keep a child game from starting, and the parent resumes with the edit.
#[test]
fn req_zone_002_child_starts_after_sandbox_edit() {
    let (mut e, id) = inner(life("LOSE_LIFE", 2), life("GAIN_LIFE", 1));
    let player = caster(&mut e, id);
    let request = SandboxRequest {
        command: SandboxCommand::MutatePlayer {
            player,
            mutations: vec![PlayerMutation::SetLife(30)],
        },
        run_sba_and_triggers_after: false,
    };
    e.execute_sandbox_command(id, &request).unwrap();
    let entry = enter(&mut e, id, 0).pop().unwrap();
    assert_eq!(life_changes(&entry.events), [-2]);
    let copy = e.deserialize_state(&bytes(&e, id)).unwrap();
    assert_eq!(pending(&e, copy).unwrap(), pending(&e, id).unwrap());
    let q = pending(&e, id).unwrap();
    let back = e.concede(id, q.chooser).unwrap();
    assert!(!in_child(back.pending.as_ref().unwrap()));
    let view = e.get_player_view(id, Viewer::Player(player)).unwrap();
    let seat = usize::try_from(player.get() - 1).unwrap();
    assert_eq!(json!(view)["players"][seat]["life"], 29);
}

/// REQ-ZONE-002, REQ-FMT-003 (CR 730.1a, 800.4a): neither does the departure of a player.
#[test]
fn req_zone_002_child_starts_after_departure() {
    let (mut e, id) = inner_with_seats(life("LOSE_LIFE", 2), life("GAIN_LIFE", 1), 3);
    let player = caster(&mut e, id);
    let other = (1..=3).map(PlayerId::new).find(|&p| p != player).unwrap();
    assert!(e.concede(id, other).unwrap().game_over.is_none());
    let entry = enter(&mut e, id, 0).pop().unwrap();
    assert_eq!(life_changes(&entry.events), [-2]);
    assert_ne!(pending(&e, id).unwrap().chooser, other);
}
