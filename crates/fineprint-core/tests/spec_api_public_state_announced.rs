// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-004, REQ-NET-004, issue #511: every player sees the ability, the chosen modes and the
//! targets of what was announced on the stack, in the view and in an event (CR 603.3c, 700.2b).
//! Nothing is told of an ability whose source a viewer can't identify, or of what a sandbox
//! command put there. Synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::zones::Position;
use support::*;

const COPIER: &str = "test.copier";
const LENDER: &str = "test.lender";
const WATCHER: &str = "test.watcher";
const BODY: &str = "test.body";
const RITE: &str = "test.rite";

/// `ability` with "choose one: gain 1 life, or gain 5 life" and a target player.
fn modal(mut ability: Value) -> Value {
    ability["effect"] = json!([]);
    ability["targets"] = json!([target(0, json!({"pred": "IS_PLAYER"}))]);
    ability["modes"] = json!({"min": 1, "max": 1, "modes": [
        {"id": "small", "effect": [gain(1)]}, {"id": "large", "effect": [gain(5)]}]});
    ability
}
fn button(id: &str, effect: Value) -> Value {
    activated(id, json!([mana("{0}")]), json!([effect]))
}
/// "Whenever you gain life, ..."
fn on_gain(id: &str) -> Value {
    modal(triggered(
        id,
        json!({"kind": "LIFE_GAINED", "subject": you()}),
        json!([]),
    ))
}
/// Something with a modal activated ability, one with a triggered one, something that copies, one
/// that lends the triggered ability to creatures, and a modal spell.
fn cards() -> Vec<CardDefinitionDSL> {
    let copy = json!({"op": "COPY_SPELL_OR_ABILITY", "objects": {"ref": "TARGET", "slot": 0}});
    let mut copy = button("copy", copy);
    copy["targets"] = json!([target(0, json!({"zones": ["STACK"]}))]);
    let lend = json!({"kind": "STATIC", "abilityId": "lend", "effects": [
        {"type": "CHAR", "layer": "6", "affected": of_type("Creature"),
            "modification": {"op": "ADD_ABILITY", "ability": on_gain("lent")}}]});
    vec![
        thing(json!([modal(button("act", gain(1)))])),
        card(WATCHER, "Artifact", &[], "{0}", json!([on_gain("trig")])),
        card(COPIER, "Artifact", &[], "{0}", json!([copy])),
        card(
            LENDER,
            "Artifact",
            &[],
            "{0}",
            json!([lend, button("life", gain(1))]),
        ),
        bear(BODY, json!([])),
        spell_of(RITE, "Instant", "{0}", modal(json!({}))),
    ]
}

/// Answers questions until a player has priority: mode `mode`, player 2 as the target or, if it
/// isn't legal, `aim`. Gives the events of these calls as each of the viewers was told them.
fn announce(l: &mut Live, first: R, mode: u32, aim: Option<ObjectId>) -> [Vec<Value>; 3] {
    let mut told = [vec![], vec![], vec![]];
    let mut next = Some(first);
    for _ in 0..40 {
        let a = match next.take() {
            Some(a) => a,
            None if has_priority(&l.t) => return told,
            None => {
                let q = l.t.request();
                let modes = R::SelectModes { modes: vec![mode] };
                match &q.payload {
                    _ if q.validate(&modes).is_ok() => modes,
                    ChoicePayload::ChooseTargets { slots, .. } => {
                        let player = ChoiceTarget::Player(P2);
                        let it = if slots[0].legal.contains(&player) {
                            player
                        } else {
                            ChoiceTarget::Object(aim.expect("an object to aim at"))
                        };
                        let targets = vec![vec![it]];
                        R::SelectTargets { targets }
                    }
                    _ => reply(&q, true),
                }
            }
        };
        l.send(a);
        for (seen, viewer) in told.iter_mut().zip(VIEWERS) {
            let events = l.t.engine.get_domain_events(l.t.session, viewer).unwrap();
            seen.extend(events.iter().map(|e| json!(e)));
        }
    }
    panic!("endless questions: {:?}", l.t.request());
}
fn activate_with(l: &mut Live, it: ObjectId, id: &str, mode: u32) -> [Vec<Value>; 3] {
    let ability_id = id.into();
    announce(
        l,
        R::Activate {
            object: it,
            ability_id,
        },
        mode,
        None,
    )
}
/// Player 1's board: `ids`, with these object ids.
fn board<const N: usize>(ids: [&str; N]) -> (Live, [ObjectId; N]) {
    let mut l = open(&cards());
    let at = ids.map(|id| field(&mut l.t, id));
    (l, at)
}
/// The stack as `viewer` sees it, top first.
fn stack_of(l: &Live, viewer: Viewer) -> Vec<Value> {
    let v = seen_by(&l.t, viewer);
    v["zones"]["stack"].as_array().unwrap().clone()
}
fn announcement(ability: Value, mode: &str) -> Value {
    json!({"abilityId": ability, "modes": [mode],
        "targets": [{"slot": 0, "target": {"kind": "PLAYER", "id": "PLAYER_2"}}]})
}
fn events_of(events: &[Value], kind: &str) -> Vec<Value> {
    let of = events.iter().filter(|e| e["type"] == kind);
    of.cloned().collect()
}
const MODES: [(u32, &str); 2] = [(0, "small"), (1, "large")];

