// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Entry replacements of created tokens (#400), and entering tapped. Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::{faults, world};
use super::*;
use crate::choice::{ChoicePayload, ChoiceSession, PendingChoiceRequest, Status};
use crate::effects::EffectHost;
use crate::events::Outcome;
use crate::interp::InterpEnv;
use fineprint_dsl::card::LayoutBehavior;
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

/// A definition with one face of type `ty` and these abilities.
fn card(ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = "test.token".into();
    d.layout = LayoutBehavior::Token;
    let f = &mut d.faces[0];
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    f.abilities = serde_json::from_value(abilities).unwrap();
    if ty == "Creature" {
        f.power = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
        f.toughness = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
    } else {
        f.power = None;
        f.toughness = None;
    }
    d
}

/// `def` as a new card of `owner` in `zone`.
fn put(w: &mut World, mut def: CardDefinitionDSL, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    if def.layout == LayoutBehavior::Token {
        def.layout = LayoutBehavior::Normal;
    }
    let card = register(w, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    id
}

fn register(w: &mut World, def: CardDefinitionDSL) -> CardId {
    let card = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(card, def);
    card
}

/// The creation of a token `def` of `owner`.
fn create(w: &mut World, def: CardDefinitionDSL, owner: PlayerId) -> GameEvent {
    GameEvent::CreateToken {
        owner,
        card: register(w, def),
        controller: None,
    }
}

/// A replacement of an entry of `affected` that writes `set`.
fn entry(id: &str, affected: Value, set: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":id,
        "match":{"event":"ENTERS","affected":affected},
        "replaceWith":[{"op":"MODIFY_EVENT","set":set}]})
}

fn this() -> Value {
    json!({"ref":"SELF"})
}

fn anything() -> Value {
    json!({"zones":["BATTLEFIELD"]})
}

fn charge(n: i64) -> Value {
    json!({"counterKind":"charge","counterCount":n})
}

fn devour() -> Value {
    json!({"kind":"KEYWORD","abilityId":"eat","keyword":"DEVOUR","params":{"n":1}})
}

fn choose_type() -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"type",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"CHOOSE","store":"chosenType",
            "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE"}}]})
}

/// "When this enters, if it has two or more charge counters on it, draw a card."
fn watcher() -> Value {
    json!({"kind":"TRIGGERED","abilityId":"counted",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "interveningIf":{"pred":"HAS_COUNTER","kind":"charge","cmp":"GE","value":{"LITERAL":2}},
        "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]})
}

/// Runs `step`, answering each question with `answer`; gives the end state and the questions.
fn drive<F, A>(w: World, step: F, mut answer: A) -> (World, Vec<PendingChoiceRequest>)
where
    F: Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
    A: FnMut(usize, &PendingChoiceRequest) -> ChoiceResponse,
{
    let mut session = ChoiceSession::start(w, step).unwrap();
    let mut asked = Vec::new();
    while let Some(request) = session.pending().cloned() {
        let response = answer(asked.len(), &request);
        session.submit(request.request_id, response).unwrap();
        asked.push(request);
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not done")
    };
    (state.clone(), asked)
}

/// Emits `events` as one batch; every question gets its default answer.
fn emit(w: World, events: Vec<GameEvent>) -> (World, Vec<PendingChoiceRequest>) {
    drive(w, batch(events), |_, r| r.default_on_timeout.clone())
}

fn batch(
    events: Vec<GameEvent>,
) -> impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    move |w, c| {
        w.emit(c, EventBatch::from_events(events.clone()))
            .map(|_| ())
    }
}

fn run(w: World, source: ObjectId, script: Value) -> (World, Vec<PendingChoiceRequest>) {
    let i: Instruction = serde_json::from_value(script).unwrap();
    drive(
        w,
        move |w, c| w.instruction(c, &environment::context(P1, source), &i),
        |_, r| r.default_on_timeout.clone(),
    )
}

fn copy() -> Value {
    json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}})
}

fn tokens(w: &World) -> Vec<ObjectId> {
    let mut ids = w.permanents.ids();
    ids.retain(|&id| w.object(id).unwrap().is_token);
    ids
}

fn counter(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn logged(w: &World, matching: impl Fn(&GameEvent) -> bool) -> usize {
    let batches = w.events.log().batches();
    let events = batches.iter().flat_map(|b| &b.events);
    events.filter(|e| matching(e.instance.event())).count()
}

fn tapped(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).unwrap().status().tapped
}

/// REQ-EVENT-001, REQ-SUB-001, REQ-DSL-010. CR 614.1c, 603.6d, 707.5. The steps of the issue,
/// for a copy, a copy of that copy and two tokens of a catalog definition.
#[test]
fn req_event_001_tokens_enter_with_their_printed_counters() {
    for ty in ["Artifact", "Creature"] {
        let (mut w, _) = world(3, 0);
        let def = card(ty, json!([entry("charged", this(), charge(2)), watcher()]));
        Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.clone());
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let (w, asked) = run(w, id, copy());
        assert!(asked.is_empty());
        let first = tokens(&w)[0];
        assert_eq!(counter(&w, first, "charge"), 2);
        assert_eq!(counter(&w, id, "charge"), 0);
        // The entering trigger saw the counters.
        assert_eq!(w.play.waiting.len(), 1);
        let (w, _) = run(w, first, copy());
        let (w, _) = run(
            w,
            id,
            json!({"op":"CREATE_TOKEN","tokenDef":"test.token","count":{"LITERAL":2}}),
        );
        let made = tokens(&w);
        assert_eq!(made.len(), 4);
        for t in made {
            assert_eq!(counter(&w, t, "charge"), 2);
        }
        assert_eq!(w.play.waiting.len(), 4);
    }
}

