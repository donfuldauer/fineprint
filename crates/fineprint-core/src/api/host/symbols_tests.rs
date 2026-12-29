// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Synthetic payment and announcement regressions (REQ-CAST-001, REQ-API-002).
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, PayState};
use crate::mana::ManaType;
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;

const P: PlayerId = PlayerId::new(1);

fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut std::sync::Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .unwrap()
        .faces[0]
}

fn spell(w: &mut World, cost: &str) -> CastRequest {
    let object = w.zones.contents(ZoneId::Hand(P))[0];
    face(w, object).mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    CastRequest {
        caster: P,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    }
}

#[test]
fn req_api_002_colors_share_one_mana_source() {
    for tap in [false, true] {
        let (mut w, id) = world(1, 1);
        let mut costs = vec![];
        if tap {
            costs.push(json!({"cost":"TAP_SOURCE"}));
        }
        costs.push(json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}));
        let f = face(&mut w, id);
        f.card_types = vec!["Artifact".into()];
        f.abilities = [("first","{W}"),("second","{U}")].map(|(name,output)|serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":name,"isManaAbility":true,"cost":costs,
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":output}}]
        })).expect("valid mana ability")).into();
        assert_eq!(w.mana_abilities(P).is_empty(), tap);
        if tap {
            w.permanents.set_tapped(id, false).unwrap();
        }
        assert_eq!(
            w.mana_abilities(P),
            vec![(id, "first".into()), (id, "second".into())]
        );
        for (cost, ok) in [
            ("{W}", true),
            ("{U}", true),
            ("{W}{U}", false),
            ("{2}", false),
        ] {
            let req = spell(&mut w, cost);
            assert_eq!(w.affordable(&req), ok);
        }
        assert!(
            w.activate_mana_ability(PlayerId::new(2), id, "second")
                .is_err()
        );
        assert!(w.mana_pool(P).is_empty());
        w.activate_mana_ability(P, id, "second")
            .expect("pay sacrifice once");
        assert_eq!(
            w.mana_pool(P).units(),
            &[crate::mana::ManaUnit::new(ManaType::Blue, id)]
        );
        assert!(w.permanents.get(id).is_none());
        assert!(w.activate_mana_ability(P, id, "first").is_err());
    }
}

#[test]
fn req_cast_001_select_symbols_and_mode_costs() {
    use crate::casting::{CastState, ManaPart, Proposal};
    let (mut w, id) = world(1, 1);
    let req = spell(&mut w, "{W/U}{2/B}{C/R}{B/P}{G/U/P}");
    let f = face(&mut w, req.object);
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"modes","effect":[],
            "modes":{"min":1,"max":1,"modes":[
                {"id":"none","effect":[]},
                {"id":"more","effect":[],"cost":[{"cost":"PAY_MANA","mana":"{W/P}{X}"}]}
            ]}
        }))
        .unwrap(),
    ];
    let spec = w.mode_spec(&req).unwrap();
    assert_eq!(spec.mode_costs, ["", "{W/P}{X}"]);
    let cost = w.cost_spec(&req, &[1]);
    assert_eq!(cost.symbol_slots.len(), 6);
    assert_eq!(cost.symbol_slots[4], ["{G}", "{U}", "Pay 2 life"]);
    assert_eq!(cost.x_range, Some((0, 0)));
    let mut prop = Proposal {
        modes: vec![1],
        ..Default::default()
    };
    prop.costs.x = Some(3);
    for (indices, expect, life) in [
        (vec![0, 0, 0, 0, 0, 0], "{2}{W}{B}{G}{C}", 0),
        (vec![1, 1, 1, 1, 1, 1], "{U}{U}{B}{R}", 2),
        (vec![1, 1, 1, 1, 2, 1], "{U}{B}{R}", 4),
    ] {
        prop.costs.symbol_options = indices;
        let (base, extra) = w.announced_bases(&req, &prop);
        let ManaPart::Payable(mana) = base.mana else {
            panic!("resolved symbols")
        };
        assert_eq!(mana.to_mana_cost().unwrap().to_string(), expect);
        assert_eq!(base.life_payment, life);
        assert_eq!(extra[0].life_payment, if life == 0 { 0 } else { 2 });
        assert!(matches!(extra[0].mana,ManaPart::Payable(m) if m.generic==3));
    }
    prop.costs.symbol_options[0] = 3;
    assert_eq!(w.announced_bases(&req, &prop).0.mana, ManaPart::Unpayable);
    w.play.nested_cost = Some((req.object, vec![]));
    face(&mut w, req.object).mana_cost = Some(ManaCostDSL::parse("{X}").unwrap());
    w.mana_pool_mut(P)
        .add(crate::mana::ManaUnit::new(ManaType::Green, id));
    assert_eq!(w.cost_spec(&req, &[0]).x_range, Some((0, 0)));
}

