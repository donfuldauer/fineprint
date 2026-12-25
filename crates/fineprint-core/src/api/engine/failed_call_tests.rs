// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A call that fails with a hard error after the engine began to advance changes nothing
//! (REQ-API-002; docs/DECISIONS.md "#412 — What a match does when a definition can't be carried
//! out"). The failing step is the resume of the game around a subgame (CR 730.5). No definition
//! causes such an error any more, so the tests put one into the waiting game. Synthetic cards only.
use super::*;
use crate::api::test_support::{config, deck_of, defs};
use crate::choice::ChoicePayload;
use crate::format::{PolicyAction, TimeoutPolicy};
use crate::loops::DEFINITION_ERROR;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

impl RulesEngine {
    /// REQ-CORE-004. What the latest accepted call reported, unredacted.
    pub(in crate::api) fn trusted_events(
        &self,
        id: MatchSessionId,
    ) -> &[crate::view::OmniscientEvent] {
        &self.session(id).unwrap().delta
    }
}

/// A match suspended in a subgame. The spell that began it carries out `rest` afterwards.
fn in_subgame(rest: &[Value]) -> (RulesEngine, MatchSessionId) {
    around_subgame(&[], rest)
}

/// A match suspended in a subgame, right after the answer that began it. The spell carries out `first`
/// before it and `rest` afterwards.
fn around_subgame(first: &[Value], rest: &[Value]) -> (RulesEngine, MatchSessionId) {
    let mut effect = first.to_vec();
    effect.push(
        json!({"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,
        "params":{}}),
    );
    effect.extend_from_slice(rest);
    let mut spell = defs().remove(0);
    spell.card_def_id = "test.subgame".into();
    let f = &mut spell.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = ManaCostDSL::parse("{0}").ok();
    f.abilities =
        serde_json::from_value(json!([{"kind":"SPELL","abilityId":"inner","effect":effect}]))
            .unwrap();
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![spell.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.format_id = "subgame".into();
    c.format.deck.max_copies = 12;
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    c.decks = vec![deck_of("test.subgame", 12); 2];
    let id = e.create_match(c, 7).unwrap();
    let mut cast = false;
    for _ in 0..50 {
        if !e.session(id).unwrap().parents.is_empty() {
            return (e, id);
        }
        let q = e.get_pending_choice(id).unwrap().unwrap();
        let mut a = usual(&q);
        if !cast
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(it) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            a = it.clone();
            cast = true;
        }
        respond(&mut e, id, &q, a).unwrap();
    }
    panic!("no subgame started");
}

fn usual(q: &PendingChoiceRequest) -> ChoiceResponse {
    match &q.payload {
        ChoicePayload::PriorityAction { .. } => ChoiceResponse::PassPriority,
        ChoicePayload::MulliganDecision { .. } => ChoiceResponse::KeepHand { bottom: vec![] },
        _ => q.default_on_timeout.clone(),
    }
}

fn respond(
    e: &mut RulesEngine,
    id: MatchSessionId,
    q: &PendingChoiceRequest,
    response: ChoiceResponse,
) -> Result<StepResult, ApiError> {
    let action = PlayerAction::Respond {
        request_id: q.request_id,
        response,
    };
    e.submit_action(id, q.chooser, action)
}

/// Breaks the game around the subgame: its next run ends with a hard error. Returns the intact one.
fn break_parent(e: &mut RulesEngine, id: MatchSessionId) -> Parent {
    let s = e.session_mut(id).unwrap();
    let parent = s.parents.pop().unwrap();
    let mut base = parent.chunk.base().clone();
    base.break_invariant(true);
    // Only this run ignores the error, to reach the point where the game waits.
    let real = procedure(Arc::new(Mutex::new(None)));
    let tolerant: Procedure = Box::new(move |w, c| {
        w.break_invariant(false);
        real(w, c)
    });
    let broken = ChoiceSession::replay(base, tolerant, parent.chunk.answers()).unwrap();
    assert_eq!(broken.pending(), parent.chunk.pending());
    s.parents.push(Parent {
        chunk: broken,
        checkpoint: parent.checkpoint,
    });
    parent
}

/// Everything that the match shows, saves or goes on from.
fn observed(e: &RulesEngine, id: MatchSessionId) -> impl PartialEq + std::fmt::Debug + use<> {
    let viewers = [
        Viewer::Player(PlayerId::new(1)),
        Viewer::Player(PlayerId::new(2)),
        Viewer::Spectator,
    ];
    let s = e.session(id).unwrap();
    (
        e.get_pending_choice(id).unwrap(),
        e.serialize_state(id).unwrap(),
        s.match_checkpoint(),
        json!(e.get_omniscient_state(id).unwrap()),
        viewers.map(|v| json!(e.get_player_view(id, v).unwrap())),
        viewers.map(|v| json!(e.get_domain_events(id, v).unwrap())),
        (s.parents.len(), s.state_version(), s.departures.len()),
        e.export_replay_log(id).unwrap(),
    )
}

