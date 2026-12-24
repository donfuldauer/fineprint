// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Intrinsic entry counters and battle protectors of created tokens. Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::{with_choices, world};
use super::*;
use crate::choice::{ChoicePayload, ChoiceSession, Status};
use crate::effects::{EffectHost, StateHost};
use crate::interp::InterpEnv;
use fineprint_dsl::card::{CardFaceDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

/// The definition of the permanent `id`.
fn def(w: &mut World, id: ObjectId) -> &mut CardDefinitionDSL {
    let card = w.zones.object(id).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap()
}

/// Makes `f` a face of type `ty` with the printed number 3 where the type has one.
fn shape(f: &mut CardFaceDSL, ty: &str, subtypes: &[&str]) {
    f.card_types = vec![ty.into()];
    f.subtypes = subtypes.iter().map(|&s| s.into()).collect();
    f.abilities.clear();
    f.defense = (ty == "Battle").then_some(3);
    f.loyalty = (ty == "Luminary").then_some(3);
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
}

/// A world whose one permanent, of player 1, has the given type, without any counters.
fn original(ty: &str, subtypes: &[&str]) -> (World, ObjectId) {
    let (mut w, id) = world(3, 0);
    shape(&mut def(&mut w, id).faces[0], ty, subtypes);
    (w, id)
}

fn run(w: &mut World, c: &mut ChoiceContext<'_>, source: ObjectId, script: Value) {
    let i: Instruction = serde_json::from_value(script).unwrap();
    w.instruction(c, &environment::context(P1, source), &i)
        .unwrap();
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

/// "When this enters, if it has three or more `kind` counters on it, draw a card."
fn watcher(kind: &str) -> Value {
    json!({
        "kind":"TRIGGERED","abilityId":"counted",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "interveningIf":{"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":{"LITERAL":3}},
        "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
    })
}

/// REQ-SBA-001, REQ-SUB-001, REQ-CORE-001. CR 310.4b, 310.9a, 310.12a, 603.6a, 704.5v-w, 707.2.
#[test]
fn req_sba_001_battle_copy_enters_with_defense_and_protector() {
    for (subtypes, protector) in [(vec![], P1), (vec!["Siege"], P2)] {
        let (mut w, id) = original("Battle", &subtypes);
        def(&mut w, id).faces[0].abilities =
            vec![serde_json::from_value(watcher("defense")).unwrap()];
        with_choices(w, move |w, c| {
            run(w, c, id, copy());
            let [token] = tokens(w)[..] else {
                panic!("one token")
            };
            assert_eq!(counter(w, token, "defense"), 3);
            assert_eq!(counter(w, id, "defense"), 0);
            assert_eq!(w.sba_env.battle_protector(token), Some(protector));
            // The entering trigger saw the counters.
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.source, Some(token));
            w.play.waiting.clear();
            w.sba_pass(c).unwrap();
            assert_eq!(tokens(w), [token]);
        });
    }
}

/// REQ-SBA-001, REQ-SUB-001. CR 306.5b, 306.9, 707.2: the original's counters are not copied.
#[test]
fn req_sub_001_luminary_copy_enters_with_printed_loyalty() {
    for current in [1, 7] {
        let (mut w, id) = original("Luminary", &[]);
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Object(id),
            kind: "loyalty".into(),
            amount: current,
        })
        .unwrap();
        with_choices(w, move |w, c| {
            run(w, c, id, copy());
            let token = tokens(w)[0];
            assert_eq!(counter(w, token, "loyalty"), 3);
            assert_eq!(counter(w, id, "loyalty"), current);
            w.sba_pass(c).unwrap();
            assert_eq!(tokens(w), [token]);
        });
    }
}

/// REQ-DSL-010, REQ-CORE-001. CR 111.3, 306.5b, 310.4b, 603.6a. Two tokens of a catalog
/// definition enter at once, each complete.
#[test]
fn req_dsl_010_catalog_tokens_enter_with_printed_numbers() {
    for (ty, kind) in [("Battle", "defense"), ("Luminary", "loyalty")] {
        let (mut w, id) = world(3, 0);
        let mut d = defs().remove(0);
        d.card_def_id = "test.token".into();
        d.layout = LayoutBehavior::Token;
        shape(&mut d.faces[0], ty, &[]);
        d.faces[0].abilities = vec![serde_json::from_value(watcher(kind)).unwrap()];
        Arc::make_mut(&mut w.catalog).insert(d.card_def_id.clone(), d);
        with_choices(w, move |w, c| {
            run(
                w,
                c,
                id,
                json!({"op":"CREATE_TOKEN","tokenDef":"test.token","count":{"LITERAL":2}}),
            );
            let made = tokens(w);
            assert_eq!(made.len(), 2);
            for &t in &made {
                assert_eq!(counter(w, t, kind), 3);
            }
            let sources: Vec<_> = w.play.waiting.iter().map(|(t, _)| t.source).collect();
            assert_eq!(sources, [Some(made[0]), Some(made[1])]);
        });
    }
}

