// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The places that raise, pass on or leave out an error, each on one world.
use super::super::host_tests::{faults, with_choices, world};
use super::super::*;
use super::*;
use crate::casting::{self, ActivateOutcome, ActivateState, CastKind, CastRequest};
use crate::choice::{
    ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceSession, ChoiceTarget, ChoiceType,
    DefinitionError, Status, ValidatorContract, ValidatorRule, WorkLimit, WorkLimitKind,
};
use crate::effects::EffectHost;
use crate::events::DamageTarget;
use crate::layers::StampReason;
use crate::memory::SpellHistory;
use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect, Shield};
use crate::turn::TurnScheduler;
use fineprint_base::ids::EffectId;
use fineprint_dsl::effect::Instruction;

fn read(i: &Value) -> Instruction {
    serde_json::from_value(i.clone()).expect("instruction")
}

fn run(w: &mut World, c: &mut ChoiceContext<'_>, source: ObjectId, i: &Value) {
    w.instruction(c, &environment::context(P1, source), &read(i))
        .expect("never refused");
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).expect("player").life()
}

/// A new card of `owner` with this definition.
fn place(w: &mut World, d: &CardDefinitionDSL, owner: PlayerId, kind: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, d.clone());
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(kind))
        .expect("object");
    if kind == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).expect("permanent");
        w.game
            .stamp_object(id, StampReason::EntersZone)
            .expect("stamp");
    }
    id
}

/// The question which of these actions player 1 takes.
fn priority(c: &ChoiceContext<'_>, action: R) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: c.next_request_id(),
        chooser: P1,
        choice_type: ChoiceType::PriorityAction,
        reason: ChoiceReason {
            cr: "CR 734.1".into(),
            source: None,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: R::PassPriority,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::PriorityAction {
            actions: vec![action],
            can_pass: true,
            can_propose_shortcut: false,
        },
    }
}

/// The kinds of the faults in `w`.
fn kinds(w: &World) -> Vec<String> {
    faults(w).into_iter().map(|(kind, _)| kind).collect()
}

fn odd() -> ChoiceError {
    DefinitionError::new("secret reason")
        .of_ability("odd")
        .into()
}

fn above() -> ChoiceError {
    ChoiceError::WorkLimit(Box::new(WorkLimit::new(WorkLimitKind::Number, 2, 1)))
}

/// Player 1 has priority in the main phase of the second turn.
fn main_phase(w: &mut World) {
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(2);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    w.play.rules = w.live_rules().expect("rules");
    w.game.set_priority_player(Some(P1)).expect("player");
}

fn hurt(source: ObjectId, target: DamageTarget, amount: i64) -> GameEvent {
    GameEvent::Damage {
        source: Some(source),
        source_controller: Some(P1),
        target,
        amount,
        combat: false,
    }
}

// REQ-API-002, REQ-CAST-002, REQ-EVENT-001. CR 615.7, 120.4c. An answer that the bus refuses is refused
// through both of its wrappers, that of an event and that of the results of damage. It is no fault
// and no broken invariant: the same question stays, and the legal answer to it applies.
#[test]
fn req_event_001_refused_division_passes_the_bus_unchanged() {
    for of_result in [false, true] {
        let (mut w, victim) = world(0, 0);
        let plain = creature("test.plain", json!([]));
        let one = place(&mut w, &plain, P1, ZoneKind::Battlefield);
        let other = place(&mut w, &plain, P1, ZoneKind::Battlefield);
        let mut matcher = EventMatcher::new(BusEventKind::Damage);
        matcher.affected_player = Some(P2);
        let prevent = Action::Prevent { then: vec![] };
        let shield = ReplacementEffect::new(EffectId::new(900), matcher, prevent)
            .with_shield(Shield::Pool(4));
        w.replacements.add(shield).expect("shield");
        let both = vec![
            hurt(one, DamageTarget::Player(P2), 1),
            hurt(other, DamageTarget::Player(P2), 5),
        ];
        let events = if of_result {
            // The life gained for the damage is replaced by the damage to divide.
            let linked = creature("test.linked", json!([keyword("link", "LIFELINK")]));
            let linked = place(&mut w, &linked, P1, ZoneKind::Battlefield);
            let gained = EventMatcher::new(BusEventKind::LifeChange);
            let instead =
                ReplacementEffect::new(EffectId::new(901), gained, Action::Instead(both.clone()));
            w.replacements.add(instead).expect("replacement");
            vec![hurt(linked, DamageTarget::Object(victim), 1)]
        } else {
            both
        };
        let mut s = ChoiceSession::start(w, move |w, c| {
            w.emit(c, EventBatch::from_events(events.clone())).map(drop)
        })
        .expect("asks");
        let q = s.pending().expect("division").clone();
        assert_eq!(life(s.base(), P2), 20);
        let share = |a, b| R::SubmitDivision {
            assignments: vec![
                (ChoiceTarget::Object(one), a),
                (ChoiceTarget::Object(other), b),
            ],
        };
        for _ in 0..2 {
            let refused = s.submit(q.request_id, share(4, 0));
            assert!(
                matches!(refused, Err(ChoiceError::Invalid { .. })),
                "{of_result} {refused:?}"
            );
            assert_eq!(s.pending(), Some(&q));
        }
        s.submit(q.request_id, share(0, 4)).expect("legal");
        let Status::Done { state, .. } = s.status() else {
            panic!("one question")
        };
        assert_eq!(life(state, P2), 18, "{of_result}");
        assert_eq!(life(state, P1), 20);
        assert_eq!(kinds(state), Vec::<String>::new());
    }
}

