// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live stack adapter checks for REQ-CAST-002/003 and REQ-SBA-001.
use super::super::host_tests::{with_choices, world};
use super::*;
use crate::api::test_support::{P1, P2};
use crate::effects::EffectHost;
use serde_json::json;

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).expect("card").card;
    &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
}
fn setup(ty: &str) -> (World, ObjectId, ObjectId) {
    let (mut w, host) = world(0, 1);
    let object = GameStartHost::hand(&w, P1)[0];
    let f = face_mut(&mut w, object);
    f.card_types = vec![ty.into()];
    f.abilities.clear();
    f.subtypes.clear();
    (w, host, object)
}
fn request(object: ObjectId, mode: &str) -> CastRequest {
    CastRequest {
        object,
        caster: P1,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: mode.into(),
        },
    }
}

/// REQ-CAST-003. CR 707.10. The copier can differ from the resolving controller.
#[test]
fn req_cast_003_copy_recipient_controls_new_stack_object() {
    let (mut w, _, object) = setup("Instant");
    let req = request(object, "NORMAL");
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default())
        .expect("spell");
    with_choices(w, |w, c| {
        let ctx = super::super::environment::context(P1, spell);
        let instruction: Instruction = serde_json::from_value(json!({
            "op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"},
            "copier":{"ref":"EACH_OPPONENT"}
        }))
        .unwrap();
        w.stack_instruction(c, &ctx, &instruction).unwrap();
        let copy = w.play.stack.last().unwrap();
        assert_eq!((copy.controller, copy.owner), (P2, P2));
        assert_ne!(copy.id, spell);
        assert_eq!(w.play.stack[0].controller, P1);
        assert!(w.play.cast.is_empty());
    });
}

/// REQ-CAST-003, REQ-CORE-006. CR 707.10c. The selected player
/// makes both decisions and the copy outlives the original spell.
#[test]
fn req_cast_003_copy_recipient_retains_retarget_choice_and_replays() {
    use crate::choice::{ChoiceResponse, ChoiceSession, Status};
    let (mut w, _, object) = setup("Instant");
    face_mut(&mut w, object).abilities.push(
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"offer","targets":[
                {"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}
            ],"effect":[{"op":"MAY","player":{"ref":"TARGET","slot":0},"body":[
                {"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"},
                    "copier":{"ref":"TARGET","slot":0},"newTargets":true}
            ]}]
        }))
        .unwrap(),
    );
    let req = request(object, "NORMAL");
    let spell = w.put_on_stack(&req);
    let p = Proposal {
        targets: vec![vec![ChoiceTarget::Player(P2)]],
        ..Proposal::default()
    };
    w.finish_entry(&req, spell, &p).unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.resolve_top(c);
    for response in [ChoiceResponse::No, ChoiceResponse::Yes] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().expect("copy offer");
        assert_eq!(request.chooser, P2);
        session
            .submit(request.request_id, response.clone())
            .unwrap();
        let accept = response == ChoiceResponse::Yes;
        if accept {
            let targets = session.pending().expect("retarget option");
            assert_eq!(targets.chooser, P2);
            session.submit_default(targets.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unresolved choice")
        };
        assert_eq!(state.play.stack.len(), usize::from(accept));
        if let Some(copy) = state.play.stack.last() {
            assert_ne!(copy.id, spell);
            assert_eq!(copy.controller, P2);
        }
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-CAST-003. CR 707.10, 707.10c, 115.7f, 704.5e.
#[test]
fn req_cast_003_copy_choices_and_division_are_independent() {
    let (mut w, _, object) = setup("Instant");
    face_mut(&mut w, object).abilities.push(
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"aim","effect":[],
            "targets":[{"slot":3,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}]
        }))
        .expect("target"),
    );
    let req = request(object, "NORMAL");
    let target = ChoiceTarget::Player(P1);
    let p = Proposal {
        modes: vec![2],
        costs: CostChoice {
            x: Some(6),
            additional: vec![0],
            ..Default::default()
        },
        targets: vec![vec![target]],
        division: Some(vec![(target, 6)]),
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &p).expect("bind");
    with_choices(w, |w, c| {
        let ctx = super::super::environment::context(P2, spell);
        w.stack_instruction(
            c,
            &ctx,
            &Instruction::CopySpellOrAbility {
                grants: None,
                for_each_target: None,
                objects: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                new_targets: None,
                copier: None,
                except: None,
            },
        )
        .expect("copy");
        let copy = w.play.stack.last().expect("copy");
        assert_eq!((copy.controller, copy.owner), (P2, P2));
        let id = copy.id;
        assert_ne!(id, spell);
        assert_eq!(w.stack_object(id).expect("copy").proposal, p);
        assert!(w.play.cast.is_empty());
        let replacement = ChoiceTarget::Player(P2);
        w.retarget(id, &[vec![replacement]]);
        let changed = w.stack_object(id).expect("changed").proposal;
        assert_eq!(changed.division, Some(vec![(replacement, 6)]));
        assert_eq!(changed.targets, [vec![replacement]]);
        assert_eq!(w.stack_object(spell).expect("original").proposal, p);
        let card = w.zones.object(id).expect("spell").card;
        w.resolve_top(c).expect("resolve");
        assert!(!w.play.proposals.contains_key(&id));
        w.sba_pass(c).expect("cleanup");
        assert!(w.zones.object_of_card(card).is_none());
        assert!(w.zones.object(spell).is_some());
    });
}

/// REQ-CAST-002. CR 702.103c, 702.103e, 702.26b, 707.10f.
#[test]
fn req_cast_002_bestow_copy_losing_target_becomes_unattached_token() {
    let (mut w, host, object) = setup("Creature");
    face_mut(&mut w, host).card_types = vec!["Creature".into()];
    let req = request(object, "BESTOW");
    let spell = w.put_on_stack(&req);
    let p = Proposal {
        targets: vec![vec![ChoiceTarget::Object(host)]],
        ..Default::default()
    };
    w.finish_entry(&req, spell, &p).expect("bind");
    let copy = w.put_copy_on_stack(spell, P2, &p);
    let card = w.zones.object(copy).expect("spell").card;
    assert!(w.events.markers().is_spell_copy(card));
    for lost in [true, false] {
        with_choices(w.clone(), |w, c| {
            w.permanents.set_phased_out(host, lost).expect("phase");
            w.resolve_top(c).expect("copy resolves");
            let token = w.zones.object_of_card(card).expect("token");
            assert_eq!(w.permanents.get(token).expect("entered").controller(), P2);
            assert!(w.events.markers().is_token(card));
            assert!(!w.events.markers().is_spell_copy(card));
            assert_eq!(
                w.permanents.attached_to(token),
                (!lost).then_some(AttachTarget::Permanent(host))
            );
        });
    }
}