/// REQ-CORE-001, REQ-SUB-001. CR 614.16: a replacement of counters applies to these too.
#[test]
fn req_core_001_counter_doubler_applies_to_token_entry() {
    for (ty, kind) in [("Battle", "defense"), ("Luminary", "loyalty")] {
        let (mut w, id) = original(ty, &[]);
        def(&mut w, id).faces[0].abilities = vec![
            serde_json::from_value(json!({
                "abilityId":"double","kind":"REPLACEMENT",
                "match":{"event":"COUNTERS_PUT","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
            }))
            .unwrap(),
        ];
        with_choices(w, move |w, c| {
            run(w, c, id, copy());
            assert_eq!(counter(w, tokens(w)[0], kind), 6);
        });
    }
}

/// REQ-CORE-001. CR 111.3, 603.6a, 614.16. Tokens the replacement bus adds, and a card that
/// enters in the same batch, all complete one entry; the card's plan comes first.
#[test]
fn req_core_001_added_tokens_and_planned_cards_share_the_entry() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    use fineprint_base::ids::EffectId;
    let (mut w, id) = world(3, 1);
    let hand = GameStartHost::hand(&w, P1)[0];
    let ability = || vec![serde_json::from_value(watcher("defense")).unwrap()];
    let f = &mut def(&mut w, hand).faces[0];
    shape(f, "Battle", &[]);
    f.abilities = ability();
    let battle = def(&mut w, hand).clone();
    let mut create = || {
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(card, battle.clone());
        GameEvent::CreateToken {
            owner: P1,
            card,
            controller: None,
        }
    };
    let (asked, first, second) = (create(), create(), create());
    w.replacements
        .add(ReplacementEffect::new(
            EffectId::new(1),
            EventMatcher::new(BusEventKind::CreateToken),
            Action::Instead(vec![first, second]),
        ))
        .unwrap();
    with_choices(w, move |w, c| {
        let batch = EventBatch::from_events(vec![
            asked.clone(),
            GameEvent::ZoneChange {
                object: hand,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            },
        ]);
        w.emit(c, batch).unwrap();
        let mut entered = w.permanents.ids();
        entered.retain(|&o| o != id);
        assert_eq!(entered.len(), 3);
        assert_eq!(tokens(w).len(), 2);
        for &o in &entered {
            assert_eq!(counter(w, o, "defense"), 3);
            assert_eq!(w.sba_env.battle_protector(o), Some(P1));
        }
        assert_eq!(w.play.waiting.len(), 3);
        let order: Vec<_> = w
            .events
            .log()
            .batches()
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.instance.event() {
                GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(o),
                    ..
                } => Some(w.object(*o).unwrap().is_token),
                _ => None,
            })
            .collect();
        assert_eq!(order, [false, true, true]);
    });
}

/// REQ-SBA-001. CR 310.12a, 707.6: the token's controller chooses among their opponents,
/// whatever was chosen for the original.
#[test]
fn req_sba_001_siege_copy_asks_for_its_own_protector() {
    let (mut w, id) = original("Battle", &["Siege"]);
    w.game.add_player(30).unwrap();
    w.sba_env.set_battle_protector(id, P2);
    let third = PlayerId::new(3);
    let mut session = ChoiceSession::start(w, move |w, c| {
        run_pending(w, c, id)?;
        Ok::<(), Interrupt>(())
    })
    .unwrap();
    let request = session.pending().unwrap();
    assert_eq!(request.chooser, P1);
    assert_eq!(
        request.payload,
        ChoicePayload::ChoosePlayer {
            players: vec![P2, third]
        }
    );
    session
        .submit(
            request.request_id,
            ChoiceResponse::SubmitPlayer { player: third },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("extra choice")
    };
    let token = tokens(state)[0];
    assert_eq!(state.sba_env.battle_protector(token), Some(third));
    assert_eq!(state.sba_env.battle_protector(id), Some(P2));
    assert_eq!(counter(state, token, "defense"), 3);
}

fn run_pending(w: &mut World, c: &mut ChoiceContext<'_>, id: ObjectId) -> Result<(), Interrupt> {
    let i: Instruction = serde_json::from_value(copy()).unwrap();
    w.instruction(c, &environment::context(P1, id), &i)
}