// REQ-API-002, REQ-CAST-001. CR 601.2, 734.1. An activation that is impossible from the start is
// refused before anything is asked, paid or changed. The player still has the same question.
#[test]
fn req_api_002_impossible_activations_are_refused() {
    let tap = |mana: bool| {
        let effect = if mana {
            json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}])
        } else {
            json!([gain(&lit(1))])
        };
        json!({"kind":"ACTIVATED","abilityId":"tap","isManaAbility":mana,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":effect})
    };
    let ban = json!({"kind":"STATIC","abilityId":"ban","functionsIn":["BATTLEFIELD"],"effects":[
        {"type":"RULE","kind":"PROHIBITION","players":{"ref":"CONTROLLER"},"action":"ACTIVATE"}]});
    const MANA: &str = "the mana ability can't be activated";
    const OTHER: &str = "the ability can't be activated";
    for (name, d, owner, tapped, banned, why) in [
        (
            "tapped mana source",
            thing("test.a", json!([tap(true)])),
            P1,
            true,
            false,
            Some(MANA),
        ),
        (
            "mana source",
            thing("test.a", json!([tap(true)])),
            P1,
            false,
            false,
            None,
        ),
        (
            "not its controller",
            thing("test.a", json!([tap(false)])),
            P2,
            false,
            false,
            Some(OTHER),
        ),
        (
            "prohibited",
            thing("test.a", json!([tap(false)])),
            P1,
            false,
            true,
            Some(OTHER),
        ),
        (
            "legal",
            thing("test.a", json!([tap(false)])),
            P1,
            false,
            false,
            None,
        ),
    ] {
        let (mut w, _) = world(1, 0);
        let id = place(&mut w, &d, owner, ZoneKind::Battlefield);
        if banned {
            place(
                &mut w,
                &thing("test.ban", json!([ban])),
                P1,
                ZoneKind::Battlefield,
            );
        }
        w.rebuild_statics().expect("statics");
        w.permanents.set_tapped(id, tapped).expect("status");
        main_phase(&mut w);
        let before = w.state_hash();
        let action = R::Activate {
            object: id,
            ability_id: "tap".into(),
        };
        let offered = action.clone();
        let mut s = ChoiceSession::start(w, move |w, c| {
            match c.ask(priority(c, offered.clone()))? {
                R::PassPriority => Ok(()),
                a => w.perform(P1, &a, c),
            }
        })
        .expect("asks");
        let q = s.pending().expect("question").clone();
        let result = s.submit(q.request_id, action);
        if let Some(why) = why {
            let Err(ChoiceError::Invalid {
                request_id,
                explanation,
            }) = result
            else {
                panic!("{name}: {result:?}")
            };
            assert_eq!(
                (request_id, explanation.as_str()),
                (q.request_id, why),
                "{name}"
            );
            assert_eq!(s.pending(), Some(&q), "{name}");
            s.submit(q.request_id, R::PassPriority).expect("goes on");
        } else {
            assert!(result.is_ok(), "{name}: {result:?}");
        }
        let Status::Done { state, .. } = s.status() else {
            panic!("{name}: no other question")
        };
        assert_eq!(state.state_hash() == before, why.is_some(), "{name}");
        let is_tapped = state.permanents.get(id).expect("stays").status().tapped;
        assert_eq!(is_tapped, tapped || why.is_none(), "{name}");
        assert!(!state.play.reversed && kinds(state).is_empty(), "{name}");
    }
}