#[test]
fn req_api_002_life_payment_limit() {
    let (mut w, _) = world(1, 1);
    let req = spell(&mut w, "{W/P}{W/U/P}");
    for life in [1, 2, 3, 4, 5] {
        w.game.player_mut(P).unwrap().set_life(life);
        assert_eq!(w.affordable(&req), life >= 4);
        assert_eq!(w.game.player(P).unwrap().life(), life);
    }
}

#[test]
fn req_api_001_life_paid_payment_replay() {
    use crate::api::{
        IRulesEngine, PlayerAction, RulesEngine,
        test_support::{config, defs, scripted},
    };
    use crate::choice::ChoicePayload;
    use crate::format::TimeoutPolicy;
    let mut engine = RulesEngine::new();
    let mut cards = defs();
    cards[0].faces[0].mana_cost = Some(ManaCostDSL::parse("{W/P}{U/B/P}").unwrap());
    cards[0] = cards[0].clone().seal().unwrap();
    let registered = engine.register_card_definitions(cards);
    assert!(registered.rejected.is_empty(), "{registered:?}");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.starting_player = Some(P);
    let mut session = engine.create_match(cfg, 37).unwrap();
    for _ in 0..80 {
        let req = engine.get_pending_choice(session).unwrap().unwrap();
        let mut action = scripted(&engine, session).unwrap().1;
        let mut paid = false;
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P => {
                if let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                {
                    action = PlayerAction::Respond {
                        request_id: req.request_id,
                        response: a.clone(),
                    };
                }
            }
            ChoicePayload::ChooseCostsAndX { symbol_slots, .. } => {
                assert_eq!(req.chooser, P);
                assert_eq!(symbol_slots.len(), 2);
                let saved = engine.serialize_state(session).unwrap();
                session = engine.deserialize_state(&saved).unwrap();
                assert_eq!(engine.get_pending_choice(session).unwrap().unwrap(), req);
                let submit = |indices| PlayerAction::Respond {
                    request_id: req.request_id,
                    response: ChoiceResponse::ConfigureCosts {
                        alternative: None,
                        additional: vec![],
                        x: None,
                        symbol_options: indices,
                        harmonize: None,
                    },
                };
                assert!(
                    engine
                        .submit_action(session, P, submit(vec![2, 1]))
                        .is_err()
                );
                assert_eq!(engine.serialize_state(session).unwrap(), saved);
                action = submit(vec![1, 2]);
                paid = true;
            }
            _ => (),
        }
        let result = engine.submit_action(session, req.chooser, action).unwrap();
        if paid {
            assert!(result.events.iter().any(|e|matches!(e.instance.event(), GameEvent::LifeChange{player,delta:-4} if *player==P)));
            return;
        }
    }
    panic!("no LifePaid payment offered");
}