fn aura(w: &mut World, object: ObjectId, selector: serde_json::Value) {
    let f = face_mut(w, object);
    f.subtypes = vec!["Aura".into()];
    let mut a = crate::layers::keyword_counter_ability("ENCHANT");
    if let AbilityAST::Keyword(k) = &mut a {
        k.params = Some(serde_json::from_value(json!({"object":selector})).expect("params"));
    }
    f.abilities.push(a);
}
/// REQ-CAST-002, REQ-DSL-014. CR 602.2, 701.12, 702.65. Pay when
/// activating, then choose an optional exchange at resolution. There is
/// no opportunity to move the Aura to another legal player.
#[test]
fn req_cast_002_aura_swap_keeps_the_host_or_exchanges_nothing() {
    use crate::choice::{ChoiceResponse, ChoiceSession, Status};
    for (legal, accept, leaves) in [
        (true, true, false),
        (true, false, false),
        (false, false, false),
        (true, false, true),
    ] {
        let (mut w, source, incoming) = setup("Enchantment");
        let face = face_mut(&mut w, source);
        face.card_types = vec!["Enchantment".into()];
        face.abilities.clear();
        aura(&mut w, source, json!({"player":true}));
        face_mut(&mut w, source).abilities.push(
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"exchange","keyword":"AURA_SWAP",
                "params":{"cost":{"cost":"PAY_LIFE","amount":{"LITERAL":2}}}
            }))
            .unwrap(),
        );
        let selector = if legal {
            json!({"player":true})
        } else {
            json!({"pred":"IS_LAND","zones":["BATTLEFIELD"]})
        };
        aura(&mut w, incoming, selector);
        w.attach_entrant(source, AttachTarget::Player(P2)).unwrap();
        let old = w.zones.object(source).unwrap().card;
        let new = w.zones.object(incoming).unwrap().card;
        let action = ChoiceResponse::Activate {
            object: source,
            ability_id: "exchange.k0".into(),
        };
        assert!(w.priority_actions(P1).contains(&action));
        w.perform(P1, &action, &mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(w.play.stack.len(), 1);
        assert_eq!(w.game.player(P1).unwrap().life(), 18);
        if leaves {
            w.execute_one(GameEvent::ZoneChange {
                object: source,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            })
            .unwrap();
        }
        let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.resolve_top(c)?;
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        if legal && !leaves {
            let request = session.pending().expect("optional hidden selection");
            assert!(request.hidden);
            assert_eq!((request.min, request.max), (0, 1));
            let id = request.request_id;
            assert!(
                session
                    .submit(
                        id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![source]
                        }
                    )
                    .is_err()
            );
            let objects = if accept { vec![incoming] } else { vec![] };
            session
                .submit(id, ChoiceResponse::SubmitObjectSelection { objects })
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice")
        };
        assert!(state.play.stack.is_empty());
        assert_eq!(state.game.player(P1).unwrap().life(), 18);
        if accept {
            let exchanged = state.zones.object_of_card(new).unwrap();
            assert_eq!(
                state.permanents.attached_to(exchanged),
                Some(AttachTarget::Player(P2))
            );
            assert_eq!(
                state.zones.contents(ZoneId::Hand(P1)),
                [state.zones.object_of_card(old).unwrap()]
            );
            assert!(state.permanents.get(source).is_none());
        } else {
            assert_eq!(state.zones.contents(ZoneId::Hand(P1)), [incoming]);
            if !leaves {
                assert_eq!(
                    state.permanents.attached_to(source),
                    Some(AttachTarget::Player(P2))
                );
            }
        }
    }
}

/// REQ-CAST-002. CR 303.4a.
#[test]
fn req_cast_002_enchant_player_synthesizes_target() {
    let (mut w, _, object) = setup("Enchantment");
    aura(&mut w, object, json!({"player":true}));
    let req = request(object, "NORMAL");
    assert!(w.spell_supported(P1, object, w.face(object).expect("face")));
    let slots = CastState::target_slots(&w, &req, &[], &CostChoice::default());
    assert_eq!(
        slots[0].candidates,
        [ChoiceTarget::Player(P1), ChoiceTarget::Player(P2)]
    );
    let id = w.put_on_stack(&req);
    w.finish_entry(
        &req,
        id,
        &Proposal {
            targets: vec![vec![ChoiceTarget::Player(P2)]],
            ..Default::default()
        },
    )
    .expect("bind");
    let card = w.zones.object(id).expect("spell").card;
    with_choices(w, |w, c| {
        w.resolve_top(c).expect("resolve");
        let aura = w.zones.object_of_card(card).expect("Aura");
        assert_eq!(
            w.permanents.attached_to(aura),
            Some(AttachTarget::Player(P2))
        );
        w.sba_pass(c).expect("state based actions");
        assert!(w.permanents.get(aura).is_some());
    });
}
/// REQ-CAST-002. CR 303.4f, 303.4g.
#[test]
fn req_cast_002_untargeted_aura_entry_requires_legal_host() {
    for legal in [false, true] {
        let (mut w, host, object) = setup("Enchantment");
        face_mut(&mut w, host).card_types = vec![if legal { "Land" } else { "Artifact" }.into()];
        aura(
            &mut w,
            object,
            json!({"pred":"IS_LAND","zones":["BATTLEFIELD"]}),
        );
        let card = w.zones.object(object).expect("hand").card;
        with_choices(w, |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                }]),
            )
            .expect("enter");
            let new = w.zones.object_of_card(card).expect("card");
            if legal {
                assert_eq!(
                    w.permanents.attached_to(new),
                    Some(AttachTarget::Permanent(host))
                );
            } else {
                assert_eq!(new, object);
            }
        });
    }
}
/// REQ-SBA-001. CR 704.5e, 723.3c.
#[test]
fn req_sba_001_only_linked_prepared_copy_survives_in_exile() {
    let (mut w, source) = world(0, 0);
    let k = crate::layouts::PREPARED_DESIGNATION;
    w.permanents
        .set_designation(source, k, crate::state::DesignationValue::Flag)
        .expect("prepared");
    let mut make = |link| {
        let card = w.game.issue_card_id().expect("card");
        w.with_context(|ec| ec.create_card_copy(card, P1, ZoneKind::Exile, link))
            .expect("copy")
    };
    let prepared = make(Some(source));
    let normal = make(None);
    with_choices(w, |w, c| {
        w.sba_pass(c).expect("cleanup");
        assert!(w.zones.object(normal).is_none());
        assert!(w.zones.object(prepared).is_some());
        w.permanents.clear_designation(source, k).expect("clear");
        w.sba_pass(c).expect("cleanup");
        assert!(w.zones.object(prepared).is_none());
    });
}

