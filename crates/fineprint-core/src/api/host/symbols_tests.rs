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
        assert_eq!(base.phyrexian_life, life);
        assert_eq!(extra[0].phyrexian_life, if life == 0 { 0 } else { 2 });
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
fn req_api_002_phyrexian_life_limit() {
    let (mut w, _) = world(1, 1);
    let req = spell(&mut w, "{W/P}{W/U/P}");
    for life in [1, 2, 3, 4, 5] {
        w.game.player_mut(P).unwrap().set_life(life);
        assert_eq!(w.affordable(&req), life >= 4);
        assert_eq!(w.game.player(P).unwrap().life(), life);
    }
}

#[test]
fn req_api_001_phyrexian_payment_replay() {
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
    panic!("no Phyrexian payment offered");
}