fn main_phase(w: &mut World) {
    w.game.set_active_player(Some(P)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
}

/// REQ-OBJ-003, REQ-CAST-001. A face-down cast stays hidden on the stack
/// and battlefield. Only paying the megamorph cost adds the counter.
#[test]
fn req_cast_001_face_down_then_special_action() {
    use crate::choice::{ChoiceSession, Status};
    use crate::interp::InterpEnv;
    for (kind, mega) in [("MORPH", false), ("MORPH", true), ("DISGUISE", false)] {
        let (mut w, source) = world(1, 1);
        main_phase(&mut w);
        let object = spell(&mut w, "{9}").object;
        let card = w.zones.object(object).unwrap().card;
        let mut params = json!({"cost":{"cost":"PAY_MANA","mana":"{W/P}"}});
        if mega {
            params["megamorph"] = json!(true);
        }
        face(&mut w, object).abilities = vec![
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"turn","keyword":kind,"params":params
            }))
            .unwrap(),
        ];
        for _ in 0..3 {
            w.mana_pool_mut(P)
                .add(crate::mana::ManaUnit::new(ManaType::Green, source));
        }
        let cast = ChoiceResponse::InitiateCast {
            object,
            face_index: 0,
            cast_mode: kind.into(),
        };
        assert!(
            w.priority_actions(P).contains(&cast),
            "{kind}: {:?}",
            w.priority_actions(P)
        );
        let mut session = ChoiceSession::start(w, move |w, ctx| {
            w.take_action(P, &cast, ctx)?;
            let other = PlayerId::new(2);
            let stack = w.zones.object_of_card(card).unwrap();
            assert!(w.zones.object(stack).unwrap().face_down);
            assert!(
                w.play.knowledge.project(&w.zones, other).unwrap().stack[0]
                    .card
                    .is_none()
            );
            assert!(w.mana_pool(P).is_empty());
            w.resolve_top(ctx)?;
            let new = w.zones.object_of_card(card).unwrap();
            let field = w
                .play
                .knowledge
                .project(&w.zones, other)
                .unwrap()
                .battlefield;
            assert!(field.iter().any(|v| v.id == new && v.card.is_none()));
            let creature = w.object(new).unwrap();
            assert!(creature.face_down);
            assert!(creature.characteristics.names.is_empty());
            assert_eq!(
                creature.characteristics.abilities.len(),
                usize::from(kind == "DISGUISE")
            );
            let up = ChoiceResponse::SpecialAction {
                object: new,
                kind: "TURN_FACE_UP".into(),
            };
            assert!(!w.priority_actions(other).contains(&up));
            assert!(w.priority_actions(P).contains(&up));
            w.take_action(P, &up, ctx)?;
            assert_eq!(w.zones.object_of_card(card), Some(new));
            assert!(!w.object(new).unwrap().face_down);
            assert_eq!(w.events.markers().counter(new, "+1/+1"), i64::from(mega));
            assert_eq!(w.game.player(P).unwrap().life(), 18);
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        let id = session.pending().unwrap().request_id;
        session.submit_default(id).unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::ConfigureCosts {
                    alternative: None,
                    additional: vec![],
                    x: None,
                    symbol_options: vec![1],
                    harmonize: None,
                },
            )
            .unwrap();
        assert!(matches!(session.status(), Status::Done { .. }));
    }
}

/// REQ-API-002. One mana source can be used during a special action
/// without pre-floating. Cancellation reverses ordinary mana activations.
#[test]
fn req_api_002_suspend_priority_payment() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(1, 1);
    main_phase(&mut w);
    let object = spell(&mut w, "{8}").object;
    face(&mut w, object).abilities = vec![
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"delay","keyword":"SUSPEND",
            "params":{"n":2,"cost":{"cost":"PAY_MANA","mana":"{G}"}}
        }))
        .unwrap(),
    ];
    let f = face(&mut w, source);
    f.card_types = vec!["Land".into()];
    f.subtypes = vec!["Forest".into()];
    w.permanents.set_tapped(source, false).unwrap();
    let action = ChoiceResponse::SpecialAction {
        object,
        kind: "SUSPEND".into(),
    };
    assert!(w.priority_actions(P).contains(&action));
    for cancel in [true, false] {
        let mut session =
            ChoiceSession::start(w.clone(), |w, c| w.take_action(P, &action, c)).unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::PayCosts {
                    auto_pay: false,
                    methods: vec![],
                    mana_abilities: vec![(source, "intrinsic:Forest".into())],
                },
            )
            .unwrap();
        let id = session.pending().unwrap().request_id;
        if cancel {
            session
                .submit(id, ChoiceResponse::CancelAndRollback)
                .unwrap();
        } else {
            session.submit_default(id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert_eq!(
            state.permanents.get(source).unwrap().status().tapped,
            !cancel
        );
        assert_eq!(state.zones.object(object).is_some(), cancel);
        if !cancel {
            let exiled = state.zones.contents(ZoneId::Exile)[0];
            assert_eq!(state.events.markers().counter(exiled, "time"), 2);
            assert!(state.stack_is_empty());
        }
    }
}

