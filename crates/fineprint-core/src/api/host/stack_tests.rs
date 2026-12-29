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
                objects: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                new_targets: None,
                copier: None,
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
                    max_spells: None,
                    max_mana_value: None,
                    offer: None,
                    spell_filter: None,
                    exile_on_graveyard: None,
                    spend_as: None,
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    without_paying: Some(free),
                    alt_cost: (!free).then(|| {
                        vec![CostAST::PayLife {
                            amount: ValueExpressionAST::Literal(2),
                        }]
                    }),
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