// REQ-API-002, REQ-CAST-001. CR 601.2, 734.1. The costs of an offered activation can still exclude each
// other while they are paid: here a replacement exiles the source of one cost, which the other needs.
// Nothing changes and it is no fault. The activation is accepted and reversed. A mana ability asked
// nothing until then, so it is refused.
#[test]
fn req_cast_001_costs_that_exclude_each_other_change_nothing() {
    for mana in [false, true] {
        let effect = if mana {
            json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}])
        } else {
            json!([gain(&lit(1))])
        };
        let a = json!({"kind":"ACTIVATED","abilityId":"both","isManaAbility":mana,"cost":[
            {"cost":"TAP_SOURCE"},{"cost":"SACRIFICE","selector":itself(),"count":lit(1)}],
            "effect":effect});
        for exclusive in [true, false] {
            let (mut w, _) = world(1, 0);
            let source = place(
                &mut w,
                &thing("test.a", json!([a])),
                P1,
                ZoneKind::Battlefield,
            );
            main_phase(&mut w);
            if exclusive {
                let mut matcher = EventMatcher::new(BusEventKind::Tap);
                matcher.affected_object = Some(source);
                let exile = GameEvent::ZoneChange {
                    object: source,
                    request: MoveRequest::new(ZoneKind::Exile),
                    cause: ZoneChangeCause::Other,
                };
                let instead = Action::Instead(vec![exile]);
                let effect = ReplacementEffect::new(EffectId::new(900), matcher, instead);
                w.replacements.add(effect).expect("replacement");
            }
            let action = R::Activate {
                object: source,
                ability_id: "both".into(),
            };
            let before = w.state_hash();
            let offered = crate::actions::priority_actions(&w, P1).contains(&action);
            assert!(offered, "{mana} {exclusive}");
            with_choices(w, move |w, c| {
                let result = w.perform(P1, &action, c);
                match (&result, exclusive, mana) {
                    (Err(Interrupt::Error(ChoiceError::Invalid { .. })), true, true) => {}
                    (Ok(()), true, false) => assert!(w.play.reversed),
                    (Ok(()), false, _) => assert!(!w.play.reversed),
                    _ => panic!("{mana} {exclusive}: {result:?}"),
                }
                assert_eq!(w.state_hash() == before, exclusive, "{mana}");
                assert_eq!(kinds(w), Vec::<String>::new());
            });
        }
    }
}