/// REQ-CORE-005, REQ-EVENT-001. A sacrifice replacement chosen during
/// the mana window is asked once and replayed identically on commit.
#[test]
fn req_cast_001_interactive_mana_replacement() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, id) = world(1, 1);
    main_phase(&mut w);
    let req = spell(&mut w, "{U}");
    let card = w.zones.object(id).unwrap().card;
    let f = face(&mut w, id);
    f.card_types = vec!["Artifact".into()];
    f.abilities=vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"one","isManaAbility":true,
            "cost":[{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]
        })).unwrap(),
        serde_json::from_value(json!({
            "kind":"REPLACEMENT","abilityId":"redirect","optional":true,
            "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
        })).unwrap(),
    ];
    let run = |w: &mut World, ctx: &mut ChoiceContext<'_>| w.cast(&req, ctx);
    for (answer, zone, cancel) in [
        (ChoiceResponse::Yes, ZoneId::Exile, false),
        (ChoiceResponse::No, ZoneId::Graveyard(P), false),
        (ChoiceResponse::Yes, ZoneId::Battlefield, true),
    ] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().request_id;
        session
            .submit(
                request,
                ChoiceResponse::PayCosts {
                    auto_pay: false,
                    methods: vec![],
                    mana_abilities: vec![(id, "one".into())],
                },
            )
            .unwrap();
        let replacement = session.pending().unwrap();
        assert_eq!(replacement.chooser, P);
        session.submit(replacement.request_id, answer).unwrap();
        let payment = session.pending().unwrap();
        let last = if cancel {
            ChoiceResponse::CancelAndRollback
        } else {
            payment.default_on_timeout.clone()
        };
        session.submit(payment.request_id, last).unwrap();
        assert_eq!(session.answers().len(), 3);
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let Status::Done { state, .. } = session.status() else {
            panic!("replacement asked twice")
        };
        let new = state.zones.object_of_card(card).unwrap();
        assert_eq!(state.zones.object(new).unwrap().zone, zone);
        assert_eq!(state.stack_is_empty(), cancel);
    }
}

/// REQ-CAST-001. A restriction on the source survives both preview and
/// payment. A prohibited activation cannot appear inside the mana window.
#[test]
fn req_cast_001_spend_restrictions_and_prohibitions() {
    use crate::casting::CastState;
    use crate::mana::{ManaRestriction, ManaUnit};
    let (mut w, id) = world(1, 1);
    let req = spell(&mut w, "{G}");
    let f = face(&mut w, id);
    f.card_types = vec!["Land".into()];
    f.subtypes = vec!["Forest".into()];
    f.abilities=vec![serde_json::from_value(json!({
        "kind":"STATIC","abilityId":"stop","effects":[
            {"type":"RULE","kind":"PROHIBITION","players":{"ref":"CONTROLLER"},"action":"ACTIVATE","zone":"BATTLEFIELD"}
        ]
    })).unwrap()];
    w.permanents.set_tapped(id, false).unwrap();
    assert!(w.affordable(&req));
    w.play.rules = w.live_rules().unwrap();
    assert!(w.available_mana_abilities(P).is_empty());
    assert!(!w.affordable(&req));
    assert!(w.activate_mana_ability(P, id, "intrinsic:Forest").is_err());
    let unit = ManaUnit::new(ManaType::Green, id)
        .restricted(ManaRestriction::only_for(["spell:artifact"]));
    w.mana_pool_mut(P).add(unit.clone());
    assert!(!w.affordable(&req));
    face(&mut w, req.object).card_types.push("Artifact".into());
    assert!(w.affordable(&req));
    let stack = w.put_on_stack(&req);
    assert!(unit.allowed_for(&w.purpose(P, stack)));
}

