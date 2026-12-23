// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Face-down components of merged permanents are hidden cards of a determinized fork
//! (REQ-API-004, REQ-CORE-004; CR 708.5, CR 731.2e).
#[path = "spec_fork_support.rs"]
mod support;
use fineprint_base::ids::*;
use fineprint_core::sandbox::*;
use fineprint_core::state::GameState;
use fineprint_core::zones::*;
use std::collections::BTreeMap;
use support::*;

/// A permanent of player 2 whose lower component (card 1, definition `hidden`) is face down
/// and whose top one (card 2) is face up. `keep_lower` picks the object the merge keeps.
fn parent(hidden: usize, keep_lower: bool) -> ForkComponents {
    let mut c = SandboxComponents::new(GameState::new(7, 2, 20).unwrap());
    let mut put = |card: u64, face_down: bool| {
        let request = MoveRequest {
            face_down,
            ..MoveRequest::new(ZoneKind::Battlefield)
        };
        let id = c
            .zones
            .create_object(&mut c.ids, CardId::new(card), P2, request)
            .unwrap();
        c.permanents.enter(id, P2, 1).unwrap();
        c.permanents.set_face_down(id, face_down).unwrap();
        id
    };
    let below = put(1, true);
    let top = put(2, false);
    let (object, onto) = if keep_lower {
        (top, below)
    } else {
        (below, top)
    };
    let mut host = StateSandboxHost::new(c);
    host.apply(&SandboxCommand::MutatePermanent {
        object,
        mutations: vec![PermanentMutation::Merge {
            onto,
            under: !keep_lower,
        }],
    })
    .unwrap();
    let c = host.components().clone();
    assert_eq!(c.zones.contents(ZoneId::Battlefield), vec![onto]);
    assert!(!c.permanents.get(onto).unwrap().status().face_down);
    ForkComponents {
        game: c.game,
        zones: c.zones,
        ids: c.ids,
        permanents: c.permanents,
        memories: c.memories,
        lki: c.lki,
        events: c.events,
        knowledge: c.knowledge,
        defs: BTreeMap::from([(CardId::new(1), synth(hidden)), (CardId::new(2), synth(3))]),
    }
}

fn context() -> ForkContext {
    ForkContext {
        deck_lists_open: true,
        catalog: catalog_map(),
        deck_lists: BTreeMap::from([(P2, list(&[(1, 1), (2, 1), (3, 1)]))]),
        ..Default::default()
    }
}

/// Two parents differing only in an identity player 1 cannot know fork alike.
#[test]
fn req_api_004_face_down_component_is_resampled() {
    for keep_lower in [false, true] {
        let mut names = std::collections::BTreeSet::new();
        for salt in 0..12 {
            let a = fork(&parent(1, keep_lower), P1, salt, &context());
            let b = fork(&parent(2, keep_lower), P1, salt, &context());
            assert_eq!(a, b);
            assert_eq!(a.defs[&CardId::new(2)], synth(3), "the face-up component");
            names.insert(a.defs[&CardId::new(1)].card_def_id.clone());
        }
        assert_eq!(names, [def_id(1), def_id(2)].into());
    }
}

/// The controller may look at the component, and so may a player it was revealed to.
#[test]
fn req_api_004_known_face_down_component_is_preserved() {
    for hidden in [1, 2] {
        let mut p = parent(hidden, true);
        let card = CardId::new(1);
        for salt in 0..4 {
            assert_eq!(fork(&p, P2, salt, &context()).defs, p.defs);
        }
        let id = p.zones.object_of_card(card).unwrap();
        p.knowledge.add_known(&p.zones, id, P1).unwrap();
        for salt in 0..4 {
            assert_eq!(fork(&p, P1, salt, &context()).defs, p.defs);
        }
    }
}