/// REQ-CAST-002. CR 608.2g, 118.9.
#[test]
fn req_cast_002_cast_from_replaces_printed_mana_and_pays_alt_cost() {
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::expr::{ReferenceAST, ValueExpressionAST};
    for free in [false, true] {
        let (w, _, object) = setup("Instant");
        let session = ChoiceSession::start(w, move |w, c| {
            let ctx = super::super::environment::context(P1, object);
            w.stack_instruction(
                c,
                &ctx,
                &Instruction::CastFrom {
                    caster: None,
                    max_spells: None,
                    max_mana_value: None,
                    offer: None,
                    spell_filter: None,
                    exile_on_graveyard: None,
                    spend_as: None,
                    lands: None,
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    without_paying: Some(free),
                    alt_cost: (!free).then(|| {
                        vec![CostAST::PayLife {
                            amount: ValueExpressionAST::Literal(2),
                        }]
                    }),
                    alt_cost_keyword: None,
                    additional_cost: None,
                    transformed: None,
                },
            )?;
            assert_eq!(w.play.stack.len(), 1);
            assert_eq!(w.play.cast.len(), 1);
            assert!(w.play.nested_cost.is_none());
            w.resolve_top(c)
        })
        .expect("cast and resolve");
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected payment choice")
        };
        assert_eq!(
            state.game.player(P1).expect("caster").life(),
            if free { 20 } else { 18 }
        );
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
    }
}

/// REQ-CAST-003. CR 707.12, 704.5e.
#[test]
fn req_cast_003_cast_card_copy_retains_original_and_expires_after_resolution() {
    use crate::native::{NativeCall, NativeKey};
    let (mut w, _, object) = setup("Instant");
    let exiled = w
        .move_card(object, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .expect("exile");
    w.play.hooks.current = Some(super::super::environment::context(P2, exiled));
    with_choices(w, |w, c| {
        w.cast_card_copy(
            &NativeCall {
                key: &NativeKey::new("native.copy.cast_copy_of_card", 1),
                params: &BTreeMap::from([
                    ("objects".into(), json!({"ref":"SELF"})),
                    ("withoutPaying".into(), json!(true)),
                ]),
                source: Some(exiled),
                controller: P2,
            },
            c,
        )
        .expect("cast");
        assert_eq!(w.play.cast.len(), 1);
        let copy = w.play.stack.last().expect("copy");
        let card = w.zones.object(copy.id).expect("spell").card;
        assert_eq!((copy.owner, copy.controller), (P2, P2));
        assert!(w.events.markers().is_card_copy(card));
        w.resolve_top(c).expect("resolve");
        w.sba_pass(c).expect("SBA");
        assert!(w.zones.object_of_card(card).is_none());
        assert_eq!(w.zones.contents(ZoneId::Exile), [exiled]);
    });
}

/// REQ-CAST-003. CR 707.10b.
#[test]
fn req_cast_003_ability_copy_keeps_the_source_when_control_changes() {
    use crate::resolve::StackEntry;
    let (mut w, source, object) = setup("Instant");
    let original = w.ids.issue().expect("ability identity");
    w.play.stack.push(StackEntry {
        id: original,
        source: Some(source),
        controller: P2,
        owner: P2,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![],
        has_intervening_if: false,
    });
    face_mut(&mut w, object).abilities.push(
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"duplicate",
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}],
            "effect":[{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}]
        }))
        .expect("response"),
    );
    let req = request(object, "NORMAL");
    assert!(w.can_announce(&req));
    let slots = CastState::target_slots(&w, &req, &[], &CostChoice::default());
    assert_eq!(slots[0].candidates, [ChoiceTarget::Object(original)]);
    let id = w.put_on_stack(&req);
    w.finish_entry(
        &req,
        id,
        &Proposal {
            targets: vec![slots[0].candidates.clone()],
            ..Default::default()
        },
    )
    .expect("cast");
    with_choices(w, |w, c| {
        w.resolve_top(c).expect("copy");
        assert_eq!(w.play.stack.len(), 2);
        let copy = w.play.stack.last().expect("copy");
        assert_ne!(copy.id, original);
        assert_eq!((copy.controller, copy.owner), (P1, P1));
        assert_eq!(copy.source, Some(source));
        assert!(w.zones.object(copy.id).is_none());
        w.resolve_top(c).expect("ability");
        assert_eq!(w.play.stack[0].id, original);
    });
}

/// REQ-CAST-002. CR 608.2g, 712.8b, 712.8c.
#[test]
fn req_cast_002_nested_cast_selects_a_legal_face() {
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let (mut w, _, object) = setup("Instant");
    let card = w.zones.object(object).expect("card").card;
    let def = Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition");
    def.layout = LayoutBehavior::DfcModal;
    let mut back = def.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    def.faces.push(back);
    let mut session =
        ChoiceSession::start(w, move |w, c| w.cast_nested(c, P1, object, Some(vec![])))
            .expect("nested cast");
    let request = session.pending().expect("choose a face").request_id;
    session
        .submit(request, ChoiceResponse::SelectModes { modes: vec![1] })
        .expect("back");
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected pending choice")
    };
    let spell = state.play.stack.last().expect("back face cast");
    assert!(state.play.back_faces.contains(&spell.id));
    assert_eq!(state.face(spell.id).expect("cast face").name, "test.back");
}