/// REQ-DSL-014. The selected modes determine their mandatory costs while
/// an independent kicker keeps the first optional payment slot.
#[test]
fn req_cast_001_automatic_mode_payments() {
    use crate::casting::{CastState, ManaPart, Proposal};
    use fineprint_dsl::ability::{AbilityAST, AbilityBase, KeywordInstanceAST};
    for (keyword_id, printed_max, max, modes, times) in [
        ("ENTWINE", 1, 1, 3, 1),
        ("ESCALATE", 3, 3, 3, 2),
        ("SPREE", 3, 3, 2, 2),
        ("TIERED", 3, 1, 1, 1),
    ] {
        let (mut w, _) = world(1, 1);
        let req = spell(&mut w, "{0}");
        let cost = json!([{"cost":"PAY_MANA","mana":"{1}"}]);
        let per_mode = matches!(keyword_id, "SPREE" | "TIERED");
        let mut mode = KeywordInstanceAST::new(AbilityBase::new("modal"), keyword_id);
        if !per_mode {
            mode.params = Some(BTreeMap::from([("cost".into(), cost.clone())]));
        }
        let mut kicker = KeywordInstanceAST::new(AbilityBase::new("extra"), "KICKER");
        kicker.params = Some(BTreeMap::from([("cost".into(), cost.clone())]));
        let entries: Vec<_> = (0..3)
            .map(|i| {
                let mut m = json!({"id":format!("mode{i}"),"effect":[]});
                if per_mode {
                    m["cost"] = cost.clone();
                }
                m
            })
            .collect();
        face(&mut w, req.object).abilities = vec![
            AbilityAST::Keyword(mode),
            AbilityAST::Keyword(kicker),
            serde_json::from_value(json!({"kind":"SPELL","abilityId":"m","effect":[],
            "modes":{"min":1,"max":printed_max,"modes":entries}}))
            .unwrap(),
        ];
        assert_eq!(w.mode_spec(&req).unwrap().max, max);
        let mut p = Proposal {
            modes: (0..modes).collect(),
            ..Default::default()
        };
        assert_eq!(w.cost_spec(&req, &p.modes).additional_costs, ["KICKER"]);
        assert_eq!(w.announced_bases(&req, &p).1.len(), times);
        p.costs.additional.push(0);
        assert_eq!(w.announced_bases(&req, &p).1.len(), times + 1);
        let (_, additional) = w.chosen_costs(&req, &p);
        assert_eq!(additional[0].keyword, "KICKER");
        assert_eq!(additional[1].keyword, keyword_id);
        assert_eq!(additional[1].times, times as u64);
        if keyword_id == "ENTWINE" {
            use crate::choice::{ChoicePayload, ChoiceSession};
            main_phase(&mut w);
            let run = |w: &mut World, ctx: &mut ChoiceContext<'_>| w.cast(&req, ctx);
            for all in [false, true] {
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let first = session.pending().unwrap();
                let ChoicePayload::ChooseCostsAndX {
                    additional_costs, ..
                } = &first.payload
                else {
                    panic!("entwine decision")
                };
                assert_eq!(additional_costs, &["Entwine (all modes) {1}"]);
                let mut answer = first.default_on_timeout.clone();
                if all && let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                    additional.push(0);
                }
                session.submit(first.request_id, answer).unwrap();
                let next = session.pending().unwrap();
                if all {
                    assert!(
                        matches!(&next.payload,ChoicePayload::ChooseCostsAndX { additional_costs,.. } if additional_costs == &["KICKER"])
                    );
                } else {
                    assert!(matches!(&next.payload, ChoicePayload::ChooseModes { .. }));
                    assert_eq!((next.min, next.max), (1, 1));
                }
            }
            p.modes.pop();
            assert_eq!(w.announced_bases(&req, &p).0.mana, ManaPart::Unpayable);
        }
    }
}

/// REQ-API-002. Preview spends the same tap only once. Sacrificing
/// the already tapped mana source afterwards is still legal.
#[test]
fn req_cast_001_preview_shared_nonmana_resources() {
    let (mut w, id) = world(1, 1);
    let req = spell(&mut w, "{G}");
    let land = face(&mut w, id);
    land.card_types = vec!["Land".into()];
    land.subtypes = vec!["Forest".into()];
    w.permanents.set_tapped(id, false).unwrap();
    for (kind, expected) in [("TAP_OBJECTS", false), ("SACRIFICE", true)] {
        face(&mut w,req.object).abilities=vec![serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"m","effect":[],
            "modes":{"min":1,"max":1,"modes":[{"id":"a","effect":[],"cost":[
                {"cost":kind,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},"count":{"LITERAL":1}}
            ]}]}
        })).unwrap()];
        assert_eq!(w.affordable(&req), expected);
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        w.mana_pool_mut(P)
            .add(crate::mana::ManaUnit::new(ManaType::Green, id));
        assert!(w.affordable(&req));
        w.mana_pool_mut(P).empty();
    }
}
/// REQ-CAST-001, REQ-CORE-005. An optional LifePaid payment charges
/// its chooser atomically and can be declined by either seat.
#[test]
fn req_cast_001_optional_life_both_seats() {
    use crate::casting::{CostBasis, determine_total_cost, optional_payment};
    use crate::choice::{ChoiceSession, Status};
    let (w, id) = world(1, 0);
    let mut basis = CostBasis::free(vec![]);
    basis.life_payment = 2;
    let cost =
        determine_total_cost(&basis, &[], &crate::layers::CostStages::default(), &[]).unwrap();
    for player in [P, PlayerId::new(2)] {
        for decline in [false, true] {
            let run = |world: &mut World, ctx: &mut ChoiceContext<'_>| {
                optional_payment(world, ctx, player, id, &cost).map(|_| ())
            };
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let request = session.pending().unwrap();
            assert_eq!(request.chooser, player);
            let response = if decline {
                ChoiceResponse::DeclineOptionalPayment
            } else {
                ChoiceResponse::PayCosts {
                    auto_pay: true,
                    methods: vec![],
                    mana_abilities: vec![],
                }
            };
            session.submit(request.request_id, response).unwrap();
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
            let Status::Done { state, .. } = session.status() else {
                panic!("payment not completed")
            };
            assert_eq!(
                state.game.player(player).unwrap().life(),
                if decline { 20 } else { 18 }
            );
        }
    }
}