/// REQ-CORE-004, REQ-NET-004, CR 700.2b: the ability, mode and target of an activated ability.
#[test]
fn req_net_004_everybody_sees_the_mode_of_an_activated_ability() {
    let mut views = vec![];
    for (mode, name) in MODES {
        let (mut l, [it]) = board([THING]);
        let told = activate_with(&mut l, it, "act", mode);
        let expected = announcement(json!("act"), name);
        for (viewer, told) in VIEWERS.into_iter().zip(&told) {
            let stack = stack_of(&l, viewer);
            assert_eq!(stack.len(), 1);
            assert_eq!(stack[0]["announcement"], expected, "{viewer:?}");
            let events = events_of(told, "AbilityActivatedEvent");
            assert_eq!(events.len(), 1, "{viewer:?}: {told:?}");
            assert_eq!(events[0]["announcement"], expected, "{viewer:?}");
            assert_eq!(events[0]["stackObjectId"], stack[0]["objectId"]);
        }
        let all = l.t.view()["zones"]["stack"][0]["announcement"].clone();
        assert_eq!(all, expected, "omniscient");
        // A match restored from its save shows the same, and what has resolved shows nothing.
        let mut again = l.restored();
        assert_eq!(stack_of(&again, VIEWERS[1]), stack_of(&l, VIEWERS[1]));
        views.push(seen_by(&l.t, VIEWERS[1])["zones"]["stack"].clone());
        l.resolve();
        again.resolve();
        assert_eq!(l.life(), again.life());
        assert!(
            !seen_by(&l.t, VIEWERS[1])
                .to_string()
                .contains("announcement")
        );
    }
    assert_ne!(views[0], views[1], "matches that differ only in the mode");
}

/// REQ-CORE-004, REQ-NET-004, CR 603.3c: the same for a triggered ability.
#[test]
fn req_net_004_everybody_sees_the_mode_of_a_triggered_ability() {
    let mut views = vec![];
    for (mode, name) in MODES {
        let (mut l, [_, lender]) = board([WATCHER, LENDER]);
        activate_with(&mut l, lender, "life", 0);
        // Both players pass: "life" resolves and "trig" triggers.
        l.send(R::PassPriority);
        let told = announce(&mut l, R::PassPriority, mode, None);
        let expected = announcement(json!("trig"), name);
        for (viewer, told) in VIEWERS.into_iter().zip(&told) {
            let stack = stack_of(&l, viewer);
            assert_eq!(stack.len(), 1, "{viewer:?}: {stack:?}");
            assert_eq!(stack[0]["announcement"], expected, "{viewer:?}");
            let events = events_of(told, "TriggerPutOnStackEvent");
            assert_eq!(events.len(), 1, "{viewer:?}: {told:?}");
            assert_eq!(events[0]["announcement"], expected, "{viewer:?}");
            assert_eq!(events[0]["stackObjectId"], stack[0]["objectId"]);
        }
        views.push(seen_by(&l.t, VIEWERS[1])["zones"]["stack"].clone());
        assert_eq!(
            stack_of(&l.restored(), VIEWERS[1]),
            stack_of(&l, VIEWERS[1])
        );
    }
    assert_ne!(views[0], views[1], "matches that differ only in the mode");
}

/// REQ-NET-004, CR 707.10: a copy has the modes of the original, and the copying ability shows
/// what it targets.
#[test]
fn req_net_004_a_copy_shows_the_mode_it_was_copied_with() {
    for (mode, name) in MODES {
        let (mut l, [it, copier]) = board([THING, COPIER]);
        activate_with(&mut l, it, "act", mode);
        let original = l.t.view()["zones"]["stack"][0]["objectId"].clone();
        let id = original.as_str().unwrap().trim_start_matches("OBJ_");
        let aim = ObjectId::new(id.parse().unwrap());
        let copy = R::Activate {
            object: copier,
            ability_id: "copy".into(),
        };
        announce(&mut l, copy, mode, Some(aim));
        let top = &stack_of(&l, VIEWERS[1])[0]["announcement"];
        assert_eq!(top["abilityId"], "copy");
        let aimed = json!([{"slot": 0, "target": {"kind": "OBJECT", "id": original}}]);
        assert_eq!(top["targets"], aimed);
        l.send(R::PassPriority);
        announce(&mut l, R::PassPriority, mode, None);
        for viewer in VIEWERS {
            let stack = stack_of(&l, viewer);
            assert_eq!(stack.len(), 2, "{viewer:?}");
            assert_ne!(stack[0]["objectId"], stack[1]["objectId"]);
            for entry in &stack {
                let expected = announcement(json!("act"), name);
                assert_eq!(entry["announcement"], expected, "{viewer:?}");
            }
        }
    }
}