/// REQ-CAST-003, REQ-API-002, REQ-CORE-004. Copies of hidden spells
/// expose only the copiable profile, both on the stack and as tokens.
/// CR 708.2, 702.37a, 702.168a, 707.10f, 708.5.
#[test]
fn req_cast_003_face_down_spell_copy_keeps_only_public_values() {
    use crate::interp::InterpEnv;
    use crate::layouts::FaceDownProfile;
    for (mode, profile) in [
        ("MORPH", FaceDownProfile::default_2_2()),
        ("DISGUISE", FaceDownProfile::with_ward_2()),
    ] {
        let (mut w, _, object) = setup("Creature");
        let face = face_mut(&mut w, object);
        face.name = "test.hidden".into();
        face.abilities
            .push(crate::layers::keyword_counter_ability("FLYING"));
        let req = request(object, mode);
        let spell = w.put_on_stack(&req);
        let proposal = Proposal::default();
        w.finish_entry(&req, spell, &proposal).expect("announce");
        let original = w.zones.object(spell).unwrap().card;
        let copy = w.put_copy_on_stack(spell, P2, &proposal);
        w.check_action().expect("copy");
        let again = w.put_copy_on_stack(copy, P2, &proposal);
        w.check_action().expect("copy of copy");
        with_choices(w, |w, c| {
            for id in [again, copy] {
                let card = w.zones.object(id).unwrap().card;
                assert_ne!(card, original);
                assert_ne!(w.defs[&card].card_def_id, w.defs[&original].card_def_id);
                assert!(w.events.markers().is_spell_copy(card));
                assert_eq!(
                    w.object(id).unwrap().characteristics,
                    *profile.characteristics()
                );
                for player in [P1, P2] {
                    let view = w.play.knowledge.project(&w.zones, player).unwrap();
                    let visible = view.stack.iter().find(|item| item.id == id).unwrap();
                    assert_eq!(visible.card, Some(card));
                    assert!(!visible.face_down);
                    if player == P2 {
                        assert!(
                            view.stack
                                .iter()
                                .find(|item| item.id == spell)
                                .unwrap()
                                .card
                                .is_none()
                        );
                    }
                }
                w.resolve_top(c).expect("copy resolves");
                let token = w.zones.object_of_card(card).unwrap();
                assert!(w.events.markers().is_token(card));
                assert!(!w.events.markers().is_spell_copy(card));
                let permanent = w.permanents.get(token).unwrap();
                assert_eq!(permanent.controller(), P2);
                assert!(!permanent.status().face_down);
                assert_eq!(
                    w.object(token).unwrap().characteristics,
                    *profile.characteristics()
                );
                for player in [P1, P2] {
                    let view = w.play.knowledge.project(&w.zones, player).unwrap();
                    assert_eq!(
                        view.battlefield
                            .iter()
                            .find(|item| item.id == token)
                            .unwrap()
                            .card,
                        Some(card)
                    );
                }
                assert!(
                    !w.priority_actions(P2)
                        .contains(&ChoiceResponse::SpecialAction {
                            object: token,
                            kind: "TURN_FACE_UP".into(),
                        })
                );
                assert!(w.zones.object(spell).unwrap().face_down);
            }
        });
    }
}

/// REQ-EVENT-002, CR 707.10. A copied spell is a new object, never a cast.
#[test]
fn req_event_002_spell_copy_subject_and_actor() {
    let (mut w, watcher, object) = setup("Instant");
    face_mut(&mut w, watcher).abilities =
        vec![
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"copied","effect":[],
            "trigger":{"mode":"EVENT","event":{"kind":"COPIED","subject":{"op":"AND","conditions":[
                {"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
                {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]},
                "filters":{"spell":true},"bind":{"object":"$copy","player":"$actor"}}}
        })).unwrap(),
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"cast","effect":[],
            "trigger":{"mode":"EVENT","event":{"kind":"CAST"}}
        })).unwrap(),
    ];
    let req = request(object, "NORMAL");
    let spell = w.put_on_stack(&req);
    let proposal = Proposal::default();
    w.finish_entry(&req, spell, &proposal).unwrap();
    w.create_stack_copy(spell, P2, &proposal).unwrap();
    assert!(w.play.waiting.is_empty());
    let copy = w.create_stack_copy(spell, P1, &proposal).unwrap();
    assert_ne!(copy, spell);
    assert_eq!(w.play.waiting.len(), 1);
    let pending = &w.play.waiting[0].0;
    assert_eq!(
        pending.bindings["$copy"],
        crate::triggers::EventField::Object(copy)
    );
    assert_eq!(
        pending.bindings["$actor"],
        crate::triggers::EventField::Player(P1)
    );
}

/// REQ-CAST-002, REQ-SBA-001. CR 723.3a-c and 704.5e.
#[test]
fn req_cast_002_prepared_entry_lifetime_and_repreparation() {
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let (mut w, host, object) = setup("Artifact");
    let card = w.zones.object(object).unwrap().card;
    let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
    d.layout = LayoutBehavior::Preparation;
    let mut back = d.faces[0].clone();
    back.name = "test.prepare".into();
    back.card_types = vec!["Instant".into()];
    back.face_kind = FaceKind::PrepareSpell;
    back.power = None;
    back.toughness = None;
    d.faces.push(back);
    d.faces[0].abilities.push(
        serde_json::from_value(json!({
            "abilityId":"test.ready","kind":"REPLACEMENT",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"prepared":true}}]
        }))
        .unwrap(),
    );
    with_choices(w, |w, c| {
        let k = crate::layouts::PREPARED_DESIGNATION;
        w.prepare_permanent(host, false).unwrap();
        assert!(w.permanents.get(host).unwrap().designation(k).is_none());
        w.emit(
            c,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            }]),
        )
        .unwrap();
        let id = w.zones.object_of_card(card).unwrap();
        assert!(w.permanents.get(id).unwrap().designation(k).is_some());
        let copy = w.zones.contents(ZoneId::Exile)[0];
        let key = w.zones.object(copy).unwrap().card;
        assert_eq!(w.events.markers().prepared_source(key, copy), Some(id));
        let ctx = crate::api::host::environment::context(P1, id);
        for value in [true, false, true] {
            let action: Instruction = serde_json::from_value(json!({
                "op":"SET_DESIGNATION","kind":"prepared","value":value,"to":{"ref":"SELF"}
            }))
            .unwrap();
            w.instruction(c, &ctx, &action).unwrap();
            w.sba_pass(c).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Exile).len(), usize::from(value));
        }
        let next = w.zones.contents(ZoneId::Exile)[0];
        assert_ne!(next, copy);
        w.permanents.set_phased_out(id, true).unwrap();
        w.sba_pass(c).unwrap();
        assert!(w.zones.contents(ZoneId::Exile).is_empty());
        w.phasing_step(P1).unwrap();
        let returned = w.zones.contents(ZoneId::Exile)[0];
        assert_ne!(returned, next);
    });
}

