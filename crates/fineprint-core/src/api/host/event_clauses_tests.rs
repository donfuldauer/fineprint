// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The host queries behind whole draws, mixed stack targets, entry land types, timing
//! prohibitions, prices of the caster and copied-card exile.
use super::super::test_support::{P1, P2};
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::{
    AllowedValues, ChoicePayload, ChoiceSession, ChoiceTarget, ChoiceValue, Status,
};
use crate::effects::EffectHost;
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::RuleKind;
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).expect("live").card;
    &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("synthetic definition")
        .faces[0]
}

fn abilities(w: &mut World, id: ObjectId, list: Value) {
    face_mut(w, id).abilities = serde_json::from_value(list).expect("abilities");
}

fn op(value: Value) -> Instruction {
    serde_json::from_value(value).expect("instruction")
}

fn hand(w: &World, p: PlayerId) -> usize {
    w.zones.contents(ZoneId::Hand(p)).len()
}

fn main_phase(w: &mut World, p: PlayerId) {
    w.game.set_active_player(Some(p)).expect("active");
    w.begin_turn(p).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("main");
}

/// REQ-EVENT-001, REQ-DSL-009. CR 121.2, 614.11. The addition applies once to an instruction to
/// draw, whatever its number, and only while its condition holds as the instruction starts.
#[test]
fn req_event_001_whole_draw_adds_once_per_instruction() {
    for (held, count, gained) in [(0, 1, 2), (1, 1, 2), (1, 3, 4), (2, 3, 3), (1, 0, 0)] {
        let (mut w, source) = world(12, held);
        abilities(
            &mut w,
            source,
            json!([{"kind":"REPLACEMENT","abilityId":"test.more",
                "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},
                "condition":{"pred":"COMPARE","cmp":"LE",
                    "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"HAND_SIZE"}},
                    "rhs":{"LITERAL":1}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"drawExtra":1}}]}]),
        );
        let ctx = environment::context(P1, source);
        let mut c = ChoiceContext::auto_default();
        let draw = |who: Value| op(json!({"op":"DRAW","player":who,"count":{"LITERAL":count}}));
        w.instruction(&mut c, &ctx, &draw(json!({"ref":"CONTROLLER"})))
            .expect("draws");
        assert_eq!(hand(&w, P1), held as usize + gained, "{held} {count}");
        w.instruction(&mut c, &ctx, &draw(json!({"ref":"EACH_OPPONENT"})))
            .expect("draws");
        assert_eq!(hand(&w, P2), count as usize, "another player's draw");
    }
}

/// REQ-CAST-002. CR 113.9, 115.5, 405.4. A selector that names triggered abilities beside spells
/// of one quality admits no activated ability and no other spell.
#[test]
fn req_cast_002_mixed_stack_selector_names_each_kind() {
    let (mut w, source) = world(0, 2);
    let cards = w.zones.contents(ZoneId::Hand(P1));
    let mut spells = vec![];
    for (card, colorless) in cards.into_iter().zip([true, false]) {
        let face = face_mut(&mut w, card);
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.abilities.clear();
        face.power = None;
        face.toughness = None;
        face.color_indicator = None;
        face.mana_cost =
            (!colorless).then(|| fineprint_dsl::mana::ManaCostDSL::parse("{U}").expect("cost"));
        let req = CastRequest {
            object: card,
            caster: P1,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let spell = w.put_on_stack(&req);
        w.finish_entry(&req, spell, &Proposal::default())
            .expect("spell");
        spells.push(spell);
    }
    let mut ability = |triggered: bool| {
        let id = w.ids.issue().expect("id");
        let kind = if triggered {
            EntryKind::Triggered(crate::triggers::PendingTrigger {
                snapshot: None,
                occurrences: vec![],
                origin: crate::triggers::TriggerOrigin::Event,
                controller: P2,
                source: Some(source),
                ability_id: "test.trigger".into(),
                bindings: BTreeMap::new(),
                optional: false,
                responds_to_trigger: false,
                targets: vec![],
                modes: None,
            })
        } else {
            EntryKind::Activated
        };
        w.play.stack.push(StackEntry {
            id,
            source: Some(source),
            controller: P2,
            owner: P2,
            kind,
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        id
    };
    let triggered = ability(true);
    let activated = ability(false);
    let slot = serde_json::from_value(json!({"slot":0,"min":1,"max":1,"selector":{
        "zones":["STACK"],"op":"OR","conditions":[{"pred":"IS_COLORLESS"},
            {"pred":"HAS_DESIGNATION","kind":"TRIGGERED_ABILITY"}]}}))
    .expect("slot");
    let found = w.raw_candidates(&environment::context(P1, source), &slot);
    assert!(found.contains(&ChoiceTarget::Object(spells[0])));
    assert!(found.contains(&ChoiceTarget::Object(triggered)));
    assert!(!found.contains(&ChoiceTarget::Object(spells[1])));
    assert!(!found.contains(&ChoiceTarget::Object(activated)));
}

/// REQ-EVENT-001, REQ-LAYER-001. CR 305.6, 305.7, 614.12. The type chosen on entry is the land's
/// only land type, and the same answers give the same state on replay.
#[test]
fn req_event_001_entry_land_type_sets_the_subtype() {
    let (mut w, _) = world(0, 1);
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).expect("card").card;
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Land".into()];
    face.subtypes.clear();
    face.power = None;
    face.toughness = None;
    face.mana_cost = None;
    let types = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
    abilities(
        &mut w,
        object,
        json!([{"kind":"REPLACEMENT","abilityId":"test.choice",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"chosenLandType",
                "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE",
                    "candidates":{"ENUM":types}}}]},
        {"kind":"STATIC","abilityId":"test.type","effects":[{"type":"CHAR","layer":"4",
            "affected":{"ref":"SELF"},
            "modification":{"op":"SET_TYPES","chosenLandType":true}}]}]),
    );
    let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
        state.emit(
            c,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            }]),
        )?;
        Ok(())
    };
    let mut session = ChoiceSession::start(w.clone(), run).expect("starts");
    let req = session.pending().expect("a land type");
    let ChoicePayload::ChooseOptionOrValue { allowed, .. } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    assert_eq!(*allowed, AllowedValues::Texts(types.map(Into::into).into()));
    session
        .submit(
            req.request_id,
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Text("Swamp".into()),
            },
        )
        .expect("a listed type");
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished entry")
    };
    let now = state.zones.object_of_card(card).expect("entered");
    let view = crate::interp::InterpEnv::object(state, now).expect("land");
    assert!(view.characteristics.card_types.contains("Land"));
    let found: Vec<_> = types
        .into_iter()
        .filter(|name| view.characteristics.subtypes.contains(*name))
        .collect();
    assert_eq!(found, ["Swamp"]);
    let replay = ChoiceSession::replay(w, run, session.answers()).expect("replays");
    assert_eq!(session.state_hash(), replay.state_hash());
}