// REQ-API-002, REQ-NET-004. CR 611.2b. An effect ends when the condition of its duration can't be
// evaluated any more. The trusted host learns which effect it was; what follows goes on.
#[test]
fn req_api_002_effect_whose_duration_becomes_unreadable_ends() {
    // The condition reads a word that only the front face has.
    let mut d = creature("test.a", json!([]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    d.faces[0].text = serde_json::from_value(json!([
        {"id":"t","kind":"WORD","category":"COLOR_WORD","value":"red"}]))
    .expect("text");
    let (mut w, _) = world(0, 0);
    let d = d.seal().expect("seals");
    let id = place(&mut w, &d, P1, ZoneKind::Battlefield);
    let mut larger = lasting("7c", &json!({"op":"MODIFY_PT","power":3,"toughness":3}));
    larger["duration"] = json!({"kind":"FOR_AS_LONG_AS",
        "predicate":{"pred":"TEXT_TOKEN_MATCH","textToken":"t","value":"red"}});
    with_choices(w, |w, c| {
        let power = |w: &World| {
            let o = w.combat_object(id).expect("creature");
            json!(o.characteristics.power)
        };
        assert_eq!(power(w), lit(2));
        run(w, c, id, &larger);
        run(w, c, id, &gain(&lit(1)));
        assert_eq!((power(w), life(w, P1)), (lit(5), 21));
        assert_eq!(kinds(w), Vec::<String>::new());
        let effect = w.game.effects().iter().next().expect("one effect").0;
        run(w, c, id, &json!({"op":"TRANSFORM","objects":itself()}));
        assert!(w.permanents.get(id).expect("stays").transformed);
        run(w, c, id, &gain(&lit(1)));
        assert_eq!((power(w), life(w, P1)), (lit(2), 22));
        assert!(w.game.effects().get(effect).is_none());
        let [(kind, details)] = &faults(w)[..] else {
            panic!("{:?}", faults(w))
        };
        assert_eq!(kind, BROKEN);
        let named = format!(" effect={}", effect.get());
        assert!(details.ends_with(&named), "{details}");
    });
}

// REQ-API-002. Where nobody can be asked, a typed error passes unchanged and a question is a broken
// invariant.
#[test]
fn req_api_002_typed_errors_pass_where_nobody_is_asked() {
    for e in [odd(), above()] {
        assert_eq!(flow::unasked(e.clone().into()), e);
    }
    let mut c = ChoiceContext::interactive();
    let question = priority(&c, R::PassPriority);
    let asked = c.ask(question).expect_err("nobody answers");
    assert!(matches!(asked, Interrupt::Pending(_)));
    let ChoiceError::Procedure(text) = flow::unasked(asked) else {
        panic!("no procedure error")
    };
    assert!(text.contains("nobody can be asked"), "{text}");
}

// REQ-API-002. The operations of the host that can't ask anyone pass a typed error on, so its kind is
// known where the instruction is left out.
#[test]
fn req_api_002_host_operations_keep_the_type_of_an_error() {
    use crate::effects::StateHost;
    type Operation = fn(&mut World, ObjectId, ObjectId) -> Result<(), ChoiceError>;
    let operations: [(&str, Operation); 4] = [
        ("flip_face", |w, id, _| w.flip_face(id, false)),
        ("phase_out", |w, id, _| w.phase_out(id, false)),
        ("merge", |w, id, card| w.merge(card, id, true).map(drop)),
        ("change_control", |w, id, _| {
            w.play.hooks.current = Some(environment::context(P1, id));
            let forever = serde_json::from_value(json!({"kind":"PERMANENT"})).expect("duration");
            w.change_control(&[(id, P2)], &forever, None)
        }),
    ];
    let mut changed = vec![];
    for (name, operation) in operations {
        for e in [Some(odd()), Some(above()), None] {
            let (mut w, _) = world(1, 0);
            let plain = creature("test.plain", json!([]));
            let id = place(&mut w, &plain, P1, ZoneKind::Battlefield);
            let card = place(&mut w, &plain, P1, ZoneKind::Exile);
            w.fail_refresh(P1, e.clone());
            if operation(&mut w, id, card).err() != e {
                changed.push(name);
            }
        }
    }
    // The first card of a pair to be melded enters before the pair is looked at.
    for e in [odd(), above()] {
        let (mut w, _) = world(1, 0);
        let plain = creature("test.plain", json!([]));
        let pair = [(); 2].map(|()| place(&mut w, &plain, P1, ZoneKind::Exile));
        w.fail_refresh(P1, Some(e.clone()));
        if w.meld(pair[0], pair[1]) != Err(e) {
            changed.push("meld");
        }
    }
    assert!(changed.is_empty(), "another result: {changed:?}");
}

// REQ-CORE-004, REQ-API-003. What a sandbox command gets back names nothing of a definition.
#[test]
fn req_core_004_failed_sandbox_edit_names_no_definition() {
    use crate::sandbox::{SandboxCommand, SandboxHost};
    let plain = creature("test.plain", json!([]));
    let ready = || {
        let (mut w, _) = world(1, 0);
        let id = place(&mut w, &plain, P1, ZoneKind::Battlefield);
        w.fail_refresh(P1, Some(odd()));
        (w, id)
    };
    let (mut settled, _) = ready();
    let (mut moved, object) = ready();
    let command = SandboxCommand::MoveObject {
        object,
        to: ZoneId::Graveyard(P1),
        position: crate::zones::Position::Top,
        bypass_replacements: false,
        bypass_triggers: false,
    };
    for result in [
        settled.run_sba_and_triggers().err(),
        moved.apply(&command).err(),
    ] {
        let text = result.expect("the edit fails").to_string();
        assert!(text.contains("definition"), "{text}");
        assert!(!text.contains("secret") && !text.contains("odd"), "{text}");
    }
}

// REQ-CORE-004, REQ-API-002. CR 508.1f. A tapping that fails during the declaration of attackers becomes a
// text that a player can get, so it names nothing of a definition.
#[test]
fn req_core_004_failed_tapping_of_an_attacker_names_no_definition() {
    use crate::casting::PayError;
    use crate::combat::AttackState;
    let (mut w, _) = world(1, 0);
    let plain = creature("test.plain", json!([]));
    let id = place(&mut w, &plain, P1, ZoneKind::Battlefield);
    w.fail_refresh(P1, Some(odd()));
    let Err(PayError::Illegal(text)) = w.tap_creature(id) else {
        panic!("the tapping fails")
    };
    assert!(text.starts_with("tap: "), "{text}");
    assert!(!text.contains("secret") && !text.contains("odd"), "{text}");
}

// REQ-CAST-001, REQ-NET-004. CR 601.2h, 734.1. If a cost can't be paid for a definition error, the
// activation is reversed whole: nothing is tapped or used, and one fault without details is public.
#[test]
fn req_cast_001_definition_error_of_a_payment_reverses_the_activation() {
    let (mut w, _) = world(1, 0);
    let id = place(
        &mut w,
        &thing("test.a", json!([taps(json!([gain(&lit(1))]))])),
        P1,
        ZoneKind::Battlefield,
    );
    main_phase(&mut w);
    let request = CastRequest {
        caster: P1,
        object: id,
        kind: CastKind::Ability {
            ability_id: "taps".into(),
        },
    };
    for (e, reversed) in [(Some(odd()), true), (None, false)] {
        let mut w = w.clone();
        w.fail_refresh(P1, e);
        let before = w.state_hash();
        let request = request.clone();
        // Below `perform`, which would find the error of the test once more in the restored world.
        with_choices(w, move |w, c| {
            let outcome = casting::activate(w, c, &request).expect("no refusal");
            if reversed {
                let ActivateOutcome::RolledBack(r) = outcome else {
                    panic!("{outcome:?}")
                };
                assert_eq!(r.reason, casting::ActivateStopReason::DefinitionError);
            } else {
                assert!(matches!(outcome, ActivateOutcome::Activated { .. }));
            }
            assert_eq!(w.state_hash() == before, reversed);
            assert_eq!(w.play.stack.len(), usize::from(!reversed));
            let tapped = w.permanents.get(id).expect("stays").status().tapped;
            assert_eq!(tapped, !reversed);
            let used = w.activation_facts(&request).uses_this_turn;
            assert_eq!(used, u32::from(!reversed));
            let public = work_limits::tests::redacted_faults(w);
            assert_eq!(public.len(), usize::from(reversed));
            if reversed {
                assert_eq!(public[0]["kind"], BROKEN);
                assert_eq!(public[0]["details"], Value::Null);
                assert!(faults(w)[0].1.contains("secret reason"));
            }
        });
    }
}

// REQ-DSL-010, REQ-TURN-003. CR 500.7. A turn planned by a unit that is left out is not taken, and a
// fault reported in that unit stays reported.
#[test]
fn req_dsl_010_left_out_unit_takes_back_its_plan_but_not_its_faults() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        c.plan = Some(TurnScheduler::new(P1));
        let extra = json!({"op":"NATIVE_EFFECT","id":"native.turn.extra_turn","version":1,
            "params":{}});
        let planned = c.plan.clone();
        let hash = w.state_hash();
        w.leaving_out(c, None, Some(id), |w, c| {
            run(w, c, id, &extra);
            assert_ne!(c.plan, planned);
            run(w, c, id, &gain(&max()));
            assert_eq!(life(w, P1), i64::MAX);
            Err(odd().into())
        })
        .expect("goes on");
        assert_eq!(c.plan, planned);
        assert_eq!((w.state_hash(), life(w, P1)), (hash, 20));
        assert_eq!(kinds(w), [LIMIT, BROKEN]);
        run(w, c, id, &extra);
        assert_ne!(c.plan, planned);
    });
}

