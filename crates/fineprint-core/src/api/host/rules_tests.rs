// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-013, REQ-API-002. Exercise the live host, including player scope and expiry.
use super::super::test_support::{P1, P2};
use super::host_tests::{with_choices, world};
use super::*;
use crate::casting::PayState;
use crate::events::{DamageTarget, HistoryQuery, HistoryScope, HistoryStat};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn rules(w: &mut World, id: ObjectId, mut effects: Vec<Value>) {
    let card = w.zones.object(id).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    for e in &mut effects {
        e["type"] = json!("RULE");
        e["players"] = json!({"ref":"CONTROLLER"});
    }
    f.abilities.push(
        serde_json::from_value(json!({"abilityId":"live","kind":"STATIC","effects":effects}))
            .unwrap(),
    );
}

#[test]
fn req_dsl_013_step_mana_and_draw_limits_expire() {
    let (mut w, source) = world(4, 0);
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"SKIP","step":"DRAW"}),
            json!({"kind":"MANA_RULE","action":"KEEP_MANA"}),
            json!({"kind":"DRAW_RULE","maxPerTurn":2}),
            json!({"kind":"DRAW_RULE","maxPerTurn":1}),
        ],
    );
    with_choices(w, move |w, c| {
        assert!(w.skip_draw_step(P1).unwrap());
        assert!(!w.skip_draw_step(P2).unwrap());
        for p in [P1, P2] {
            w.mana_pool_mut(p).add(ManaUnit::new(ManaType::Red, source));
            for _ in 0..2 {
                w.draw_card(p, c).unwrap();
            }
        }
        w.empty_mana_pools().unwrap();
        assert_eq!(w.mana_pool(P1).len(), 1);
        assert_eq!(w.mana_pool(P2).len(), 0);
        assert_eq!(TurnHost::hand(w, P1).len(), 1);
        assert_eq!(TurnHost::hand(w, P2).len(), 2);
        w.game.set_turn_number(2);
        w.draw_card(P1, c).unwrap();
        assert_eq!(TurnHost::hand(w, P1).len(), 2);
        w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        assert!(!w.skip_draw_step(P1).unwrap());
        w.empty_mana_pools().unwrap();
        assert_eq!(w.mana_pool(P1).len(), 0);
        w.draw_card(P1, c).unwrap();
        assert_eq!(TurnHost::hand(w, P1).len(), 3);
    });
}

#[test]
fn req_event_001_damage_occurs_even_when_life_is_locked() {
    let (mut w, source) = world(2, 0);
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"LIFE_RULE","action":"CANT_GAIN_LIFE"}),
            json!({"kind":"LIFE_RULE","action":"CANT_LOSE_LIFE"}),
        ],
    );
    assert!(w.pay_life(P1, 1).is_err());
    w.pay_life(P1, 0).unwrap();
    for p in [P1, P2] {
        w.execute_one(GameEvent::LifeChange {
            player: p,
            delta: 1,
        })
        .unwrap();
        w.execute_one(GameEvent::Damage {
            source: None,
            source_controller: None,
            target: DamageTarget::Player(p),
            amount: 3,
            combat: false,
        })
        .unwrap();
        assert_eq!(
            w.events.history().query(&HistoryQuery {
                stat: HistoryStat::DamageDealtToPlayer,
                scope: HistoryScope::Game,
                player: Some(p)
            }),
            3
        );
    }
    assert_eq!(w.game.player(P1).unwrap().life(), 20);
    assert_eq!(w.game.player(P2).unwrap().life(), 18);
}

#[test]
fn req_dsl_013_loss_immunity_until_source_leaves() {
    let (mut w, source) = world(1, 0);
    rules(
        &mut w,
        source,
        vec![json!({"kind":"WIN_LOSE_RULE","action":"CANT_LOSE"})],
    );
    w.execute_one(GameEvent::LifeChange {
        player: P1,
        delta: -20,
    })
    .unwrap();
    with_choices(w, move |w, c| {
        assert!(w.sba_pass(c).unwrap().lost_players.is_empty());
        assert!(w.game_over.is_none());
        w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        assert_eq!(w.sba_pass(c).unwrap().lost_players, vec![P1]);
        assert!(w.game_over.is_some());
    });
}

#[test]
fn req_dsl_013_graveyard_payment_and_station() {
    let (mut w, source) = world(2, 1);
    let card = w.zones.object(source).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    f.card_types = vec!["Creature".into()];
    f.power = Some(ValueExpressionAST::Literal(2));
    f.toughness = Some(ValueExpressionAST::Literal(5));
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"STATION_SUBSTITUTE","characteristic":"TOUGHNESS"}),
            json!({"kind":"PAYMENT_METHOD","method":"delve"}),
            json!({"kind":"ZONE_RULE","zone":"GRAVEYARD","action":"LOSE_ABILITIES"}),
        ],
    );
    let spell = TurnHost::hand(&w, P1)[0];
    let grave = w
        .move_card(
            w.library(P1)[0],
            ZoneKind::Graveyard,
            None,
            ZoneChangeCause::Other,
        )
        .unwrap();
    rules(
        &mut w,
        grave,
        vec![json!({"kind":"ALT_COST_GRANT","keyword":"FLASHBACK"})],
    );
    assert!(w.cost_rules(grave, 0).is_empty());
    assert_eq!(w.station_count(P1, source).unwrap(), 5);
    assert_eq!(w.station_count(P2, source).unwrap(), 2);
    assert!(w.granted_methods(P2, spell).is_empty());
    assert_eq!(
        w.granted_methods(P1, spell),
        vec![crate::keywords::PaymentMethod::Delve]
    );
    w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert_eq!(w.station_count(P1, source).unwrap(), 2);
    assert!(w.granted_methods(P1, spell).is_empty());
    assert_eq!(w.cost_rules(grave, 0).len(), 1);
}