/// REQ-OBJ-002. CR 707.8a: the face that is up gives the number, or none.
#[test]
fn req_obj_002_double_faced_copy_uses_the_face_that_is_up() {
    for (front, back, up, defense, loyalty) in [
        ("Battle", "Luminary", false, 3, 0),
        ("Battle", "Luminary", true, 0, 5),
        ("Battle", "Creature", true, 0, 0),
        ("Creature", "Luminary", false, 0, 0),
    ] {
        let (mut w, id) = original(front, &[]);
        let d = def(&mut w, id);
        d.layout = LayoutBehavior::DfcNonmodal;
        let mut other = defs().remove(0).faces.remove(0);
        other.name = "test.back".into();
        other.face_kind = FaceKind::Back;
        shape(&mut other, back, &[]);
        other.loyalty = other.loyalty.map(|_| 5);
        d.faces.push(other);
        w.permanents.get_mut(id).unwrap().transformed = up;
        with_choices(w, move |w, c| {
            run(w, c, id, copy());
            let token = tokens(w)[0];
            assert_eq!(counter(w, token, "defense"), defense);
            assert_eq!(counter(w, token, "loyalty"), loyalty);
        });
    }
}

/// REQ-OBJ-002. CR 708.2: a copy of a face-down permanent has neither type.
#[test]
fn req_obj_002_face_down_copy_gets_no_counters() {
    let (mut w, id) = original("Battle", &["Siege"]);
    w.permanents.set_face_down(id, true).unwrap();
    w.set_face_down_profile(id, "CLOAK").unwrap();
    with_choices(w, move |w, c| {
        run(w, c, id, copy());
        let token = tokens(w)[0];
        assert!(w.events.markers().counters(token).is_empty());
        assert_eq!(w.sba_env.battle_protector(token), None);
    });
}

/// REQ-OBJ-002. CR 707.2, 707.9b. The copied number remains, but a type that only a non-copy
/// effect gives does not make it count.
#[test]
fn req_obj_002_type_from_another_effect_gives_no_counters() {
    for (ty, kind) in [("Battle", "defense"), ("Luminary", "loyalty")] {
        for others in [false, true] {
            let (mut w, id) = original(ty, &[]);
            def(&mut w, id).faces[0].abilities = vec![
                serde_json::from_value(json!({
                    "kind":"STATIC","abilityId":"types","effects":[{"type":"CHAR","layer":"4",
                        "affected":{"zones":["BATTLEFIELD"]},
                        "modification":{"op":"ADD_TYPES","cardTypes":[ty]}}]
                }))
                .unwrap(),
            ];
            w.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .unwrap();
            w.game = crate::layers::statics::rebuild(&Board::of(&w).static_inputs(), false)
                .unwrap()
                .0;
            let except = if others { vec!["Artifact"] } else { vec![ty] };
            with_choices(w, move |w, c| {
                let mut script = copy();
                script["except"] = json!({"cardTypes":except});
                run(w, c, id, script);
                let token = tokens(w)[0];
                let view = w.object(token).unwrap().characteristics;
                assert!(view.card_types.contains(ty));
                assert_eq!(view.loyalty.or(view.defense), Some(3));
                assert_eq!(counter(w, token, kind), if others { 0 } else { 3 });
            });
        }
    }
}

/// REQ-DSL-010, REQ-SBA-001. A battle token without a printed number enters with no counters
/// but with a protector (docs/DECISIONS.md #393); CR 310.9a, 704.5w.
#[test]
fn req_dsl_010_battle_token_without_a_number() {
    let (w, id) = world(3, 0);
    with_choices(w, move |w, c| {
        run(
            w,
            c,
            id,
            json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Battle"]},"count":{"LITERAL":1}}),
        );
        let token = tokens(w)[0];
        assert!(w.events.markers().counters(token).is_empty());
        assert_eq!(w.sba_env.battle_protector(token), Some(P1));
        w.sba_pass(c).unwrap();
        assert!(w.permanents.get(token).is_none());
    });
}

/// REQ-DSL-010, REQ-CORE-001. CR 306.5b. The token of CR 701.71a has loyalty 0: the only
/// counters are those of the action, and creating it adds no counter event.
#[test]
fn req_dsl_010_empower_ally_token_gets_no_intrinsic_counter() {
    let (w, id) = world(3, 0);
    with_choices(w, move |w, c| {
        run(w, c, id, json!({"op":"EMPOWER_ALLY","n":{"LITERAL":2}}));
        let token = tokens(w)[0];
        assert_eq!(counter(w, token, "loyalty"), 2);
        let puts = w
            .events
            .log()
            .batches()
            .iter()
            .flat_map(|b| &b.events)
            .filter(|e| matches!(e.instance.event(), GameEvent::AddCounters { .. }))
            .count();
        assert_eq!(puts, 1);
    });
}