fn bad(id: &str, name: &str, params: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":id,"keyword":name,"params":params})
}

fn paid(keywords: &[&str]) -> SpellHistory {
    let mut h = SpellHistory::default();
    for k in keywords {
        h.additional_costs.insert((*k).into(), true);
    }
    h
}

// REQ-API-002, REQ-DSL-014. CR 702.138c. Of the keywords that let a permanent enter with counters,
// only the one that can't be read is left out.
#[test]
fn req_dsl_014_bad_entry_counters_of_a_keyword_are_left_out_alone() {
    let cost = json!([{"cost":"PAY_MANA","mana":"{1}"}]);
    let with = |counters: Value| json!({"cost":cost,"counters":counters});
    let d = creature(
        "test.a",
        json!([
            bad("odd", "ESCAPE", with(json!({"kind":"charge","count":"x"}))),
            bad("good", "ESCAPE", with(json!({"kind":"charge","count":2}))),
        ]),
    );
    let (mut w, _) = world(0, 0);
    let id = place(&mut w, &d, P1, ZoneKind::Battlefield);
    let counters = w
        .cost_entry_counters(id, P1, &paid(&["escape"]))
        .expect("goes on");
    assert_eq!(counters, BTreeMap::from([("charge".to_owned(), 2)]));
    assert_eq!(kinds(&w), [BROKEN]);
    let details = &faults(&w)[0].1;
    assert!(details.contains("keyword ESCAPE: ") && details.contains("ability=odd"));
}