/// REQ-API-002, REQ-CAST-001. CR 702.51a. Both the menu and actual
/// payment must permit the only valid assignment in either object order.
#[test]
fn req_cast_001_convoke_reassigns_dual_color() {
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::card::ColorBitmask;
    for reverse in [false, true] {
        let (mut w, a) = world(1, 1);
        main_phase(&mut w);
        let req = spell(&mut w, "{W}{U}");
        face(&mut w, req.object).abilities = vec![
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"assist","keyword":"CONVOKE"
            }))
            .unwrap(),
            serde_json::from_value(json!({
                "kind":"REPLACEMENT","abilityId":"entryCounter",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge",
                    "counterCount":3,"counterMultiplier":"CREATURES_CONVOKED"}}]
            }))
            .unwrap(),
        ];
        face(&mut w, req.object).card_types = vec!["Artifact".into()];
        let cast_card = w.zones.object(req.object).unwrap().card;
        let lib = w.zones.contents(ZoneId::Library(P))[0];
        let card = w.zones.object(lib).unwrap().card;
        w.execute_one(GameEvent::ZoneChange {
            object: lib,
            request: MoveRequest::new(ZoneKind::Battlefield),
            cause: ZoneChangeCause::Other,
        })
        .unwrap();
        let b = w.zones.object_of_card(card).unwrap();
        for id in [a, b] {
            let f = face(&mut w, id);
            f.card_types = vec!["Creature".into()];
            f.abilities.clear();
            f.color_indicator = Some(ColorBitmask::WHITE);
            f.mana_cost = None;
            w.permanents.set_tapped(id, false).unwrap();
        }
        assert!(!w.affordable(&req));
        face(&mut w, if reverse { b } else { a }).color_indicator = ColorBitmask::new(3);
        assert!(w.affordable(&req));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        // A single creature cannot pay for both symbols. The failed
        // attempt neither taps that creature nor registers a convoker.
        let mut underpaid = ChoiceSession::start(w.clone(), run).unwrap();
        underpaid
            .submit(
                underpaid.pending().unwrap().request_id,
                ChoiceResponse::PayCosts {
                    auto_pay: false,
                    methods: vec![(0, vec![a])],
                    mana_abilities: vec![],
                },
            )
            .unwrap();
        let Status::Done {
            state: cancelled, ..
        } = underpaid.status()
        else {
            panic!("stuck")
        };
        assert!(cancelled.stack_is_empty());
        assert!(!cancelled.permanents.get(a).unwrap().status().tapped);
        assert_eq!(cancelled.convoker_count(req.object), 0);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::PayCosts {
                    auto_pay: false,
                    methods: vec![(0, if reverse { vec![b, a] } else { vec![a, b] })],
                    mana_abilities: vec![],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unpaid")
        };
        assert!(!state.stack_is_empty());
        let stack = state.zones.object_of_card(cast_card).unwrap();
        assert_eq!(state.convoker_count(stack), 2);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let mut resolved = state.clone();
        resolved
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        let entered = resolved.zones.object_of_card(cast_card).unwrap();
        let view = crate::interp::InterpEnv::object(&resolved, entered).unwrap();
        assert_eq!(view.counters.get("charge"), Some(&6));
        assert!(
            [a, b]
                .iter()
                .all(|&o| state.permanents.get(o).unwrap().status().tapped)
        );
    }
}