/// REQ-NET-004, CR 601.2b, 700.2a: the modes and targets of a spell, which has no ability id.
#[test]
fn req_net_004_everybody_sees_the_mode_of_a_spell() {
    for (mode, name) in MODES {
        let mut l = open(&cards());
        let it = in_hand(&mut l.t, RITE);
        let action = actions(&l.t).into_iter().find(|a| about(a) == Some(it));
        let told = announce(&mut l, action.unwrap(), mode, None);
        for (viewer, told) in VIEWERS.into_iter().zip(&told) {
            let expected = announcement(Value::Null, name);
            assert_eq!(stack_of(&l, viewer)[0]["announcement"], expected);
            let events = events_of(told, "SpellCastEvent");
            assert_eq!(events.len(), 1, "{told:?}");
            assert_eq!(events[0]["announcement"], expected, "{viewer:?}");
        }
    }
}

/// REQ-CORE-004, REQ-NET-004, CR 708.5: only its controller is told the mode of an ability of a
/// face-down permanent. For the others, matches that differ in the mode are equal.
#[test]
fn req_net_004_a_hidden_source_tells_no_mode() {
    let mut others = vec![];
    for (mode, name) in MODES {
        let (mut l, [body, lender]) = board([BODY, LENDER]);
        l.arrange(SandboxCommand::MutatePermanent {
            object: body,
            mutations: vec![PermanentMutation::SetFaceDown(true)],
        });
        activate_with(&mut l, lender, "life", 0);
        l.send(R::PassPriority);
        let told = announce(&mut l, R::PassPriority, mode, None);
        assert_eq!(stack(&l.t), 1);
        let own = &stack_of(&l, VIEWERS[0])[0]["announcement"];
        assert_eq!(*own, announcement(json!("lent"), name));
        for (viewer, told) in VIEWERS.into_iter().zip(&told).skip(1) {
            let entry = &stack_of(&l, viewer)[0];
            assert!(entry.get("announcement").is_none(), "{viewer:?}: {entry}");
            let events = events_of(told, "TriggerPutOnStackEvent");
            assert_eq!(events.len(), 1, "{told:?}");
            assert_eq!(events[0]["announcement"], Value::Null, "{viewer:?}");
            for text in [entry.to_string(), json!(told).to_string()] {
                assert!(!text.contains(name), "{viewer:?} is told {name}: {text}");
            }
        }
        others.push(json!([stack_of(&l, VIEWERS[1]), stack_of(&l, VIEWERS[2])]));
    }
    assert_eq!(others[0], others[1]);
}

/// REQ-NET-004, REQ-API-003: neither a trigger that a sandbox command injected nor a spell that
/// one put on the stack is announced, not even to its controller.
#[test]
fn req_net_004_a_sandbox_command_announces_nothing() {
    let (mut l, [lender]) = board([LENDER]);
    l.arrange(SandboxCommand::InjectTrigger {
        node: on_gain("lent_by_command"),
        controller: P1,
        source: Some(lender),
    });
    activate_with(&mut l, lender, "life", 0);
    l.send(R::PassPriority);
    let told = announce(&mut l, R::PassPriority, 1, None);
    let all = l.t.view()["zones"]["stack"].clone();
    assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    for (viewer, told) in VIEWERS.into_iter().zip(&told) {
        let entry = &stack_of(&l, viewer)[0];
        assert!(entry.get("announcement").is_none(), "{viewer:?}: {entry}");
        let events = events_of(told, "TriggerPutOnStackEvent");
        assert_eq!(events[0]["announcement"], Value::Null, "{viewer:?}");
    }

    let free = ritual(RITE, json!([gain(1)]));
    let mut l = open(&[free]);
    l.arrange(SandboxCommand::SpawnCard {
        card_def_id: RITE.into(),
        zone: ZoneId::Stack,
        position: Position::Top,
        owner: P1,
        controller: P1,
        face_down: false,
    });
    for viewer in VIEWERS {
        let entry = &stack_of(&l, viewer)[0];
        assert_eq!(entry["cardDefId"], RITE);
        assert!(entry.get("announcement").is_none(), "{viewer:?}: {entry}");
    }
}

/// REQ-NET-004: a mana ability doesn't use the stack; its event has its id.
#[test]
fn req_net_004_event_of_a_mana_ability_names_it() {
    let mut l = open(&[rock("test.rock", "{G}")]);
    let it = field(&mut l.t, "test.rock");
    let make = R::Activate {
        object: it,
        ability_id: "make".into(),
    };
    for (viewer, told) in VIEWERS.into_iter().zip(&announce(&mut l, make, 0, None)) {
        let events = events_of(told, "AbilityActivatedEvent");
        assert_eq!(events.len(), 1, "{viewer:?}: {told:?}");
        assert_eq!(events[0]["stackObjectId"], Value::Null);
        let expected = json!({"abilityId": "make", "modes": [], "targets": []});
        assert_eq!(events[0]["announcement"], expected, "{viewer:?}");
    }
}