/// REQ-API-002, REQ-CORE-004. The last answer of the subgame fails as a whole, repeatedly. Once the
/// cause is gone, the same answer is accepted, so nothing of the failed calls was left behind.
#[test]
fn req_api_002_hard_error_of_an_answer_changes_nothing() {
    let (mut e, id) = in_subgame(&[]);
    let mut intact = Some(break_parent(&mut e, id));
    for _ in 0..300 {
        let before = observed(&e, id);
        let q = e.get_pending_choice(id).unwrap().unwrap();
        let a = usual(&q);
        let Err(error) = respond(&mut e, id, &q, a.clone()) else {
            assert_eq!(e.session(id).unwrap().parents.len(), 1);
            continue;
        };
        assert!(matches!(error, ApiError::Internal(_)), "{error:?}");
        assert_eq!(observed(&e, id), before);
        assert_eq!(respond(&mut e, id, &q, a.clone()).unwrap_err(), error);
        assert_eq!(observed(&e, id), before);
        e.session_mut(id).unwrap().parents = intact.take().into_iter().collect();
        respond(&mut e, id, &q, a).unwrap();
        assert!(e.session(id).unwrap().parents.is_empty());
        return;
    }
    panic!("the subgame did not end");
}

/// REQ-API-002 (CR 104.3a, 730.5). The same for a concession that ends the subgame, which can still
/// go on afterwards.
#[test]
fn req_api_002_hard_error_of_a_concession_changes_nothing() {
    let (mut e, id) = in_subgame(&[]);
    let intact = break_parent(&mut e, id);
    let before = observed(&e, id);
    let q = e.get_pending_choice(id).unwrap().unwrap();
    for _ in 0..2 {
        let error = e.concede(id, q.chooser).unwrap_err();
        assert!(matches!(error, ApiError::Internal(_)), "{error:?}");
        assert_eq!(observed(&e, id), before);
    }
    respond(&mut e, id, &q, usual(&q)).unwrap();
    assert_eq!(e.session(id).unwrap().parents.len(), 1);
    e.session_mut(id).unwrap().parents = vec![intact];
    e.concede(id, q.chooser).unwrap();
    assert!(e.session(id).unwrap().parents.is_empty());
}

/// REQ-API-002, REQ-NET-004, REQ-CORE-004. The fault of an instruction that comes before the start of a
/// subgame, in the same resolution, is reported by the answer that starts it, although the game that
/// published it is left.
#[test]
fn req_net_004_fault_before_a_subgame_is_reported() {
    let odd = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
        "amount":{"ATTR":{"ref":"BOUND","var":"$Z","attr":"POWER"}}});
    for (first, expected) in [(vec![odd], 1), (vec![], 0)] {
        let (e, id) = around_subgame(&first, &[]);
        // The match is right after the answer that started the subgame.
        assert_eq!(e.session(id).unwrap().parents.len(), 1);
        for viewer in [
            Viewer::Player(PlayerId::new(1)),
            Viewer::Player(PlayerId::new(2)),
            Viewer::Spectator,
        ] {
            let events = json!(e.get_domain_events(id, viewer).unwrap());
            let events = events.as_array().unwrap().iter();
            let faults: Vec<_> = events.filter(|x| x["type"] == "EngineFaultEvent").collect();
            assert_eq!(faults.len(), expected, "{faults:?}");
            for f in faults {
                assert_eq!(
                    (&f["kind"], &f["details"]),
                    (&json!(DEFINITION_ERROR), &Value::Null)
                );
            }
        }
    }
}

/// REQ-CORE-004, REQ-NET-004, REQ-API-002 (CR 104.3a, 800.4a). If a player can't leave for an error with
/// a type of its own, the text of the failed call names nothing of a definition or of the match, and
/// nothing has changed. No definition is known that causes it, so the test puts the error in.
#[test]
fn req_core_004_failed_departure_names_no_definition() {
    use crate::choice::{ChoiceError, DefinitionError, WorkLimit, WorkLimitKind};
    let mut e = crate::api::test_support::engine();
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.players.max = 3;
    let deck = deck_of(crate::api::test_support::GREEN, 5);
    c.decks = vec![deck; 3];
    let id = e.create_match(c, 7).unwrap();
    let leaver = PlayerId::new(1);
    let odd = DefinitionError::new("secret reason")
        .of_ability("secret-ability")
        .of_object(Some(fineprint_base::ids::ObjectId::new(77)));
    let limit = WorkLimit::new(WorkLimitKind::Number, 7777, 5);
    for error in [odd.into(), ChoiceError::WorkLimit(Box::new(limit))] {
        let s = e.session_mut(id).unwrap();
        let intact = s.live.clone();
        // The object of another player that the leaver controls is exiled, which refreshes the
        // static abilities.
        s.live.fail_refresh(PlayerId::new(2), Some(error));
        s.live.lend_permanent(PlayerId::new(2), leaver);
        let before = observed(&e, id);
        let failed = e.concede(id, leaver).unwrap_err();
        let ApiError::Internal(text) = &failed else {
            panic!("{failed:?}")
        };
        assert!(text.starts_with("departure: "), "{text}");
        for shown in [text.clone(), failed.to_string(), format!("{failed:?}")] {
            assert!(
                !shown.contains("secret") && !shown.contains("77") && !shown.contains("object"),
                "{shown}"
            );
        }
        assert_eq!(observed(&e, id), before);
        e.session_mut(id).unwrap().live = intact;
    }
    e.concede(id, leaver).unwrap();
}