/// REQ-EVENT-001, REQ-SUB-001. CR 111.6, 614.1d, 614.12. Replacements of another permanent
/// apply to inline and predefined tokens; one with a `from` zone does not.
#[test]
fn req_event_001_other_permanents_modify_a_token_entry() {
    let filtered = |id: &str, filters: Value| {
        let mut r = entry(id, anything(), json!({"counterKind":id,"counterCount":1}));
        r["match"]["filters"] = filters;
        r
    };
    let (mut w, _) = world(3, 0);
    let source = put(
        &mut w,
        card(
            "Artifact",
            json!([
                filtered("plain", json!({})),
                filtered("any", json!({"from":"ANY"})),
                filtered("mine", json!({"controller":"CONTROLLER"})),
                filtered("theirs", json!({"controller":"OPPONENT"})),
                filtered("library", json!({"from":"LIBRARY"})),
                filtered("stack", json!({"from":"STACK"})),
                filtered("battlefield", json!({"from":"BATTLEFIELD"})),
                filtered("creature", json!({"asCreature":true})),
            ]),
        ),
        P1,
        ZoneKind::Battlefield,
    );
    for script in [
        json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},"count":{"LITERAL":1}}),
        json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"e"}),
    ] {
        let (w, _) = run(w.clone(), source, script);
        let kinds: Vec<_> = w
            .events
            .markers()
            .counters(tokens(&w)[0])
            .into_iter()
            .collect();
        assert_eq!(
            kinds,
            [("any".into(), 1), ("mine".into(), 1), ("plain".into(), 1)]
        );
    }
}

/// REQ-EVENT-001. CR 614.12. Tokens and cards that enter together are no sources for each
/// other and are not seen by a condition; a token's own general ability does not affect itself.
#[test]
fn req_event_001_co_entrants_are_invisible_to_each_other() {
    let (mut w, _) = world(3, 0);
    let mut conditional = entry(
        "crowd",
        this(),
        json!({"counterKind":"crowd","counterCount":1}),
    );
    conditional["condition"] = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},"rhs":{"LITERAL":3}});
    let def = || {
        card(
            "Creature",
            json!([entry("general", anything(), charge(1)), conditional]),
        )
    };
    let hand = put(&mut w, def(), P1, ZoneKind::Hand);
    let enter = GameEvent::ZoneChange {
        object: hand,
        request: MoveRequest::new(ZoneKind::Battlefield),
        cause: ZoneChangeCause::Other,
    };
    let events = vec![create(&mut w, def(), P1), enter, create(&mut w, def(), P1)];
    let (mut w, _) = emit(w, events);
    let made = tokens(&w);
    assert_eq!(made.len(), 2);
    for id in w.permanents.ids() {
        assert!(w.events.markers().counters(id).is_empty());
    }
    // The three of them apply to the next token, which also counts them.
    let next = create(&mut w, def(), P1);
    let (w, _) = emit(w, vec![next]);
    let last = *tokens(&w).last().unwrap();
    assert_eq!(counter(&w, last, "charge"), 3);
    assert_eq!(counter(&w, last, "crowd"), 1);
}

/// REQ-EVENT-001. CR 614.12. What leaves in the same batch still modifies the entry, as it does
/// for a card, whose entry is planned before the batch; its values can still be copied.
#[test]
fn req_event_001_a_departing_source_still_applies() {
    for set in [charge(1), json!({"copyFrom":"SOURCE"})] {
        let (mut w, _) = world(3, 0);
        let copies = set.get("copyFrom").is_some();
        let source = put(
            &mut w,
            card(
                "Artifact",
                json!([
                    entry("all", anything(), set),
                    entry("own", this(), charge(1))
                ]),
            ),
            P1,
            ZoneKind::Battlefield,
        );
        let leave = GameEvent::ZoneChange {
            object: source,
            request: MoveRequest::new(ZoneKind::Exile),
            cause: ZoneChangeCause::Exile,
        };
        let events = vec![leave, create(&mut w, card("Creature", json!([])), P1)];
        let (w, _) = emit(w, events);
        let token = tokens(&w)[0];
        assert_eq!(counter(&w, token, "charge"), 1);
        let types = w.object(token).unwrap().characteristics.card_types;
        assert_eq!(types.contains("Artifact"), copies);
    }
}