/// REQ-EVENT-001. CR 603.12, 707.5. The reflexive exile follows only an entry that copied a card.
#[test]
fn req_event_001_copied_card_is_exiled_when_it_was_copied() {
    for take in [true, false] {
        let (mut w, _) = world(1, 1);
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let top = w.zones.contents(ZoneId::Library(P1))[0];
        let donor = w
            .move_card(top, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("graveyard");
        abilities(&mut w, donor, json!([]));
        abilities(
            &mut w,
            object,
            json!([{"kind":"REPLACEMENT","abilityId":"test.copy","optional":true,
                "tierHint":"COPY_ETB",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"},
                    "filters":{"exileCopied":true}},
                "replaceWith":[{"op":"COPY_ENTRY",
                    "selector":{"zones":["GRAVEYARD"],"pred":"IS_CARD_OR_TOKEN"}}]}]),
        );
        let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
            state.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                }]),
            )?;
            Ok(())
        };
        let mut session = ChoiceSession::start(w, run).expect("starts");
        let request = session.pending().expect("optional copy").request_id;
        session
            .submit(
                request,
                ChoiceResponse::SubmitObjectSelection {
                    objects: if take { vec![donor] } else { vec![] },
                },
            )
            .expect("answer");
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished entry")
        };
        // It waits for the stack; the card has not moved yet.
        assert_eq!(state.play.waiting.len(), usize::from(take));
        assert!(state.zones.object(donor).is_some());
    }
}

/// REQ-CAST-001. CR 307.5, 601.3. "Only any time they could cast a sorcery" leaves an instant
/// castable in its caster's own main phase with an empty stack and at no other time.
#[test]
fn req_cast_001_sorcery_timing_prohibition() {
    let (mut w, source) = world(4, 1);
    let card = w.zones.contents(ZoneId::Hand(P1))[0];
    let face = face_mut(&mut w, card);
    face.card_types = vec!["Instant".into()];
    face.subtypes.clear();
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").expect("cost"));
    face.abilities = serde_json::from_value(json!([{"kind":"SPELL","abilityId":"test.gain",
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]))
    .expect("spell");
    let mut limited = w.clone();
    abilities(
        &mut limited,
        source,
        json!([{"kind":"STATIC","abilityId":"test.window","effects":[
            {"type":"RULE","kind":"PROHIBITION","action":"CAST",
                "players":{"players":"ALL_PLAYERS"},"exceptTiming":"SORCERY"}]}]),
    );
    for (active, free, bound) in [(P1, true, true), (P2, true, false)] {
        for (state, expected) in [(&w, free), (&limited, bound)] {
            let mut state = state.clone();
            main_phase(&mut state, active);
            state.rebuild_statics().expect("statics");
            state.play.rules = state.live_rules().expect("rules");
            let offered = state.priority_actions(P1).iter().any(
                |a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if *object == card),
            );
            assert_eq!(offered, expected, "{active:?}");
        }
    }
}

/// REQ-DSL-013. CR 611.2c, 702.11b. A resolved "you gain hexproof" names one player for good.
#[test]
fn req_dsl_013_resolved_player_hexproof_binds_its_player() {
    let (mut w, source) = world(1, 0);
    main_phase(&mut w, P1);
    let grant = op(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"TARGETING_RULE","keyword":"HEXPROOF",
            "sources":"OPPONENTS","target_player":{"ref":"CONTROLLER"}}]}));
    let mut c = ChoiceContext::auto_default();
    w.instruction(&mut c, &environment::context(P1, source), &grant)
        .expect("resolves");
    let rules = w.live_rules().expect("rules");
    let [entry] = rules.entries(RuleKind::TargetingRule) else {
        panic!("one protection")
    };
    assert_eq!(entry.modification.params["target_player"], json!(P1.get()));
}