/// REQ-CAST-001, REQ-EVENT-001. CR 118.3, 118.11, 701.21a. A legal
/// replaced sacrifice counts. An opponent cannot use the same source.
#[test]
fn req_cast_001_skipped_sacrifice_still_pays() {
    let (mut w, id) = world(1, 1);
    main_phase(&mut w);
    let f = face(&mut w, id);
    f.card_types = vec!["Artifact".into()];
    f.abilities = vec![serde_json::from_value(json!({
        "kind":"ACTIVATED","abilityId":"one","isManaAbility":true,
        "cost":[{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]
    })).unwrap()];
    let fineprint_dsl::ability::AbilityAST::Replacement(skip) = serde_json::from_value(json!({
        "kind":"REPLACEMENT","abilityId":"skip",
        "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
        "replaceWith":[{"op":"SKIP"}]
    }))
    .unwrap() else {
        unreachable!()
    };
    w.play.injected_replacements.push((id, P, skip));
    let opponent = PlayerId::new(2);
    assert!(w.activate_mana_ability(opponent, id, "one").is_err());
    assert!(w.mana_pool(opponent).is_empty());
    assert!(w.mana_pool(P).is_empty());
    w.activate_mana_ability(P, id, "one").unwrap();
    assert_eq!(
        w.mana_pool(P).units(),
        &[crate::mana::ManaUnit::new(ManaType::Blue, id)]
    );
    assert!(w.permanents.get(id).is_some());
}

/// REQ-CAST-001, REQ-DSL-014. CR 601.2b. Repeated identical choices
/// are interchangeable in both normal announcement and suspend preview.
#[test]
fn req_cast_001_fourteen_hybrids_with_one_white() {
    use crate::mana::ManaUnit;
    let (mut w, source) = world(1, 1);
    main_phase(&mut w);
    let hybrid = "{W/U}".repeat(14);
    let req = spell(&mut w, &hybrid);
    face(&mut w, req.object).abilities = vec![
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"delay","keyword":"SUSPEND",
            "params":{"n":2,"cost":{"cost":"PAY_MANA","mana":hybrid}}
        }))
        .unwrap(),
    ];
    for _ in 0..13 {
        w.mana_pool_mut(P)
            .add(ManaUnit::new(ManaType::Blue, source));
    }
    assert!(!w.affordable(&req));
    assert!(w.payable_routes(P, req.object, "SUSPEND").is_empty());
    w.mana_pool_mut(P)
        .add(ManaUnit::new(ManaType::White, source));
    assert!(w.affordable(&req));
    assert_eq!(w.payable_routes(P, req.object, "SUSPEND").len(), 1);
}