/// REQ-CAST-002, REQ-SBA-001. CR 303.4a-c, 400.7, 701.3d.
#[test]
fn req_event_001_graveyard_aura_tracks_just_one_incarnation() {
    let (mut w, _) = world(0, 2);
    let hand = GameStartHost::hand(&w, P1);
    let (spell, host) = (hand[0], hand[1]);
    for (id, kind) in [(spell, "Enchantment"), (host, "Instant")] {
        let f = face_mut(&mut w, id);
        f.card_types = vec![kind.into()];
        f.abilities.clear();
        f.subtypes.clear();
    }
    aura(
        &mut w,
        spell,
        json!({"pred":"HAS_CARD_TYPE","value":{"name":"Instant"},"zones":["GRAVEYARD"]}),
    );
    let req = request(spell, "NORMAL");
    let host_card = w.zones.object(host).unwrap().card;
    let aura_card = w.zones.object(spell).unwrap().card;
    let movement = |object, dest| {
        EventBatch::from_events(vec![GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(dest),
            cause: ZoneChangeCause::Other,
        }])
    };
    with_choices(w, |w, c| {
        w.emit(c, movement(host, ZoneKind::Graveyard)).unwrap();
        let grave = w.zones.object_of_card(host_card).unwrap();
        let slots = CastState::target_slots(w, &req, &[], &CostChoice::default());
        assert_eq!(slots[0].candidates, [ChoiceTarget::Object(grave)]);
        let id = w.put_on_stack(&req);
        w.finish_entry(
            &req,
            id,
            &Proposal {
                targets: vec![vec![ChoiceTarget::Object(grave)]],
                ..Default::default()
            },
        )
        .unwrap();
        w.resolve_top(c).unwrap();
        let source = w.zones.object_of_card(aura_card).unwrap();
        assert_eq!(
            w.permanents.attached_to(source),
            Some(AttachTarget::Card(grave))
        );
        w.sba_pass(c).unwrap();
        assert!(w.permanents.get(source).is_some());
        w.emit(c, movement(grave, ZoneKind::Exile)).unwrap();
        assert_eq!(w.permanents.attached_to(source), None);
        let exiled = w.zones.object_of_card(host_card).unwrap();
        w.emit(c, movement(exiled, ZoneKind::Graveyard)).unwrap();
        assert_ne!(w.zones.object_of_card(host_card).unwrap(), grave);
        w.sba_pass(c).unwrap();
        assert!(w.permanents.get(source).is_none());
        assert_eq!(
            w.zones
                .object(w.zones.object_of_card(aura_card).unwrap())
                .unwrap()
                .zone,
            ZoneId::Graveyard(P1)
        );
    });
}

/// REQ-CAST-002. CR 702.5a-c, 303.4c. A conditional Aura never counts itself.
#[test]
fn req_cast_002_aura_must_keep_another_aura() {
    let (mut w, host) = world(0, 2);
    let hand = GameStartHost::hand(&w, P1);
    face_mut(&mut w, host).card_types = vec!["Land".into()];
    for &id in &hand {
        let f = face_mut(&mut w, id);
        f.card_types = vec!["Enchantment".into()];
        f.abilities.clear();
        f.subtypes.clear();
    }
    aura(
        &mut w,
        hand[0],
        json!({"pred":"IS_LAND","zones":["BATTLEFIELD"]}),
    );
    aura(
        &mut w,
        hand[1],
        json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_LAND"},{"pred":"HAS_DESIGNATION","kind":"OTHER_AURA"}]}),
    );
    let req = request(hand[1], "NORMAL");
    let ids = hand
        .iter()
        .map(|id| w.zones.object(*id).unwrap().card)
        .collect::<Vec<_>>();
    let movement = |object, dest| {
        EventBatch::from_events(vec![GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(dest),
            cause: ZoneChangeCause::Other,
        }])
    };
    with_choices(w, |w, c| {
        let candidates = |w: &World| {
            CastState::target_slots(w, &req, &[], &CostChoice::default())[0]
                .candidates
                .clone()
        };
        assert!(candidates(w).is_empty());
        w.emit(c, movement(hand[0], ZoneKind::Battlefield)).unwrap();
        assert_eq!(candidates(w), [ChoiceTarget::Object(host)]);
        w.emit(c, movement(hand[1], ZoneKind::Battlefield)).unwrap();
        let original = w.zones.object_of_card(ids[0]).unwrap();
        let dependent = w.zones.object_of_card(ids[1]).unwrap();
        w.sba_pass(c).unwrap();
        assert_eq!(
            w.permanents.attached_to(dependent),
            Some(AttachTarget::Permanent(host))
        );
        w.emit(c, movement(original, ZoneKind::Hand)).unwrap();
        w.sba_pass(c).unwrap();
        assert!(w.permanents.get(dependent).is_none());
    });
}

