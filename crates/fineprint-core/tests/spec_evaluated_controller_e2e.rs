// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-003, REQ-LAYER-001. Departures under a layer-two control effect.
#[path = "spec_sba_support.rs"]
mod support;
#[path = "spec_triggers_support.rs"]
mod trig;
use fineprint_core::{
    choice::{ChoiceSession, Status},
    events::{GameEvent, ZoneChangeCause},
    layers::LayeredProvider,
    sba::{SbaRegistry, perform_all},
    triggers::{detect, events_from_batch_with_lki},
    zones::{MoveRequest, ZoneId, ZoneKind},
};
use fineprint_dsl::ability::EventKind;
use support::{P1, P2, Sim};

#[test]
fn req_core_003_req_layer_001_final_chapter_sacrifice() {
    let mut s = Sim::new();
    let saga = s.saga(P1, P1, Some(3), 3);
    s.gain_control(1, saga, P2);
    let session = ChoiceSession::start(s, |s, ch| {
        let mut inputs = s.clone();
        let mut ctx = s.ctx();
        let provider = LayeredProvider::new(&inputs.effects, &inputs.layer);
        ctx.provider = &provider;
        Ok(perform_all(
            &SbaRegistry::standard(),
            &mut ctx,
            &mut inputs.replacements,
            &inputs.effects,
            &inputs.layer,
            &mut inputs.env,
            ch,
        )
        .unwrap())
    })
    .unwrap();
    let Status::Done { state, output } = session.status() else {
        panic!("unexpected decision")
    };
    let occurrences = events_from_batch_with_lki(&output.executed[0], &state.lki);
    let e = occurrences
        .iter()
        .find(|e| e.kinds.contains(&EventKind::Sacrificed))
        .unwrap();
    assert_eq!(e.subject_player, Some(P2));
    assert_eq!(e.subject_pre, Some(saga));
    assert_eq!(
        state.zones.object(e.subject_post.unwrap()).unwrap().zone,
        ZoneId::Graveyard(P1)
    );
}

#[test]
fn req_core_003_req_layer_001_leaves_trigger() {
    let mut s = Sim::new();
    let id = s.creature(P1, "test.body", 2, 2);
    s.gain_control(1, id, P2);
    let snapshot = s.clone();
    let mut ctx = s.ctx();
    let provider = LayeredProvider::new(&snapshot.effects, &snapshot.layer);
    ctx.provider = &provider;
    ctx.execute(GameEvent::ZoneChange {
        object: id,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Other,
    })
    .unwrap()
    .unwrap();
    let controller = s.lki.get(id).unwrap().controller().unwrap();
    let mut env = trig::FakeEnv::new();
    env.pre.push(trig::reg(
        id.get(),
        controller,
        trig::ability("test.depart", trig::m(EventKind::LeavesBattlefield)),
    ));
    let events = events_from_batch_with_lki(s.events.log().batches().last().unwrap(), &s.lki);
    let triggers = detect(&env, &mut s.memories, 1, &events);
    assert_eq!(triggers.len(), 1);
    assert_eq!(triggers[0].controller, P2);
}
