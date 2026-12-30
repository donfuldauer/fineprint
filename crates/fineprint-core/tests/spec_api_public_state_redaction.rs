// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-004, REQ-NET-004, issue #511: who is told what an event says about an announcement,
//! and its wire form. Synthetic cards only.

#[path = "spec_view_events_support.rs"]
mod events_support;

use events_support::*;
use fineprint_core::choice::ChoiceTarget;
use fineprint_core::view::{
    Announcement, EngineDomainEvent, OmniscientEvent, Viewer, events_from_json,
    events_from_msgpack, events_to_json, events_to_msgpack, redact_events,
};
use serde_json::{Value, json};

const ABILITY: &str = "test.secret_ability";
const MODE: &str = "test.secret_mode";

/// An announcement that aims at player 2, a permanent and a card in player 1's hand.
fn announced(
    fx: &Fixture,
    public: bool,
    known_to: &[fineprint_base::ids::PlayerId],
) -> Announcement {
    Announcement {
        ability_id: Some(ABILITY.into()),
        modes: vec![MODE.into()],
        targets: vec![
            (0, ChoiceTarget::Player(P2)),
            (1, ChoiceTarget::Object(fx.bf1_up)),
            (2, ChoiceTarget::Object(fx.h1)),
        ],
        public,
        known_to: known_to.iter().copied().collect(),
    }
}
/// The three events that can have an announcement.
fn batch(fx: &Fixture, a: &Announcement) -> Vec<OmniscientEvent> {
    let announcement = Some(a.clone());
    vec![
        OmniscientEvent::SpellCast {
            player: P1,
            object: fx.st,
            announcement: announcement.clone(),
        },
        OmniscientEvent::AbilityActivated {
            player: P1,
            source: fx.bf1_up,
            stack_object: Some(fx.st),
            announcement: announcement.clone(),
        },
        OmniscientEvent::TriggerPutOnStack {
            controller: P1,
            source: fx.bf1_up,
            stack_object: fx.st,
            ability_id: "test.open_ability".into(),
            announcement,
        },
    ]
}
fn told(fx: &Fixture, a: &Announcement, viewer: Viewer) -> Vec<EngineDomainEvent> {
    redact_events(&fx.w.source(), &batch(fx, a), viewer).unwrap()
}

/// REQ-CORE-004, REQ-NET-004: a public announcement is told to all, another one only to the
/// players who may know it. An object that the viewer can't see has no id.
#[test]
fn req_net_004_only_who_may_know_is_told_an_announcement() {
    let fx = Fixture::new();
    for (public, known_to, viewer, knows) in [
        (true, &[][..], Viewer::Player(P1), true),
        (true, &[], Viewer::Player(P2), true),
        (true, &[], Viewer::Spectator, true),
        (false, &[P1], Viewer::Player(P1), true),
        (false, &[P1], Viewer::Player(P2), false),
        (false, &[P1, P2], Viewer::Player(P2), true),
        (false, &[P1, P2], Viewer::Spectator, false),
        (false, &[], Viewer::Player(P1), false),
    ] {
        let a = announced(&fx, public, known_to);
        for event in told(&fx, &a, viewer) {
            let e = json!(event);
            let at = format!("{public} {known_to:?} {viewer:?}: {e}");
            if !knows {
                assert_eq!(e["announcement"], Value::Null, "{at}");
                let text = e.to_string();
                assert!(!text.contains(ABILITY) && !text.contains(MODE), "{at}");
                continue;
            }
            let id = |o: fineprint_base::ids::ObjectId| json!(format!("OBJ_{}", o.get()));
            let own = viewer == Viewer::Player(P1);
            let hand = if own { id(fx.h1) } else { Value::Null };
            let expected = json!({"abilityId": ABILITY, "modes": [MODE], "targets": [
                {"slot": 0, "target": {"kind": "PLAYER", "id": "PLAYER_2"}},
                {"slot": 1, "target": {"kind": "OBJECT", "id": id(fx.bf1_up)}},
                {"slot": 2, "target": {"kind": "OBJECT", "id": hand}}]});
            assert_eq!(e["announcement"], expected, "{at}");
        }
    }
}

/// REQ-NET-004: the codecs carry the new members, and data without them still decodes.
#[test]
fn req_net_004_announcements_round_trip_and_are_optional() {
    let fx = Fixture::new();
    let a = announced(&fx, true, &[]);
    let events = told(&fx, &a, Viewer::Player(P2));
    let text = events_to_json(&events).unwrap();
    assert_eq!(events_from_json(&text).unwrap(), events);
    let packed = events_to_msgpack(&events).unwrap();
    assert_eq!(events_from_msgpack(&packed).unwrap(), events);

    let mut old: Value = serde_json::from_str(&text).unwrap();
    for e in old.as_array_mut().unwrap() {
        let members = e.as_object_mut().unwrap();
        members.remove("announcement").unwrap();
        if members["type"] == "AbilityActivatedEvent" {
            members.remove("stackObjectId").unwrap();
        }
    }
    let decoded = json!(events_from_json(&old.to_string()).unwrap());
    for e in decoded.as_array().unwrap() {
        assert_eq!(e["announcement"], Value::Null);
    }
    // Decoding stays strict inside the new member.
    let odd = text.replacen("\"modes\":", "\"extra\":1,\"modes\":", 1);
    assert!(events_from_json(&odd).is_err());
}