/// REQ-CAST-002, REQ-DSL-010. The uncastable land is not offered
/// with the spell. Selecting none is a valid private decision.
#[test]
fn req_cast_002_binding_a_private_cast_candidate() {
    use crate::choice::{ChoiceSession, Status};
    for (possible, accept) in [(false, false), (true, false), (true, true)] {
        let (mut w, source) = world(0, 2);
        let hand = GameStartHost::hand(&w, P1);
        let land = hand[0];
        let card = hand[1];
        // The shared world initially fills both hands with creatures.
        for id in [land, card] {
            let face = face_mut(&mut w, id);
            let ty = if possible && id == card {
                "Instant"
            } else {
                "Land"
            };
            face.card_types = vec![ty.into()];
            face.abilities.clear();
            face.subtypes.clear();
        }
        let step:Instruction=serde_json::from_value(json!({
            "op":"CHOOSE_FROM","choice":{
                "kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":true,
                "revealTo":{"ref":"CONTROLLER"},"min":{"LITERAL":0},"max":{"LITERAL":1},
                "candidates":{"SELECTOR":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}
            },"bind":"$castChoice",
            "body":[{"op":"CAST_FROM","objects":{"ref":"BOUND","var":"$castChoice"},"withoutPaying":true}]
        })).unwrap();
        let mut session = ChoiceSession::start(w, move |w, c| {
            let ctx = super::super::environment::context(P1, source);
            w.instruction(c, &ctx, &step)?;
            assert_eq!(w.play.stack.len(), usize::from(accept));
            if accept {
                w.resolve_top(c)?;
            }
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        if possible {
            let choice = session.pending().expect("offer a private cast").clone();
            assert_eq!((choice.chooser, choice.min, choice.max), (P1, 0, 1));
            assert!(choice.hidden);
            assert_eq!(choice.reveal_to, [P1]);
            assert!(
                session
                    .submit(
                        choice.request_id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![land]
                        }
                    )
                    .is_err()
            );
            let objects = if accept { vec![card] } else { vec![] };
            session
                .submit(
                    choice.request_id,
                    ChoiceResponse::SubmitObjectSelection { objects },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected prompt")
        };
        assert_eq!(
            state.zones.contents(ZoneId::Hand(P1)).len(),
            2 - usize::from(accept)
        );
        assert_eq!(
            state.zones.contents(ZoneId::Graveyard(P1)).len(),
            usize::from(accept)
        );
    }
}

/// CR 303.4f–i, 301.5. If the specified host is gone or illegal, a
/// different legal host cannot be substituted. Equipment still enters.
#[test]
fn req_dsl_010_attached_entry_keeps_the_specified_host() {
    use crate::interp::{EvalContext, Referent};
    for equipment in [false, true] {
        for valid in [None, Some(false), Some(true)] {
            let (mut w, host) = world(1, 1);
            let object = GameStartHost::hand(&w, P1)[0];
            let card_face = face_mut(&mut w, object);
            card_face.card_types = vec![if equipment { "Artifact" } else { "Enchantment" }.into()];
            card_face.subtypes.clear();
            card_face.abilities.clear();
            let ty = if valid == Some(false) {
                "Land"
            } else {
                "Creature"
            };
            face_mut(&mut w, host).card_types = vec![ty.into()];
            let other = w.zones.contents(ZoneId::Library(P2))[0];
            face_mut(&mut w, other).card_types = vec!["Creature".into()];
            w.move_card(
                other,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
            if equipment {
                face_mut(&mut w, object).subtypes = vec!["Equipment".into()];
            } else {
                aura(
                    &mut w,
                    object,
                    json!({"pred":"IS_CREATURE","zones":["BATTLEFIELD"]}),
                );
            }
            let card = w.zones.object(object).unwrap().card;
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(object);
            ctx.bindings.insert(
                "$place".into(),
                valid.map(|_| Referent::Object(host)).into_iter().collect(),
            );
            let step = serde_json::from_value(
                json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD",
                "attachedTo":{"ref":"BOUND","var":"$place"},"tapped":true}),
            )
            .unwrap();
            with_choices(w, |w, c| {
                w.instruction(c, &ctx, &step).unwrap();
                let new = w.zones.object_of_card(card).unwrap();
                if valid == Some(true) {
                    assert_eq!(
                        w.permanents.attached_to(new),
                        Some(AttachTarget::Permanent(host))
                    );
                } else if equipment {
                    assert!(w.permanents.get(new).is_some());
                    assert_eq!(w.permanents.attached_to(new), None);
                } else {
                    assert_eq!(object, new);
                }
                assert!(w.play.hooks.entering.is_none());
            });
        }
    }
}

/// REQ-CAST-002, CR 614.1a and 616.1. The instruction's replacement
/// tracks the spell it cast, not copies, later incarnations or other exits.
#[test]
fn req_cast_002_grave_cast_destination_tracks_one_spell() {
    use fineprint_dsl::expr::ReferenceAST;
    for outcome in [None, Some(ZoneKind::Graveyard), Some(ZoneKind::Hand)] {
        let (mut w, _, object) = setup("Instant");
        let yard = w
            .move_card(object, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        with_choices(w, |w, c| {
            let ctx = super::super::environment::context(P1, yard);
            w.stack_instruction(
                c,
                &ctx,
                &Instruction::CastFrom {
                    caster: None,
                    max_spells: None,
                    max_mana_value: None,
                    offer: None,
                    spell_filter: None,
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    without_paying: Some(true),
                    alt_cost: None,
                    alt_cost_keyword: None,
                    additional_cost: None,
                    transformed: None,
                    exile_on_graveyard: Some(true),
                    spend_as: None,
                    lands: None,
                },
            )
            .unwrap();
            let id = w.play.stack.last().unwrap().id;
            assert!(w.play.stack_grave_exile.contains(&id));
            if let Some(destination) = outcome {
                let cause = if destination == ZoneKind::Graveyard {
                    ZoneChangeCause::CounterSpell
                } else {
                    ZoneChangeCause::Other
                };
                w.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest::new(destination),
                        cause,
                    }]),
                )
                .unwrap();
            } else {
                let ctx = super::super::environment::context(P2, id);
                w.stack_instruction(
                    c,
                    &ctx,
                    &Instruction::CopySpellOrAbility {
                        grants: None,
                        for_each_target: None,
                        objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                        new_targets: None,
                        copier: None,
                        except: None,
                    },
                )
                .unwrap();
                let copy = w.play.stack.last().unwrap().id;
                assert_ne!(copy, id);
                assert!(!w.play.stack_grave_exile.contains(&copy));
                w.resolve_top(c).unwrap();
                assert!(w.play.stack_grave_exile.contains(&id));
                w.resolve_top(c).unwrap();
            }
            assert!(w.play.stack_grave_exile.is_empty());
            let expected = if outcome == Some(ZoneKind::Hand) {
                ZoneId::Hand(P1)
            } else {
                ZoneId::Exile
            };
            assert_eq!(w.zones.contents(expected).len(), 1);
        });
    }
}