/// REQ-API-002, REQ-CAST-001. CR 107.3, 116.2f, 702.62a.
/// The minimum affects availability. The announced amount controls
/// both payment and the time counters placed on the new identity.
#[test]
fn req_api_002_variable_suspend_payment() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(1, 1);
    main_phase(&mut w);
    let object = spell(&mut w, "{7}").object;
    face(&mut w, object).abilities = serde_json::from_value(json!([{
        "kind":"KEYWORD","abilityId":"delay","keyword":"SUSPEND",
        "params":{"n":1,"counterCountFromX":true,"cost":{"cost":"PAY_MANA","mana":"{X}{G}"}}
    }]))
    .unwrap();
    let action = ChoiceResponse::SpecialAction {
        object,
        kind: "SUSPEND".into(),
    };
    let unit = crate::mana::ManaUnit::new(ManaType::Green, source);
    w.mana_pool_mut(P).add(unit.clone());
    assert!(!w.priority_actions(P).contains(&action));
    w.mana_pool_mut(P).add(unit.clone());
    w.mana_pool_mut(P).add(unit);
    assert!(w.priority_actions(P).contains(&action));
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.take_action(P, &action, c);
    for value in [1, 2] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let prompt = session.pending().unwrap();
        let mut answer = prompt.default_on_timeout.clone();
        let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
            panic!("expected X")
        };
        assert_eq!(*x, Some(1));
        *x = Some(0);
        assert!(prompt.validate(&answer).is_err());
        let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
            unreachable!()
        };
        *x = Some(value);
        session.submit(prompt.request_id, answer).unwrap();
        for _ in 0..6 {
            let Some(next) = session.pending() else { break };
            session.submit_default(next.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert!(state.zones.object(object).is_none());
        let exile = state.zones.contents(ZoneId::Exile)[0];
        assert_eq!(state.events.markers().counter(exile, "time"), value as i64);
        assert_eq!(state.mana_pool(P).len(), 2 - value as usize);
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-CAST-001. CR 106.6, 116.2b, 702.37. An explicit
/// special action price restriction applies to both preview and payment.
#[test]
fn req_cast_001_temporary_prices_special_use_only() {
    use crate::interp::InterpEnv;
    use crate::mana::{ManaRestriction, ManaUnit};
    let (mut w, source) = world(1, 1);
    main_phase(&mut w);
    let object = spell(&mut w, "{9}").object;
    let card = w.zones.object(object).unwrap().card;
    face(&mut w,object).abilities=serde_json::from_value(json!([{
        "kind":"KEYWORD","keyword":"MORPH","abilityId":"turn","params":{"cost":{"cost":"PAY_MANA","mana":"{G}"}}
    }])).unwrap();
    for _ in 0..3 {
        w.mana_pool_mut(P).add(ManaUnit::new(ManaType::Red, source));
    }
    let mut ctx = ChoiceContext::auto_default();
    w.take_action(
        P,
        &ChoiceResponse::InitiateCast {
            object,
            face_index: 0,
            cast_mode: "MORPH".into(),
        },
        &mut ctx,
    )
    .unwrap();
    w.resolve_top(&mut ctx).unwrap();
    let id = w.zones.object_of_card(card).unwrap();
    assert!(w.object(id).unwrap().face_down);
    let flip = ChoiceResponse::SpecialAction {
        object: id,
        kind: "TURN_FACE_UP".into(),
    };
    for tag in [
        "ability",
        "spell:face-down",
        "special:face-up",
        "special:creature-up",
    ] {
        let mut branch = w.clone();
        branch.mana_pool_mut(P).add(
            ManaUnit::new(ManaType::Green, source).restricted(ManaRestriction::only_for([tag])),
        );
        let allowed = tag.starts_with("special:");
        assert_eq!(branch.priority_actions(P).contains(&flip), allowed, "{tag}");
        if allowed {
            branch
                .take_action(P, &flip, &mut ChoiceContext::auto_default())
                .unwrap();
            assert!(!branch.object(id).unwrap().face_down);
            assert!(branch.mana_pool(P).is_empty());
        }
    }
}

/// REQ-CAST-002. CR 702.194. The additional payment is selected together
/// with the modes, announced once, and reversed if power is insufficient.
#[test]
fn req_cast_002_teamwork_both_modes() {
    use crate::casting::{CastState, Proposal};
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    use fineprint_dsl::expr::ValueExpressionAST;

    let (mut w, id) = world(1, 1);
    let helper = face(&mut w, id);
    helper.card_types = vec!["Creature".into()];
    helper.power = Some(ValueExpressionAST::Literal(2));
    helper.toughness = Some(ValueExpressionAST::Literal(2));
    w.permanents.set_tapped(id, false).unwrap();
    let req = spell(&mut w, "{0}");
    let card = face(&mut w, req.object);
    card.card_types = vec!["Instant".into()];
    card.subtypes.clear();
    card.abilities = serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"cost","keyword":"TEAMWORK","params":{"n":2}},
        {"kind":"SPELL","abilityId":"spell","effect":[],"modes":{
            "min":1,"max":1,"conditional":{"min":2,"max":2,
                "when":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.teamwork"},"rhs":{"LITERAL":1}}},
            "modes":[{"id":"a","effect":[]},{"id":"b","effect":[]}]} }
    ])).unwrap();
    main_phase(&mut w);
    assert_eq!(w.mode_spec(&req).unwrap().max, 1);
    assert!(w.cost_spec(&req, &[0]).additional_costs.is_empty());
    for (both, available) in [(false, true), (true, true), (true, false)] {
        let p = Proposal {
            modes: if both { vec![0, 1] } else { vec![0] },
            ..Default::default()
        };
        let (_, extras) = w.chosen_costs(&req, &p);
        assert_eq!(extras.len(), usize::from(both));
        if both {
            assert_eq!(extras[0].keyword, "TEAMWORK");
            assert_eq!(extras[0].times, 1);
        }
        let mut initial = w.clone();
        initial.permanents.set_tapped(id, !available).unwrap();
        let run = |state: &mut World, ctx: &mut ChoiceContext<'_>| state.cast(&req, ctx);
        let mut session = ChoiceSession::start(initial.clone(), run).unwrap();
        let first = session.pending().unwrap();
        assert!(
            matches!(&first.payload, ChoicePayload::ChooseCostsAndX { additional_costs, .. }
            if additional_costs.len() == 1 && additional_costs[0].starts_with("Teamwork"))
        );
        let mut answer = first.default_on_timeout.clone();
        if both && let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
            additional.push(0);
        }
        session.submit(first.request_id, answer).unwrap();
        for _ in 0..8 {
            let Some(next) = session.pending() else { break };
            session.submit_default(next.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("incomplete cast")
        };
        assert_eq!(state.play.stack.is_empty(), both && !available);
        assert_eq!(state.permanents.get(id).unwrap().status().tapped, both);
        let replay = ChoiceSession::replay(initial, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}