/// REQ-EVENT-001, REQ-CORE-001. CR 614.13a, 702.82a. Neither a co-entrant nor what one already
/// sacrificed can be sacrificed, and the sacrifices come before the tokens are observed.
#[test]
fn req_event_001_devouring_tokens_share_no_sacrifice() {
    let (mut w, own) = world(3, 0);
    let mut food = vec![own];
    food.extend((0..2).map(|_| {
        put(
            &mut w,
            card("Creature", json!([])),
            P1,
            ZoneKind::Battlefield,
        )
    }));
    let eater = || card("Creature", json!([devour()]));
    let events = vec![create(&mut w, eater(), P1), create(&mut w, eater(), P1)];
    let offered = |r: &PendingChoiceRequest| match &r.options {
        crate::choice::ChoiceOptions::Enumerated(options) => options
            .iter()
            .filter_map(|o| match o {
                crate::choice::ChoiceOption::Object(id) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let (w, asked) = drive(w, batch(events), |i, _| {
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![food[i]],
        }
    });
    assert_eq!(asked.len(), 2);
    assert_eq!(offered(&asked[0]), food);
    assert_eq!(offered(&asked[1]), food[1..]);
    let made = tokens(&w);
    assert_eq!(asked[0].reason.source, Some(made[0]));
    assert_eq!(asked[1].reason.source, Some(made[1]));
    for t in made {
        assert_eq!(counter(&w, t, "+1/+1"), 1);
    }
    assert!(food[..2].iter().all(|&id| w.permanents.get(id).is_none()));
    assert!(w.permanents.get(food[2]).is_some());
}

/// REQ-CORE-001, REQ-CORE-006. CR 101.4, 614.12a. Choices are asked in APNAP order, then in
/// creation order, and all of them before any token gets a counter.
#[test]
fn req_core_001_token_choices_follow_apnap_then_creation_order() {
    for (active, order) in [(P1, [1, 3, 0, 2]), (P2, [0, 2, 1, 3])] {
        let (mut w, _) = world(3, 0);
        w.game.set_active_player(Some(active)).unwrap();
        let def = || {
            card(
                "Artifact",
                json!([entry("charged", this(), charge(2)), choose_type()]),
            )
        };
        let events: Vec<_> = [P2, P1, P2, P1]
            .into_iter()
            .map(|p| create(&mut w, def(), p))
            .collect();
        // Each token asks for the order of its two replacements, then for the type.
        let (w, asked) = emit(w, events);
        let made = tokens(&w);
        let sources: Vec<_> = asked.iter().map(|r| r.reason.source).collect();
        let expected: Vec<_> = order
            .iter()
            .flat_map(|&i: &usize| [Some(made[i]); 2])
            .collect();
        assert_eq!(sources, expected);
        for r in &asked {
            let token = r.reason.source.unwrap();
            assert_eq!(Some(r.chooser), w.live_controller(token));
        }
        for t in made {
            assert_eq!(counter(&w, t, "charge"), 2);
        }
    }
}

/// REQ-EVENT-001, REQ-OBJ-002, REQ-TEST-001. CR 616.1b, 616.1c, 616.1f, 111.2, 707.5. The change
/// of control comes before the copy in both timestamp orders. Then the copied abilities apply.
#[test]
fn req_test_001_control_applies_before_copy_in_both_orders() {
    for control_first in [true, false] {
        let (mut w, _) = world(3, 0);
        let mut control = entry("take", anything(), json!({"controller":"CONTROLLER"}));
        control["tierHint"] = json!("CONTROL_ETB");
        // The copy effect sees only what its own controller controls (CR 616.1f).
        let mut become_copy = entry("copy", anything(), json!({"copyFrom":"SOURCE"}));
        become_copy["tierHint"] = json!("COPY_ETB");
        become_copy["match"]["filters"] = json!({"controller":"CONTROLLER"});
        let arrival = json!({"kind":"TRIGGERED","abilityId":"arrival",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
        let mut model = card(
            "Luminary",
            json!([
                become_copy,
                entry("own", this(), charge(1)),
                {"kind":"KEYWORD","abilityId":"parts","keyword":"MODULAR","params":{"n":3}},
                arrival,
            ]),
        );
        model.faces[0].loyalty = Some(4);
        let taker = card("Artifact", json!([control]));
        let mut place = |def| put(&mut w, def, P2, ZoneKind::Battlefield);
        let model = if control_first {
            place(taker);
            place(model)
        } else {
            let model = place(model);
            place(taker);
            model
        };
        let events = vec![create(&mut w, card("Artifact", json!([])), P1)];
        let (w, _) = emit(w, events);
        let token = tokens(&w)[0];
        assert_eq!(w.live_controller(token), Some(P2));
        let record = w.zones.object(token).unwrap();
        assert_eq!((record.owner, record.controller), (P1, P2));
        assert_eq!(w.events.markers().copy_of(token), Some(model));
        assert_eq!(counter(&w, token, "charge"), 1);
        assert_eq!(counter(&w, token, "+1/+1"), 3);
        // Intrinsic counters follow the final copied values.
        assert_eq!(counter(&w, token, "loyalty"), 4);
        let waiting: Vec<_> = w
            .play
            .waiting
            .iter()
            .map(|(t, _)| (t.source, t.controller))
            .collect();
        assert_eq!(waiting, [(Some(token), P2)]);
    }
}

/// REQ-EVENT-001, REQ-SUB-001, REQ-TEST-001. CR 616.1g, 701.7b, 614.12a, 707.6. The creation is
/// doubled first. Then each token has a choice of its own.
#[test]
fn req_test_001_doubled_tokens_choose_separately() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    let (mut w, _) = world(3, 0);
    let def = || card("Artifact", json!([choose_type()]));
    let asked_for = create(&mut w, def(), P1);
    let doubled = vec![create(&mut w, def(), P1), create(&mut w, def(), P1)];
    let effect = w.game.issue_effect_id().unwrap();
    w.replacements
        .add(ReplacementEffect::new(
            effect,
            EventMatcher::new(BusEventKind::CreateToken),
            Action::Instead(doubled),
        ))
        .unwrap();
    let mut picked = Vec::new();
    let (w, asked) = drive(w, batch(vec![asked_for]), |i, r| {
        let ChoicePayload::ChooseOptionOrValue {
            allowed: crate::choice::AllowedValues::Texts(values),
            ..
        } = &r.payload
        else {
            panic!("{r:?}")
        };
        picked.push(values[i].clone());
        ChoiceResponse::SubmitChoiceValue {
            value: crate::choice::ChoiceValue::Text(values[i].clone()),
        }
    });
    assert_eq!(asked.len(), 2);
    let made = tokens(&w);
    assert_eq!(made.len(), 2);
    for (token, value) in made.into_iter().zip(picked) {
        assert_eq!(
            w.memories.get(token).and_then(|m| m.choice("chosenType")),
            Some(&crate::memory::ChoiceValue::CreatureType(value))
        );
    }
}

/// REQ-EVENT-001, REQ-EVENT-002. CR 110.5b, 603.2e, 614.1d. A card and a token enter tapped:
/// no Tap event and no "becomes tapped" trigger, and the entering trigger sees the status.
#[test]
fn req_event_002_cards_and_tokens_enter_tapped() {
    let (mut w, _) = world(3, 0);
    let trigger = |id: &str, kind: &str| {
        json!({"kind":"TRIGGERED","abilityId":id,
            "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}},
            "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]})
    };
    let mut entered = trigger("entered", "ENTERS");
    entered["interveningIf"] = json!({"pred":"TAPPED"});
    let def = || {
        card(
            "Creature",
            json!([
                entry("slow", this(), json!({"tapped":true})),
                trigger("tapped", "TAPPED"),
                entered,
            ]),
        )
    };
    let hand = put(&mut w, def(), P1, ZoneKind::Hand);
    let enter = GameEvent::ZoneChange {
        object: hand,
        request: MoveRequest::new(ZoneKind::Battlefield),
        cause: ZoneChangeCause::Other,
    };
    let moved = w.zones.object(hand).unwrap().card;
    let events = vec![enter, create(&mut w, def(), P1)];
    let (w, _) = emit(w, events);
    let permanent = w.zones.object_of_card(moved).unwrap();
    assert!(tapped(&w, permanent));
    assert!(tapped(&w, tokens(&w)[0]));
    assert_eq!(logged(&w, |e| matches!(e, GameEvent::Tap { .. })), 0);
    let mut waiting: Vec<_> = w.play.waiting.iter().map(|(t, _)| &t.ability_id).collect();
    waiting.sort();
    assert_eq!(waiting, ["entered", "entered"]);
}

/// REQ-EVENT-001, REQ-CORE-001. CR 107.2, 702.44b. A token has no cast facts: X and the colors
/// spent are 0, so these keywords give nothing and ask nothing.
#[test]
fn req_event_001_cast_facts_of_a_token_are_zero() {
    let (mut w, _) = world(3, 0);
    let abilities = json!([
        {"kind":"KEYWORD","abilityId":"x","keyword":"RAVENOUS"},
        {"kind":"KEYWORD","abilityId":"colors","keyword":"SUNBURST"},
        {"kind":"KEYWORD","abilityId":"parts","keyword":"MODULAR","params":{"n":2}},
    ]);
    let id = put(
        &mut w,
        card("Creature", abilities),
        P1,
        ZoneKind::Battlefield,
    );
    let (w, _) = run(w, id, copy());
    let counters = w.events.markers().counters(tokens(&w)[0]);
    assert_eq!(
        counters.into_iter().collect::<Vec<_>>(),
        [("+1/+1".into(), 2)]
    );
}

/// REQ-OBJ-002, REQ-EVENT-001. CR 702.145b, 707.8a. At night a token does not enter
/// transformed; a copy keeps the face that is up on the original.
#[test]
fn req_obj_002_tokens_do_not_enter_transformed() {
    for up in [false, true] {
        let (mut w, _) = world(3, 0);
        let mut def = card(
            "Creature",
            json!([{"kind":"KEYWORD","abilityId":"day","keyword":"DAYBOUND_AND_NIGHTBOUND"}]),
        );
        def.layout = LayoutBehavior::DfcNonmodal;
        let mut back = def.faces[0].clone();
        back.name = "test.back".into();
        back.face_kind = fineprint_dsl::card::FaceKind::Back;
        def.faces.push(back);
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        w.permanents.get_mut(id).unwrap().transformed = up;
        w.play.day_night = Some(crate::designations::DayNight::Night);
        let i: Instruction = serde_json::from_value(copy()).unwrap();
        // Below `instruction`, which transforms the token at once by CR 702.145c.
        let (w, _) = drive(
            w,
            move |w, c| {
                let ctx = environment::context(P1, id);
                crate::effects::execute_token_instruction(w, c, &ctx, &i)
            },
            |_, r| r.default_on_timeout.clone(),
        );
        let token = tokens(&w)[0];
        assert_eq!(w.permanents.get(token).unwrap().transformed, up);
    }
}

/// REQ-CORE-001, REQ-LAYER-005. A replacement that cannot apply changes nothing: the same
/// events, questions and object ids as without it, and only the creation is logged.
#[test]
fn req_core_001_tokens_without_a_replacement_are_unchanged() {
    let (mut w, _) = world(3, 0);
    let mut other = entry("library", anything(), charge(1));
    other["match"]["filters"] = json!({"from":"LIBRARY"});
    let source = put(
        &mut w,
        card("Artifact", json!([other, entry("own", this(), charge(1))])),
        P1,
        ZoneKind::Battlefield,
    );
    let mut plain = w.clone();
    let shown = plain.zones.object(source).unwrap().card;
    Arc::make_mut(&mut plain.defs)
        .get_mut(&shown)
        .unwrap()
        .faces[0]
        .abilities
        .clear();
    let make = |mut w: World| {
        let events = (0..3)
            .map(|_| create(&mut w, card("Creature", json!([])), P1))
            .collect();
        emit(w, events)
    };
    let ((with, asked), (without, none)) = (make(w), make(plain));
    assert!(asked.is_empty() && none.is_empty());
    assert_eq!(with.events.log(), without.events.log());
    assert_eq!(with.ids, without.ids);
    assert_eq!(logged(&with, |_| true), 3);
    assert_eq!(with.events.log().batches().len(), 1);
}

/// REQ-EVENT-001. CR 608.3f, 707.10f. A resolving copy of a permanent spell is planned once, as
/// a spell, and is not created.
#[test]
fn req_event_001_resolving_spell_copy_is_planned_once() {
    use crate::casting::{CastKind, CastRequest, CastState, CopyState, Proposal};
    let (mut w, _) = world(3, 0);
    let def = card("Artifact", json!([entry("charged", this(), charge(2))]));
    let id = put(&mut w, def, P1, ZoneKind::Hand);
    let request = CastRequest {
        object: id,
        caster: P1,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&request);
    w.finish_entry(&request, spell, &Proposal::default())
        .unwrap();
    w.put_copy_on_stack(spell, P1, &Proposal::default());
    let (w, asked) = drive(
        w,
        |w, c| w.resolve_top(c).map(|_| ()),
        |_, r| r.default_on_timeout.clone(),
    );
    assert!(asked.is_empty());
    assert_eq!(counter(&w, tokens(&w)[0], "charge"), 2);
    let batches = w.events.log().batches();
    assert!(
        !batches
            .iter()
            .flat_map(|b| &b.events)
            .any(|e| matches!(e.outcome, Outcome::TokenCreated { .. }))
    );
}

/// REQ-EVENT-001. CR 614.13a, 702.38a. A token cannot reveal a card that leaves the hand in the
/// same batch, and shares a creature type by its own characteristics.
#[test]
fn req_event_001_token_reveals_only_cards_that_stay() {
    let (mut w, _) = world(3, 0);
    let typed = |abilities: Value| {
        let mut d = card("Creature", abilities);
        d.faces[0].subtypes = vec!["Bear".into()];
        d
    };
    let entering = put(&mut w, typed(json!([])), P1, ZoneKind::Hand);
    let stays = put(&mut w, typed(json!([])), P1, ZoneKind::Hand);
    put(&mut w, card("Creature", json!([])), P1, ZoneKind::Hand);
    let amplify =
        json!([{"kind":"KEYWORD","abilityId":"show","keyword":"AMPLIFY","params":{"n":2}}]);
    let events = vec![
        GameEvent::ZoneChange {
            object: entering,
            request: MoveRequest::new(ZoneKind::Battlefield),
            cause: ZoneChangeCause::Other,
        },
        create(&mut w, typed(amplify), P1),
    ];
    let (w, asked) = drive(w, batch(events), |_, _| {
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![stays],
        }
    });
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].max, 1);
    assert_eq!(counter(&w, tokens(&w)[0], "+1/+1"), 2);
}

/// REQ-CORE-001, REQ-CORE-006, REQ-EVENT-001. CR 101.4, 616.1b, 616.1f. The other choices follow
/// the players the tokens will enter under, also when only a copy makes the control effect apply.
#[test]
fn req_core_006_choices_follow_the_final_controllers() {
    for hinted in [true, false] {
        for (active, order) in [(P1, [0, 1, 2]), (P2, [1, 2, 0])] {
            let (mut w, _) = world(3, 0);
            let third = w.game.add_player(30).unwrap();
            // Seat the third player at an empty table.
            w.zones = Zones::new(&[P1, P2, third], Default::default());
            w.permanents = Default::default();
            w.game.set_active_player(Some(active)).unwrap();
            // Without the tier, control changes in the middle of the plan.
            for (player, subtype) in [(P2, "Bear"), (third, "Elf")] {
                let mut take = entry(
                    "take",
                    json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":subtype}}),
                    json!({"controller":"CONTROLLER"}),
                );
                if hinted {
                    take["tierHint"] = json!("CONTROL_ETB");
                }
                put(
                    &mut w,
                    card("Artifact", json!([take])),
                    player,
                    ZoneKind::Battlefield,
                );
            }
            let mut events = Vec::new();
            for subtype in ["Elf", "Bear", "Goblin"] {
                let mut def = card("Creature", json!([choose_type()]));
                def.faces[0].subtypes = vec![subtype.into()];
                events.push(create(&mut w, def, P1));
            }
            // Pick the control effect first where the order is asked.
            let (w, asked) = drive(w, batch(events), |_, r| {
                if let ChoicePayload::ChooseReplacementEffect { effects, .. } = &r.payload {
                    let index = effects.iter().position(|e| e.ends_with(":take")).unwrap();
                    return ChoiceResponse::SelectReplacement {
                        index: u32::try_from(index).unwrap(),
                    };
                }
                r.default_on_timeout.clone()
            });
            let made = tokens(&w);
            let owners: Vec<_> = made
                .iter()
                .map(|&t| w.live_controller(t).unwrap())
                .collect();
            assert_eq!(owners, [third, P2, P1]);
            let types: Vec<_> = asked
                .iter()
                .filter(|r| matches!(r.payload, ChoicePayload::ChooseOptionOrValue { .. }))
                .map(|r| r.chooser)
                .collect();
            // Control that changes in the middle of a plan does not reopen the choice that made it
            // change: the first token has then moved on to the third player, whose turn it is
            // before player 1 decides about the second token.
            let order = if hinted || active == P1 {
                order
            } else {
                [2, 1, 0]
            };
            let players = [P1, P2, third];
            assert_eq!(types, order.map(|i: usize| players[i]));
        }
    }
}

/// REQ-EVENT-001, REQ-CAST-002. CR 614.1c. An operation the entry plan does not support is left
/// out, with a fault, for a card and for a token, which enter all the same.
#[test]
fn req_event_001_unsupported_entry_operation_fails_alike() {
    let (mut w, _) = world(3, 0);
    let def = || {
        card(
            "Artifact",
            json!([{"kind":"REPLACEMENT","abilityId":"other",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"INSTEAD","instructions":[
                    {"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}]}]),
        )
    };
    let hand = put(&mut w, def(), P1, ZoneKind::Hand);
    let enter = GameEvent::ZoneChange {
        object: hand,
        request: MoveRequest::new(ZoneKind::Battlefield),
        cause: ZoneChangeCause::Other,
    };
    for event in [enter, create(&mut w, def(), P1)] {
        let before = w.permanents.ids().len();
        let session = ChoiceSession::start(w.clone(), batch(vec![event])).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("no question")
        };
        assert_eq!(state.permanents.ids().len(), before + 1);
        let [(kind, details)] = &faults(state)[..] else {
            panic!("one fault")
        };
        assert_eq!(kind, crate::loops::DEFINITION_ERROR);
        assert!(details.contains("unsupported entry replacement"));
        assert!(details.contains("other"), "{details}");
    }
}

/// The entry of `object` from where it is.
fn enters(object: ObjectId) -> GameEvent {
    GameEvent::ZoneChange {
        object,
        request: MoveRequest::new(ZoneKind::Battlefield),
        cause: ZoneChangeCause::Other,
    }
}

/// REQ-EVENT-001, REQ-SUB-001, REQ-DSL-010. CR 707.5, 616.1c, 616.1f. A card that enters as a
/// copy has the copied entry keywords apply to its own entry.
#[test]
fn req_dsl_010_card_entering_as_copy_uses_copied_entry_keywords() {
    let (mut w, own) = world(3, 0);
    let food = put(
        &mut w,
        card("Creature", json!([])),
        P1,
        ZoneKind::Battlefield,
    );
    let copy_rule = entry("copy", anything(), json!({"copyFrom":"SOURCE"}));
    let model = card("Artifact", json!([copy_rule, devour()]));
    let model = put(&mut w, model, P1, ZoneKind::Battlefield);
    let hand = put(&mut w, card("Creature", json!([])), P1, ZoneKind::Hand);
    let moved = w.zones.object(hand).unwrap().card;
    let (w, asked) = drive(w, batch(vec![enters(hand)]), |_, _| {
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![food],
        }
    });
    assert_eq!(asked.len(), 1);
    let permanent = w.zones.object_of_card(moved).unwrap();
    assert_eq!(w.events.markers().copy_of(permanent), Some(model));
    assert_eq!(counter(&w, permanent, "+1/+1"), 1);
    assert!(w.permanents.get(food).is_none());
    assert!(w.permanents.get(own).is_some());
}

/// REQ-OBJ-002, REQ-EVENT-001. CR 608.3f, 702.145b, 702.145c. At night a resolving copy of a
/// daybound permanent spell does not enter transformed: it enters front face up, and then it
/// transforms.
#[test]
fn req_obj_002_resolving_spell_copy_does_not_enter_transformed() {
    use crate::casting::{CastKind, CastRequest, CastState, CopyState, Proposal};
    let (mut w, _) = world(3, 0);
    let mut def = card(
        "Creature",
        json!([{"kind":"KEYWORD","abilityId":"day","keyword":"DAYBOUND_AND_NIGHTBOUND"}]),
    );
    def.layout = LayoutBehavior::DfcNonmodal;
    let mut back = def.faces[0].clone();
    back.name = "test.back".into();
    back.face_kind = fineprint_dsl::card::FaceKind::Back;
    def.faces.push(back);
    let turned = json!({"kind":"TRIGGERED","abilityId":"turned",
        "trigger":{"mode":"EVENT","event":{"kind":"TRANSFORMED",
            "subject":{"zones":["BATTLEFIELD"]}}},
        "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
    put(
        &mut w,
        card("Artifact", json!([turned])),
        P1,
        ZoneKind::Battlefield,
    );
    let id = put(&mut w, def, P1, ZoneKind::Hand);
    let request = CastRequest {
        object: id,
        caster: P1,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&request);
    w.finish_entry(&request, spell, &Proposal::default())
        .unwrap();
    w.put_copy_on_stack(spell, P1, &Proposal::default());
    w.play.day_night = Some(crate::designations::DayNight::Night);
    let (w, _) = drive(
        w,
        |w, c| {
            w.resolve_top(c)?;
            // CR 702.145c. `resolve_top` does not run this check itself.
            w.apply_daybound()
        },
        |_, r| r.default_on_timeout.clone(),
    );
    let token = tokens(&w)[0];
    assert!(w.permanents.get(token).unwrap().transformed);
    let waiting: Vec<_> = w.play.waiting.iter().map(|(t, _)| &t.ability_id).collect();
    assert_eq!(waiting, ["turned"]);
}

/// REQ-EVENT-001, REQ-SUB-001. CR 707.2, 707.5. A card entering as a copy of what leaves in
/// the same batch enters with the copied values; there is no original to become a copy of.
#[test]
fn req_sub_001_card_copies_an_original_that_leaves_in_the_same_batch() {
    let (mut w, _) = world(3, 0);
    let copy_rule = entry("copy", anything(), json!({"copyFrom":"SOURCE"}));
    let model = card("Artifact", json!([copy_rule]));
    let model = put(&mut w, model, P1, ZoneKind::Battlefield);
    let hand = put(&mut w, card("Creature", json!([])), P1, ZoneKind::Hand);
    let moved = w.zones.object(hand).unwrap().card;
    let leave = GameEvent::ZoneChange {
        object: model,
        request: MoveRequest::new(ZoneKind::Exile),
        cause: ZoneChangeCause::Exile,
    };
    let (w, _) = emit(w, vec![leave, enters(hand)]);
    let permanent = w.zones.object_of_card(moved).unwrap();
    let types = w.object(permanent).unwrap().characteristics.card_types;
    assert!(types.contains("Artifact"));
    assert!(!types.contains("Creature"));
    assert_eq!(logged(&w, |e| matches!(e, GameEvent::BecomeCopy { .. })), 0);
}

/// REQ-EVENT-001, REQ-SUB-001. CR 303.4f, 303.4g, 701.7b. A Role has
/// an explicit recipient even when the replacement bus doubles creation.
/// Neither protection nor a missing target can redirect it to another creature.
#[test]
fn req_event_001_attached_role_stays_with_its_specified_recipient() {
    use crate::interp::Referent;
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    for (doubled, protected, absent) in [
        (true, false, false),
        (false, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let incoming = w.library(P1)[0];
        if protected {
            let card = w.zones.object(incoming).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities.push(serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"protected","keyword":"PROTECTION","params":{"from":"EVERYTHING"}
            })).unwrap());
        }
        let permanent = w
            .move_card(
                incoming,
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let mut ctx = environment::context(P1, source);
        let recipient = if absent {
            vec![]
        } else {
            vec![Referent::Object(permanent)]
        };
        ctx.bindings.insert("$recipient".to_owned(), recipient);
        let spec = crate::effects::token_spec_from_vocabulary(w.vocabulary.token("k").unwrap());
        let f = &spec.front;
        let action:Instruction=serde_json::from_value(json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},
            "inline":{"name":f.name,"colors":f.colors,"cardTypes":f.card_types,"subtypes":f.subtypes,"abilities":f.abilities},
            "modifiers":{"attachedTo":{"ref":"BOUND","var":"$recipient"}}})).unwrap();
        if doubled {
            let def = super::tokens::token_card(&spec).unwrap();
            let pair = vec![create(&mut w, def.clone(), P1), create(&mut w, def, P1)];
            let effect = w.game.issue_effect_id().unwrap();
            w.replacements
                .add(ReplacementEffect::new(
                    effect,
                    EventMatcher::new(BusEventKind::CreateToken),
                    Action::Instead(pair),
                ))
                .unwrap();
        }
        let session = ChoiceSession::start(w, move |w, c| w.instruction(c, &ctx, &action)).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice of recipients")
        };
        let made = tokens(state);
        let count = if protected || absent {
            0
        } else if doubled {
            2
        } else {
            1
        };
        assert_eq!(
            made.len(),
            count,
            "protected {protected}, absent {absent}, doubled {doubled}"
        );
        for id in made {
            assert_eq!(
                state.permanents.attached_to(id),
                Some(AttachTarget::Permanent(permanent))
            );
        }
    }
}

/// A repeated grant should produce two abilities on the new copy, and each
/// trigger must fire on that copy entering the battlefield.
#[test]
fn req_event_001_copy_token_grants_stack_across_generations() {
    let (mut w, _) = world(3, 0);
    let mut source = card("Creature", json!([]));
    source.faces[0].supertypes = vec!["Snow".into(), "Legendary".into()];
    let id = put(&mut w, source, P1, ZoneKind::Battlefield);
    let mut script = copy();
    let mut trigger = watcher();
    trigger.as_object_mut().unwrap().remove("interveningIf");
    script["except"] = json!({"removeSupertypes":["Legendary"],"compiledAbilities":[trigger]});
    let (w, asked) = run(w, id, script.clone());
    assert!(asked.is_empty());
    let first = tokens(&w)[0];
    let result = w.object(first).unwrap();
    assert!(result.characteristics.supertypes.contains("Snow"));
    assert!(!result.characteristics.supertypes.contains("Legendary"));
    assert_eq!(w.play.waiting.len(), 1);
    let (w, _) = run(w, first, script);
    assert_eq!(tokens(&w).len(), 2);
    assert_eq!(w.play.waiting.len(), 3);
    assert!(faults(&w).is_empty());
}

#[test]
fn req_event_002_copy_counters_from_departed_object() {
    let (mut w, _) = world(3, 0);
    let source = put(
        &mut w,
        card("Creature", json!([])),
        P1,
        ZoneKind::Battlefield,
    );
    let id = put(
        &mut w,
        card("Creature", json!([])),
        P1,
        ZoneKind::Battlefield,
    );
    w.execute_one(GameEvent::AddCounters {
        target: crate::events::CounterTarget::Object(id),
        kind: "charge".into(),
        amount: 3,
    })
    .unwrap();
    let fresh = w
        .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    let mut ctx = environment::context(P1, source);
    ctx.bindings.insert(
        "$prior".to_owned(),
        vec![crate::interp::Referent::Object(id)],
    );
    let action:Instruction=serde_json::from_value(json!({"op":"COPY_COUNTERS","objects":{"ref":"SELF"},"from":{"ref":"BOUND","var":"$prior"}})).unwrap();
    let (state, asked) = drive(
        w,
        move |w, c| w.instruction(c, &ctx, &action),
        |_, r| r.default_on_timeout.clone(),
    );
    assert!(asked.is_empty());
    assert_eq!(counter(&state, source, "charge"), 3);
    assert_eq!(counter(&state, fresh, "charge"), 0);
}

/// CR 122.6, 508.4, 603.6. Counters and status are present for the
/// entering trigger, including those from ordinary entry replacements.
#[test]
fn req_event_001_move_entry_uses_the_new_incarnation() {
    for combat in [false, true] {
        let (mut w, source) = world(3, 0);
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        w.begin_phase(if combat {
            Phase::Combat
        } else {
            Phase::PrecombatMain
        })
        .unwrap();
        let def = card(
            "Creature",
            json!([entry("extra", this(), charge(1)), watcher()]),
        );
        let incoming = put(&mut w, def, P1, ZoneKind::Graveyard);
        let other = put(&mut w, card("Creature", json!([])), P1, ZoneKind::Graveyard);
        let incoming_card = w.zones.object(incoming).unwrap().card;
        let mut ctx = environment::context(P1, source);
        ctx.bindings.insert(
            "$card".to_owned(),
            vec![crate::interp::Referent::Object(incoming)],
        );
        let op:Instruction=serde_json::from_value(json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$card"},
            "toZone":"BATTLEFIELD","entryCounters":{"charge":{"LITERAL":1},"+1/+1":{"LITERAL":2}},"tapped":true,"attacking":true})).unwrap();
        let (mut w, _) = drive(
            w,
            move |w, c| w.instruction(c, &ctx, &op),
            |_, r| r.default_on_timeout.clone(),
        );
        assert!(w.play.hooks.entering.is_none());
        let entered = w.zones.object_of_card(incoming_card).unwrap();
        assert_ne!(entered, incoming);
        assert!(tapped(&w, entered));
        assert_eq!(w.object(entered).unwrap().attacking, combat);
        assert_eq!(counter(&w, entered, "charge"), 2);
        assert_eq!(counter(&w, entered, "+1/+1"), 2);
        assert_eq!(w.play.waiting.len(), 1);
        let plain = w
            .move_card(other, ZoneKind::Battlefield, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(counter(&w, plain, "charge"), 0);
        assert!(!tapped(&w, plain));
    }
}

/// REQ-EVENT-001, REQ-ING-010a, REQ-CORE-006. CR 301.5c, 608.2d, 701.3.
/// Two controllers are deliberately different after the trigger is created.
#[test]
fn req_event_001_attach_source_after_replacements() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    for (mode, accept, count) in [
        ("REQUIRED", true, 0),
        ("REQUIRED", true, 1),
        ("REQUIRED", true, 2),
        ("OPTIONAL", false, 2),
        ("OPTIONAL", true, 1),
        ("OPTIONAL", true, 2),
    ] {
        let (mut w, unrelated) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let mut gear = card("Artifact", json!([]));
        gear.faces[0].subtypes.push("Equipment".into());
        let source = put(&mut w, gear, P2, ZoneKind::Battlefield);
        let mut events = vec![create(&mut w, card("Artifact", json!([])), P1)];
        for _ in 0..count {
            events.push(create(&mut w, card("Creature", json!([])), P1));
        }
        let effect = w.game.issue_effect_id().unwrap();
        w.replacements
            .add(ReplacementEffect::new(
                effect,
                EventMatcher::new(BusEventKind::CreateToken),
                Action::Instead(events),
            ))
            .unwrap();
        let action: Instruction =
            serde_json::from_value(json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},
          "inline":{"cardTypes":["Creature"],"power":3,"toughness":2},
          "modifiers":{"attachSource":mode}}))
            .unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.instruction(c, &environment::context(P1, source), &action)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if mode == "OPTIONAL" {
            let q = session.pending().expect("optional attachment");
            assert_eq!(q.chooser, P1);
            session
                .submit(
                    q.request_id,
                    if accept {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
        }
        let chosen = if count > 1 && accept {
            let q = session.pending().expect("choose one recipient");
            assert_eq!(q.chooser, P2);
            let crate::choice::ChoiceOptions::Enumerated(options) = &q.options else {
                panic!("expected object list")
            };
            let candidates = options
                .iter()
                .filter_map(|v| match v {
                    crate::choice::ChoiceOption::Object(id) => Some(*id),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(candidates.len(), 2);
            assert!(!candidates.contains(&unrelated));
            let recipient = candidates[1];
            session
                .submit(
                    q.request_id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![recipient],
                    },
                )
                .unwrap();
            Some(recipient)
        } else {
            None
        };
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected other choice")
        };
        let made = tokens(state);
        assert_eq!(made.len(), 1 + count);
        let recipient = state.permanents.attached_to(source);
        if accept && count > 0 {
            let Some(AttachTarget::Permanent(id)) = recipient else {
                panic!("no attachment")
            };
            assert!(made.contains(&id));
            assert!(
                state
                    .object(id)
                    .unwrap()
                    .characteristics
                    .card_types
                    .contains("Creature")
            );
            assert_eq!(id, chosen.unwrap_or(id));
        } else {
            assert!(recipient.is_none());
        }
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
    for wrong in [
        json!({"attachSource":true}),
        json!({"attachSource":"MAYBE"}),
        json!({"attachSource":"REQUIRED","attachedTo":{"ref":"SELF"}}),
    ] {
        let map = serde_json::from_value(wrong).unwrap();
        assert!(crate::effects::check_modifiers(&map).is_err());
    }
}

/// REQ-EVENT-001, REQ-CORE-001. CR 608.2d, 701.3b.
/// A singular recipient picked during resolution uses the effect controller.
#[test]
fn req_event_001_attach_source_to_filtered_subset() {
    let (mut w, original) = world(1, 0);
    let mut gear = card("Artifact", json!([]));
    gear.faces[0].subtypes.push("Equipment".into());
    let source = put(&mut w, gear, P2, ZoneKind::Battlefield);
    let other = put(
        &mut w,
        card("Creature", json!([])),
        P1,
        ZoneKind::Battlefield,
    );
    let _ = put(
        &mut w,
        card("Creature", json!([])),
        P2,
        ZoneKind::Battlefield,
    );
    let action: Instruction =
        serde_json::from_value(json!({"op":"ATTACH","objects":{"ref":"SELF"},
      "to":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
      {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}}))
        .unwrap();
    for id in [other, other, original] {
        let before = logged(&w, |e| matches!(e, GameEvent::Attach { .. }));
        let expected = Some(AttachTarget::Permanent(id));
        let changes = w.permanents.attached_to(source) != expected;
        let (next, asked) = drive(
            w,
            |w, c| w.instruction(c, &environment::context(P1, source), &action),
            |_, q| {
                assert_eq!(q.chooser, P1);
                let crate::choice::ChoiceOptions::Enumerated(options) = &q.options else {
                    panic!("missing candidates")
                };
                assert_eq!(options.len(), 2);
                ChoiceResponse::SubmitObjectSelection { objects: vec![id] }
            },
        );
        w = next;
        assert_eq!(asked.len(), 1);
        assert_eq!(w.permanents.attached_to(source), expected);
        assert_eq!(
            logged(&w, |e| matches!(e, GameEvent::Attach { .. })),
            before + usize::from(changes)
        );
    }
}