/// REQ-CAST-003, REQ-DSL-015. CR 400.7j, 707.12 and 704.5e.
/// The original remains in exile whichever way the player decides.
#[test]
fn req_cast_003_optional_card_copy_follows_only_the_exile_batch() {
    use crate::choice::{ChoiceResponse, ChoiceSession, Status};
    let (mut w, _) = world(1, 1);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    face.abilities.clear();
    face.subtypes.clear();
    let original = w.zones.object(object).unwrap().card;
    let other = w.zones.contents(ZoneId::Library(P2))[0];
    let unrelated = w
        .move_card(other, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let action: Instruction = serde_json::from_value(json!({
        "op":"FOLLOW_MOVE","bind":"$exiled","body":[
            {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"},
            {"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,"params":{
                "optional":true,"objects":{"ref":"BOUND","var":"$exiled"},"withoutPaying":true
            }}
        ]
    }))
    .unwrap();
    for response in [ChoiceResponse::Yes, ChoiceResponse::No] {
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::super::environment::context(P1, object);
            w.instruction(c, &ctx, &action)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let id = session.pending().expect("offer").request_id;
        session.submit(id, response.clone()).unwrap();
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected second choice")
        };
        let mut state = state.clone();
        let cast = response == ChoiceResponse::Yes;
        assert_eq!(state.play.cast.len(), usize::from(cast));
        if cast {
            state
                .resolve_top(&mut ChoiceContext::auto_default())
                .unwrap();
        }
        state.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
        let contents = state.zones.contents(ZoneId::Exile);
        assert!(contents.contains(&unrelated));
        assert!(contents.contains(&state.zones.object_of_card(original).unwrap()));
        assert_eq!(contents.len(), 2);
    }
}

/// REQ-CAST-002, REQ-CORE-006. CR 608.2b–c, 707.10b.
#[test]
fn req_cast_002_resolution_ordinals_ignore_fizzles_and_include_copies() {
    use crate::casting::CopyState;
    use crate::choice::{ChoiceSession, Status};
    use crate::resolve::{StackEntry, TargetRecord};
    use crate::turn::TurnHost;
    let (mut w, source) = world(0, 0);
    let original = w.ids.issue().unwrap();
    let test = |n, amount| {
        serde_json::from_value(json!({
            "op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
                "lhs":{"MEMORY":"ability.resolutionThisTurn.a"},"rhs":{"LITERAL":n}},
            "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":amount}}]
        }))
        .unwrap()
    };
    let entry = StackEntry {
        id: original,
        source: Some(source),
        controller: P1,
        owner: P1,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![test(1, 1), test(2, 4)],
        has_intervening_if: false,
    };
    w.play.stack.push(entry.clone());
    let copy = w.put_copy_on_stack(original, P2, &Proposal::default());
    assert_ne!(copy, original);
    let mut fizzle = entry.clone();
    fizzle.id = w.ids.issue().unwrap();
    fizzle.targets.push(TargetRecord {
        slot: 0,
        target: ChoiceTarget::Object(w.ids.issue().unwrap()),
    });
    w.play.stack.push(fizzle);
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.resolve_top(c)?;
        assert!(w.play.ability_resolutions.is_empty());
        w.resolve_top(c)?;
        w.resolve_top(c)
    };
    let session = ChoiceSession::start(w.clone(), run).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected choice")
    };
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
    assert_eq!(state.game.player(P1).unwrap().life(), 24);
    assert_eq!(state.game.player(P2).unwrap().life(), 21);
    assert_eq!(
        state
            .play
            .ability_resolutions
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [2]
    );

    let mut next = state.clone();
    let mut again = entry;
    again.id = next.ids.issue().unwrap();
    next.play.stack.push(again);
    let advance = |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.begin_turn(P2)?;
        assert!(w.play.ability_resolutions.is_empty());
        w.resolve_top(c)
    };
    let session = ChoiceSession::start(next.clone(), advance).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected choice")
    };
    assert_eq!(state.game.player(P1).unwrap().life(), 25);
    let replay = ChoiceSession::replay(next, advance, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
}

/// REQ-CAST-002, CR 113.7a, 113.9, 608.2h. A source can be controlled
/// by a different player and subsequently leave the battlefield.
#[test]
fn req_cast_002_stack_source_is_a_constraint_not_a_target() {
    use crate::resolve::StackEntry;
    let (mut w, source, object) = setup("Instant");
    face_mut(&mut w, source).card_types = vec!["Artifact".into()];
    let ability = w.ids.issue().unwrap();
    w.play.stack.push(StackEntry {
        id: ability,
        source: Some(source),
        controller: P2,
        owner: P2,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![],
        has_intervening_if: false,
    });
    let choices = |w: &World, kind: &str, whose: &str| {
        let slot = serde_json::from_value(
            json!({"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"],
            "pred":"CONTROLLED_BY","player":{"ref":whose}},"stackKind":"ABILITY",
            "stackTargets":{"source":{"pred":"HAS_CARD_TYPE","value":{"name":kind}}}}),
        )
        .unwrap();
        w.raw_candidates(&super::environment::context(P1, object), &slot)
    };
    assert!(choices(&w, "Artifact", "CONTROLLER").is_empty());
    assert!(choices(&w, "Creature", "EACH_OPPONENT").is_empty());
    assert_eq!(
        choices(&w, "Artifact", "EACH_OPPONENT"),
        [ChoiceTarget::Object(ability)]
    );
    w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    assert_eq!(
        choices(&w, "Artifact", "EACH_OPPONENT"),
        [ChoiceTarget::Object(ability)]
    );
    w.play.stack.last_mut().unwrap().source = None;
    assert!(choices(&w, "Artifact", "EACH_OPPONENT").is_empty());
}