// REQ-API-002, REQ-DSL-014. CR 608.3g. Of the keywords with a delayed ability, only the one that can't
// be expanded is left out.
#[test]
fn req_dsl_014_bad_delayed_ability_of_a_keyword_is_left_out_alone() {
    let cost = json!({"cost":[{"cost":"PAY_MANA","mana":"{1}"}]});
    let d = creature(
        "test.a",
        json!([
            bad("odd", "BLITZ", json!({"cost":7})),
            bad("good", "DASH", cost),
        ]),
    );
    let (mut w, _) = world(0, 0);
    let id = place(&mut w, &d, P1, ZoneKind::Battlefield);
    with_choices(w, |w, c| {
        w.cost_entry(c, id, P1, &paid(&["blitz", "dash"]), BTreeMap::new())
            .expect("goes on");
        let made = &w.play.delayed_costs;
        assert_eq!(made.keys().collect::<Vec<_>>(), [&id]);
        assert!(made[&id].1.base.ability_id.starts_with("good"));
        assert_eq!(kinds(w), [BROKEN]);
        let details = &faults(w)[0].1;
        assert!(details.contains("keyword BLITZ: ") && details.contains("ability=odd"));
    });
}

// REQ-API-002, REQ-DSL-014. CR 702.35a. A discard replacement whose keyword can't be expanded makes no
// trigger.
#[test]
fn req_dsl_014_bad_madness_makes_no_trigger() {
    for (cost, fine) in [
        (json!([{"cost":"PAY_MANA","mana":"{1}"}]), true),
        (json!(7), false),
    ] {
        let d = creature("test.a", json!([bad("m", "MADNESS", json!({"cost":cost}))]));
        let (mut w, _) = world(0, 0);
        let id = place(&mut w, &d, P1, ZoneKind::Exile);
        w.madness_trigger(id, P1).expect("goes on");
        assert_eq!(!w.play.waiting.is_empty(), fine);
        assert_eq!(kinds(&w), if fine { vec![] } else { vec![BROKEN] });
    }
}

// REQ-CORE-001, REQ-CORE-006, REQ-NET-004. CR 120.4c, 702.15b. A sum of the results of damage stays at the
// end of its range and is reported once.
#[test]
fn req_core_001_sums_of_damage_results_stay_in_range() {
    let toxic = json!({"kind":"KEYWORD","abilityId":"t","keyword":"TOXIC","params":{"n":1}});
    let poisons = creature("test.a", json!([keyword("i", "INFECT"), toxic]));
    let links = creature("test.a", json!([keyword("l", "LIFELINK")]));
    for (amount, reported) in [(i64::MAX, 1), (i64::MAX / 2, 0)] {
        for (d, poison) in [(&poisons, true), (&links, false)] {
            let (mut w, one) = world(0, 0);
            let plain = creature("test.plain", json!([]));
            let two = place(&mut w, &plain, P1, ZoneKind::Battlefield);
            let source = place(&mut w, d, P1, ZoneKind::Battlefield);
            w.game.player_mut(P1).expect("player").set_life(0);
            let targets = if poison {
                vec![DamageTarget::Player(P2)]
            } else {
                vec![DamageTarget::Object(one), DamageTarget::Object(two)]
            };
            let events: Vec<_> = targets
                .into_iter()
                .map(|target| GameEvent::Damage {
                    source: Some(source),
                    source_controller: Some(P1),
                    target,
                    amount,
                    combat: true,
                })
                .collect();
            with_choices(w, |w, c| {
                w.emit(c, EventBatch::from_events(events.clone()))
                    .expect("goes on");
                let result = if poison {
                    w.game.player(P2).expect("player").counter("poison")
                } else {
                    life(w, P1)
                };
                let exact = if poison {
                    amount.checked_add(1)
                } else {
                    amount.checked_mul(2)
                };
                assert_eq!(result, exact.unwrap_or(i64::MAX), "{poison}");
                assert_eq!(kinds(w), vec![LIMIT; reported], "{poison}");
            });
        }
    }
}

