// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ZONE-001, REQ-CORE-004, REQ-EVENT-001
#[path = "spec_replacement_support.rs"]
mod support;
use fineprint_base::ids::{CardId, ObjectId};
use fineprint_core::choice::ChoiceResponse;
use fineprint_core::events::{GameEvent, ZoneChangeCause};
use fineprint_core::knowledge::Knowledge;
use fineprint_core::view::{ViewSource, Viewer, project_view};
use fineprint_core::zones::{Position, ZoneId, ZoneKind};
use support::*;
fn cards(world: &World, zone: ZoneId) -> Vec<CardId> {
    world
        .zones
        .contents(zone)
        .into_iter()
        .map(|id| world.zones.object(id).unwrap().card)
        .collect()
}
fn top(ids: Vec<ObjectId>) -> ChoiceResponse {
    ChoiceResponse::SubmitOrdering {
        top: ids,
        bottom: vec![],
        graveyard: vec![],
    }
}
// CR 405.3, 101.4: ask active first but place their objects lowest.
#[test]
fn req_event_001_stack_apnap() {
    let mut world = World::new();
    world.game.set_active_player(Some(P2)).unwrap();
    let [a, b, c, d] = [P1, P1, P2, P2].map(|p| world.create(ZoneKind::Hand, p));
    let run = || {
        drive_with_ordered(
            Bus::new(world.clone(), vec![]),
            Call::batch(
                [a, c, b, d]
                    .map(|o| zone_change(o, ZoneKind::Stack, ZoneChangeCause::Other))
                    .to_vec(),
                false,
            ),
            false,
            |i, r| {
                assert_eq!(r.chooser, [P2, P1][i]);
                assert!(!r.hidden);
                top([vec![c, d], vec![b, a]][i].clone())
            },
        )
    };
    let r = run();
    assert_eq!(r.requests.len(), 2);
    assert_eq!(
        cards(r.world(), ZoneId::Stack),
        [cid(2), cid(1), cid(3), cid(4)]
    );
    assert_eq!(r.hash, run().hash);
}
// CR 401.4: top and bottom are separate, private groups.
#[test]
fn req_zone_001_core_004_library_orders() {
    let mut w = World::new();
    let [a, b, c, d] = [P1; 4].map(|p| w.create(ZoneKind::Hand, p));
    let play = |flip: bool| {
        drive_with_ordered(
            Bus::new(w.clone(), vec![]),
            Call::batch(
                [a, b, c, d]
                    .map(|o| {
                        let mut event = zone_change(o, ZoneKind::Library, ZoneChangeCause::Other);
                        if let GameEvent::ZoneChange { request, .. } = &mut event
                            && [c, d].contains(&o)
                        {
                            request.position = Position::Bottom;
                        }
                        event
                    })
                    .to_vec(),
                false,
            ),
            false,
            |i, r| {
                assert!(r.hidden && r.reveal_to.is_empty());
                assert_eq!(r.chooser, P1);
                if !flip {
                    r.default_on_timeout.clone()
                } else if i == 0 {
                    top(vec![a, b])
                } else {
                    ChoiceResponse::SubmitOrdering {
                        top: vec![],
                        bottom: vec![d, c],
                        graveyard: vec![],
                    }
                }
            },
        )
    };
    let first = play(true);
    let second = play(false);
    assert_eq!(first.requests.len(), 2);
    assert_eq!(first.hash, play(true).hash);
    assert_eq!(
        cards(first.world(), ZoneId::Library(P1)),
        [cid(1), cid(2), cid(4), cid(3)]
    );
    assert_eq!(
        cards(second.world(), ZoneId::Library(P1)),
        [cid(2), cid(1), cid(3), cid(4)]
    );
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        let project = |w: &World| {
            project_view(
                &ViewSource::new(
                    &w.game,
                    &w.zones,
                    &w.permanents,
                    &w.memories,
                    &Knowledge::new(),
                    &Default::default(),
                ),
                viewer,
            )
            .unwrap()
            .zones
        };
        assert_eq!(project(first.world()), project(second.world()));
    }
}
// CR 404.3: owner order independent of submission order.
#[test]
fn req_event_001_graveyard_owners() {
    let mut w = World::new();
    let events = [P2, P2, P1, P1].map(|p| {
        zone_change(
            w.create(ZoneKind::Hand, p),
            ZoneKind::Graveyard,
            ZoneChangeCause::Other,
        )
    });
    let r = drive_with_ordered(
        Bus::new(w, vec![]),
        Call::batch(events.to_vec(), false),
        false,
        |_, r| r.default_on_timeout.clone(),
    );
    assert_eq!(
        r.requests.iter().map(|r| r.chooser).collect::<Vec<_>>(),
        [P1, P2]
    );
}