/// REQ-CAST-002, REQ-EVENT-002. CR 611.2c, 614.12, 707.10.
/// A trigger's locked replacement follows the original spell to
/// entry. It is neither copiable text nor an ability of the result.
#[test]
fn req_event_002_boon_entry_excludes_the_copy() {
    let (mut w, host, object) = setup("Creature");
    let req = request(object, "NORMAL");
    let spell = w.put_on_stack(&req);
    let proposal = Proposal::default();
    w.finish_entry(&req, spell, &proposal).unwrap();
    let original = w.zones.object(spell).unwrap().card;
    let mut ctx = super::super::environment::context(P1, host);
    ctx.bindings.insert(
        "$enteringSpell".into(),
        vec![crate::interp::Referent::Object(spell)],
    );
    let grant = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"BOUND","var":"$enteringSpell"},
            "modification":{"op":"ADD_ABILITY","ability":{
                "kind":"REPLACEMENT","abilityId":"grant.entry",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapped":true}},
                               {"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":3}}]}}}]})).unwrap();
    with_choices(w, |w, c| {
        w.instruction(c, &ctx, &grant).unwrap();
        let copy = w.put_copy_on_stack(spell, P2, &proposal);
        let duplicate = w.zones.object(copy).unwrap().card;
        for (card, expected) in [(duplicate, 0), (original, 3)] {
            w.resolve_top(c).unwrap();
            let now = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.permanents.get(now).unwrap().status().tapped, expected > 0);
            assert_eq!(w.events.markers().counter(now, "charge"), expected);
        }
    });
}

/// REQ-CAST-002, REQ-CORE-004, REQ-CORE-006. The offer sees only
/// known, legal spell faces. Each answer locks just one cast, so the
/// same answer trace must replay the same stack (CR 601.3, 608.2g).
#[test]
fn req_cast_002_ordered_offers_lock_each_cast_and_respect_knowledge() {
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let (mut w, source) = world(1, 2);
    let hand = GameStartHost::hand(&w, P1);
    let secret = w.zones.contents(ZoneId::Library(P1))[0];
    for (id, name) in [
        (hand[0], "test.dual"),
        (hand[1], "test.single"),
        (secret, "test.secret"),
    ] {
        let face = face_mut(&mut w, id);
        face.abilities.clear();
        face.subtypes.clear();
        face.name = name.into();
        face.card_types = vec!["Instant".into()];
    }
    let dual = w.zones.object(hand[0]).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&dual).unwrap();
    def.layout = LayoutBehavior::DfcModal;
    let mut back = def.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    def.faces[0].card_types = vec!["Creature".into()];
    def.faces.push(back);
    for (limit, expected) in [
        ("ONE", vec![]),
        ("ONE", vec!["test.back"]),
        ("ANY", vec!["test.single"]),
        ("ANY", vec!["test.single", "test.back"]),
    ] {
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let step:Instruction=serde_json::from_value(json!({
                "op":"CAST_FROM","objects":{"zones":["LIBRARY","HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                "withoutPaying":true,"offer":limit,"spellFilter":{"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}}
            })).unwrap();
            let ctx = super::super::environment::context(P1, source);
            w.instruction(c, &ctx, &step)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        for (index, name) in expected.iter().enumerate() {
            let question = session
                .pending()
                .expect("choice from the remaining legal cards");
            assert!(question.hidden);
            assert_eq!(question.reveal_to, [P1]);
            let ChoicePayload::ChooseModes { labels, .. } = &question.payload else {
                panic!("expected spell offers")
            };
            assert_eq!(labels.len(), 3 - index);
            assert!(
                labels
                    .iter()
                    .all(|l| !l.contains("secret") && !l.contains("dual"))
            );
            let chosen = labels
                .iter()
                .position(|l| l.starts_with(*name))
                .expect("available face");
            session
                .submit(
                    question.request_id,
                    ChoiceResponse::SelectModes {
                        modes: vec![chosen as u32],
                    },
                )
                .unwrap();
        }
        if expected.is_empty() || limit == "ANY" && expected.len() < 2 {
            session
                .submit_default(session.pending().expect("may stop").request_id)
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("offer did not terminate")
        };
        assert_eq!(
            state
                .play
                .stack
                .iter()
                .map(|s| state.face(s.id).unwrap().name.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(state.play.nested_cost.is_none());
        assert!(state.play.spending.is_none());
        assert_eq!(
            state.play.knowledge.can_identify(&state.zones, P1, secret),
            Ok(false)
        );
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-CAST-002, REQ-DSL-010. Each player processes one match,
/// then the caster chooses from all of them at once. Both limits
/// must apply across owners and replay identically (CR 608.2g).
#[test]
fn req_cast_002_ordered_offers_combine_matches_and_debit_budgets() {
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    use fineprint_dsl::mana::ManaCostDSL;
    let (mut w, source) = world(2, 0);
    for (owner, name, cost) in [(P1, "test.first", "{2}"), (P2, "test.second", "{3}")] {
        let id = w.zones.contents(ZoneId::Library(owner))[0];
        let f = face_mut(&mut w, id);
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.abilities.clear();
        f.name = name.into();
        f.mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    }
    for (cap, budget, casts) in [(0, 5, 0), (2, 1, 0), (1, 5, 1), (2, 4, 1), (2, 5, 2)] {
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let op:Instruction=serde_json::from_value(json!({
                "op":"LIBRARY_UNTIL","player":{"players":"ALL_PLAYERS"},"filter":{"pred":"IS_CARD_OR_TOKEN"},
                "combined":true,"exile":true,"body":[{
                    "op":"CAST_FROM","objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"BOUND","var":"$libraryMatched"},
                    "offer":"ANY","withoutPaying":true,"maxSpells":{"LITERAL":cap},"maxManaValue":{"LITERAL":budget}
                }]
            })).unwrap();
            let ctx = super::super::environment::context(P1, source);
            w.instruction(c, &ctx, &op)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        for (index, name) in ["test.second", "test.first"].iter().take(casts).enumerate() {
            let prompt = session.pending().expect("choose among all players' cards");
            let ChoicePayload::ChooseModes { labels, .. } = &prompt.payload else {
                panic!("expected combined spell offer")
            };
            assert_eq!(labels.len(), 3 - index);
            let target = labels.iter().position(|l| l.starts_with(*name)).unwrap();
            session
                .submit(
                    prompt.request_id,
                    ChoiceResponse::SelectModes {
                        modes: vec![target as u32],
                    },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("limit not enforced")
        };
        assert_eq!(state.play.stack.len(), casts);
        assert!(state.play.stack.iter().all(|s| s.controller == P1));
        assert_eq!(state.zones.contents(ZoneId::Exile).len(), 2 - casts);
        assert!(state.play.nested_x_limit.is_none());
        for owner in [P1, P2] {
            assert_eq!(state.zones.contents(ZoneId::Library(owner)).len(), 1);
        }
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}