// REQ-API-002. CR 103.6a. A card chosen twice before the game was put onto the battlefield by its first
// mention. If a question was answered since, the second mention alone is skipped.
#[test]
fn req_api_002_pregame_card_that_became_ineligible_is_skipped() {
    let entry = json!({"kind":"REPLACEMENT","abilityId":"as","functionsIn":["BATTLEFIELD"],
        "match":{"event":"ENTERS","affected":itself()},
        "replaceWith":[{"op":"CHOOSE","store":"chosenType",
            "choice":{"chooser":me(),"kind":"CREATURE_TYPE"}}]});
    let begins = keyword("b", "BEGIN_ON_BATTLEFIELD");
    let (mut w, _) = world(1, 0);
    let asks = creature("test.asks", json!([begins, entry]));
    let one = place(&mut w, &asks, P1, ZoneKind::Hand);
    let two = place(
        &mut w,
        &creature("test.b", json!([begins])),
        P1,
        ZoneKind::Hand,
    );
    let mut s = ChoiceSession::start(w, move |w, c| w.pregame_action(P1, &[one, one, two], c))
        .expect("asks");
    let q = s.pending().expect("the entry question").clone();
    s.submit(q.request_id, q.default_on_timeout.clone())
        .expect("goes on");
    let Status::Done { state, .. } = s.status() else {
        panic!("one question")
    };
    assert_eq!(state.permanents.ids().len(), 3);
    assert!(state.zones.contents(ZoneId::Hand(P1)).is_empty());
    assert_eq!(kinds(state), Vec::<String>::new());
}

// REQ-CAST-001. CR 601.2b, 734.1. A gift is announced, but its caster has no opponent any more: the
// casting is reversed without a fault, and nothing is paid.
#[test]
fn req_cast_001_gift_without_an_opponent_reverses_the_casting() {
    let gift = json!({"kind":"KEYWORD","abilityId":"g","keyword":"GIFT","params":{"kind":"CARD"}});
    let run = json!({"kind":"SPELL","abilityId":"run","effect":[gain(&lit(1))]});
    for alone in [true, false] {
        let (mut w, _) = world(2, 0);
        let mut d = card("test.gift", "Instant", "{1}", json!([gift, run]));
        d.faces[0].name = "test.gift".into();
        let id = place(&mut w, &d.seal().expect("seals"), P1, ZoneKind::Hand);
        main_phase(&mut w);
        let unit = crate::mana::ManaUnit::new(crate::mana::ManaType::Colorless, id);
        w.play.pools.entry(P1).or_default().add(unit);
        if alone {
            let mut p = w.game.player_mut(P2).expect("player");
            p.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
        let before = w.state_hash();
        let cast = R::InitiateCast {
            object: id,
            face_index: 0,
            cast_mode: "NORMAL".into(),
        };
        let mut s = ChoiceSession::start(w, move |w, c| w.perform(P1, &cast, c)).expect("asks");
        let mut asked = vec![];
        while let Some(q) = s.pending().cloned() {
            assert!(asked.len() < 10, "{asked:?}");
            asked.push(q.choice_type);
            let a = super::everything(&q).unwrap_or(q.default_on_timeout.clone());
            s.submit(q.request_id, a).expect("legal");
        }
        assert!(asked.contains(&ChoiceType::ChooseCostsAndX), "{asked:?}");
        assert_eq!(asked.contains(&ChoiceType::ChoosePlayer), !alone);
        let Status::Done { state, .. } = s.status() else {
            panic!("no other question")
        };
        assert_eq!(state.play.reversed, alone);
        assert_eq!(state.state_hash() == before, alone);
        assert_eq!(
            state.zones.contents(ZoneId::Hand(P1)).len(),
            usize::from(alone)
        );
        assert_eq!(state.play.stack.len(), usize::from(!alone));
        let left = state.play.pools.get(&P1).map_or(0, |p| p.len());
        assert_eq!(left, usize::from(alone));
        assert_eq!(kinds(state), Vec::<String>::new());
    }
}

// REQ-API-002. CR 601.2, 734.1. A search window takes 255 castings. The next one is refused, not
// failed, so that passing stays possible and nothing that was cast is lost.
#[test]
fn req_api_002_last_decision_of_a_search_window_is_refused() {
    let found = json!({"kind":"STATIC","abilityId":"found","functionsIn":["LIBRARY"],"effects":[
        {"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","objects":itself(),
            "duringSearch":true,"from":["LIBRARY"]}]});
    let d = creature("test.found", json!([found]));
    let (mut w, source) = world(0, 0);
    let ids: Vec<_> = (0..257)
        .map(|_| place(&mut w, &d, P1, ZoneKind::Library))
        .collect();
    main_phase(&mut w);
    let search = json!({"op":"SEARCH_LIBRARY","player":me(),"count":lit(1),
        "selector":{"zones":["LIBRARY"]},"toZone":"HAND"});
    let casts = |n: usize| {
        let cast = |&object: &ObjectId| R::InitiateCast {
            object,
            face_index: 0,
            cast_mode: "SEARCH".into(),
        };
        ids.iter().take(n).map(cast).collect::<Vec<_>>()
    };
    let hash = w.state_hash();
    // One run with every answer prepared, as a session would replay them.
    for (casts, passes) in [(casts(255), true), (casts(256), false)] {
        let mut w = w.clone();
        let mut c = ChoiceContext::interactive();
        let mut answers = casts;
        if passes {
            answers.push(R::PassPriority);
            answers.push(R::SubmitObjectSelection {
                objects: vec![ids[256]],
            });
        }
        c.resume_interrupted(answers, &[]);
        let result = w.instruction(&mut c, &environment::context(P1, source), &read(&search));
        assert_eq!(kinds(&w), Vec::<String>::new());
        if passes {
            assert_eq!(result, Ok(()));
            assert_eq!(w.play.stack.len(), 255);
            assert_eq!(w.library(P1).len(), 1);
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
            assert_ne!(w.state_hash(), hash);
        } else {
            let Err(Interrupt::Error(ChoiceError::Invalid {
                request_id,
                explanation,
            })) = result
            else {
                panic!("{result:?}")
            };
            assert_eq!(explanation, "search decision limit reached");
            assert_eq!(request_id, c.last_request_id());
        }
    }
}

/// REQ-DSL-010, REQ-TURN-003. CR 500.7, 608.2b, 614.10.
/// The current slot, not the controller, receives both the extra turn
/// and the skip. An invalidated slot produces no new scheduling.
#[test]
fn req_turn_003_resolved_recipients_schedule_turns_and_steps() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        c.plan = Some(TurnScheduler::new(P1));
        let mut ctx = environment::context(P1, id);
        ctx.targets = vec![Some(crate::interp::Referent::Player(P2))];
        let who = json!({"ref":"TARGET","slot":0});
        let extra:Instruction=serde_json::from_value(json!({"op":"NATIVE_EFFECT","id":"native.turn.extra_turn","version":1,"params":{"player":who}})).unwrap();
        let skip:Instruction=serde_json::from_value(json!({"op":"NATIVE_EFFECT","id":"native.turn.skip","version":1,"params":{"player":who,"step":"Draw"}})).unwrap();
        for action in [&extra, &skip] {
            w.instruction(c, &ctx, action).unwrap();
        }
        let before = c.plan.clone();
        let schedule = before.as_ref().unwrap();
        assert_eq!(schedule.pending_extra_turns(), [P2]);
        assert_eq!(
            schedule.pending_step_skips(P2, crate::events::Step::Draw),
            1
        );
        assert_eq!(
            schedule.pending_step_skips(P1, crate::events::Step::Draw),
            0
        );
        ctx.targets[0] = None;
        for action in [&extra, &skip] {
            w.instruction(c, &ctx, action).unwrap();
        }
        assert_eq!(c.plan, before);
    });
}