/// REQ-API-002, REQ-NET-004. A definition error behind the subgame is no hard error: the
/// concession is accepted, only the bad instruction is left out, and one fault is reported.
#[test]
fn req_api_002_definition_error_after_a_subgame_is_left_out() {
    for n in [
        json!({"ATTR":{"ref":"BOUND","var":"$Z","attr":"POWER"}}),
        json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"textToken":"nope"}}}),
    ] {
        let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}});
        let (mut e, id) = in_subgame(&[json!({"op":"EMPOWER_ALLY","n":n}), gain]);
        let q = e.get_pending_choice(id).unwrap().unwrap();
        e.concede(id, q.chooser).unwrap();
        assert!(e.session(id).unwrap().parents.is_empty());
        let events = json!(e.get_domain_events(id, Viewer::Spectator).unwrap());
        let events = events.as_array().unwrap().iter();
        let faults: Vec<_> = events.filter(|x| x["type"] == "EngineFaultEvent").collect();
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert_eq!(faults[0]["kind"], DEFINITION_ERROR);
        assert_eq!(faults[0]["details"], Value::Null);
        let state = json!(e.get_omniscient_state(id).unwrap());
        assert!(state["zones"]["battlefield"].as_array().unwrap().is_empty());
        let lives = state["players"].as_array().unwrap().iter();
        // CR 730.5. Losing the subgame changes no life total here; only the spell does.
        assert_eq!(lives.filter(|p| p["life"] == 23).count(), 1);
    }
}

/// REQ-API-002, REQ-API-005. An action that made a definition and ended the subgame, and then failed,
/// leaves no pin and no action behind, not even for the next accepted action.
#[test]
fn req_api_002_failed_end_of_a_subgame_pins_nothing() {
    let spell = |id: &str, effect: Value| {
        let mut spell = defs().remove(0);
        spell.card_def_id = id.into();
        let f = &mut spell.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.power = None;
        f.toughness = None;
        f.mana_cost = ManaCostDSL::parse("{0}").ok();
        f.abilities =
            serde_json::from_value(json!([{"kind":"SPELL","abilityId":"run","effect":effect}]))
                .unwrap();
        spell.seal().unwrap()
    };
    let start = json!([{"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}}]);
    let last = json!([
        {"op":"CREATE_TOKEN","count":{"LITERAL":1},
            "inline":{"name":"Thing","cardTypes":["Artifact"]}},
        {"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":99}}
    ]);
    let mut e = RulesEngine::new();
    let report =
        e.register_card_definitions(vec![spell("test.subgame", start), spell("test.last", last)]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.format_id = "subgame".into();
    c.format.deck.max_copies = 12;
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    c.decks = vec![deck_of("test.subgame", 12), deck_of("test.last", 12)];
    let id = e.create_match(c, 7).unwrap();
    let journal = e.session(id).unwrap().journal.as_ref().unwrap();
    assert_eq!(journal.pins.len(), 2, "the pins start with the match");
    // Player 1 casts only in the main game, player 2 only in the subgame.
    let next = |e: &RulesEngine| {
        let q = e.get_pending_choice(id).unwrap().unwrap();
        let mut a = usual(&q);
        let caster = 1 + e.session(id).unwrap().parents.len() as u64;
        if q.chooser == PlayerId::new(caster)
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(cast) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            a = cast.clone();
        }
        (q, a)
    };
    let pins = |e: &RulesEngine| e.export_replay_log(id).unwrap().header.definition_hashes;
    let mut intact = None;
    for _ in 0..100 {
        if intact.is_none() && !e.session(id).unwrap().parents.is_empty() {
            intact = Some(break_parent(&mut e, id));
        }
        let before = observed(&e, id);
        let (q, a) = next(&e);
        if respond(&mut e, id, &q, a.clone()).is_ok() {
            continue;
        }
        assert_eq!(observed(&e, id), before);
        e.session_mut(id).unwrap().parents = intact.take().into_iter().collect();
        // The subgame ends in another way, in which it never had the token.
        let unmade = pins(&e);
        assert_eq!(unmade.len(), 2, "{unmade:?}");
        let saved = e.serialize_state(id).unwrap();
        e.concede(id, q.chooser).unwrap();
        assert!(e.session(id).unwrap().parents.is_empty());
        assert_eq!(pins(&e), unmade);
        // The action that failed does make it.
        let copy = e.deserialize_state(&saved).unwrap();
        let s = e.session_mut(copy).unwrap();
        s.answer(a).unwrap();
        assert!(s.parents.is_empty());
        assert_eq!(s.passed.len(), 3, "{:?}", s.passed);
        return;
    }
    panic!("the subgame did not end");
}