/// REQ-TURN-003, CR 500.8, 500.10a, 505.1a. The second main phase
/// is inserted first. It must occur between the additional combat and
/// the originally scheduled combat. An opponent can create a phase.
#[test]
fn req_turn_003_relative_phase_order_and_scope() {
    use crate::turn::PlanItem;
    let (w, id) = world(2, 0);
    with_choices(w, |w, c| {
        let mut turn = TurnScheduler::new(P1);
        turn.next_turn(&[P1, P2], &|_| true, false).unwrap();
        while turn.next_item().unwrap() != PlanItem::BeginPhase(Phase::PrecombatMain) {}
        c.plan = Some(turn);
        let ctx = environment::context(P2, id);
        let step = |after: &str, phase: &str| {
            serde_json::from_value(
                json!({"op":"NATIVE_EFFECT","id":"native.turn.extra_phase","version":1,
            "params":{"phase":phase,"after":after}}),
            )
            .unwrap()
        };
        let before = c.plan.clone();
        w.instruction(c, &ctx, &step("THIS_COMBAT", "Combat"))
            .unwrap();
        assert_eq!(before, c.plan);
        for next in ["PostcombatMain", "Combat"] {
            w.instruction(c, &ctx, &step("THIS_MAIN", next)).unwrap();
        }
        let mut seen = vec![];
        let plan = c.plan.as_mut().unwrap();
        while let Some(item) = plan.next_item() {
            if let PlanItem::BeginPhase(phase) = item {
                seen.push(phase);
            }
        }
        assert_eq!(
            seen,
            [
                Phase::Combat,
                Phase::PostcombatMain,
                Phase::Combat,
                Phase::PostcombatMain,
                Phase::Ending
            ]
        );
    });
}
