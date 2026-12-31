// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-004, REQ-NET-004, REQ-ING-008, issue #504: a creature type chosen in secret as a
//! permanent enters stays with the player who chose it (CR 614.12a). Synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const TYPE: &str = "Zombie";

/// "As this enters, choose a creature type", with these further members of the choice.
fn chooser(more: &Value) -> CardDefinitionDSL {
    let mut choice = json!({"chooser": you(), "kind": "CREATURE_TYPE"});
    for (name, value) in more.as_object().unwrap() {
        choice[name] = value.clone();
    }
    let op = json!([{"op": "CHOOSE", "store": "chosenType", "choice": choice}]);
    thing(json!([replacing("as", "ENTERS", itself(), op)]))
}
/// Player 1 plays the card and is asked for the type; the answer isn't given yet.
fn asked(hidden: bool) -> Live {
    let mut l = open(&[chooser(&json!({ "hidden": hidden }))]);
    l.begin_until_type();
    l
}
trait UntilType {
    fn begin_until_type(&mut self);
    fn is_type(&self) -> bool;
}
impl UntilType for Live {
    fn is_type(&self) -> bool {
        matches!(&self.t.request().payload,
            ChoicePayload::ChooseOptionOrValue { option_type, .. } if option_type == "CREATURE_TYPE")
    }
    fn begin_until_type(&mut self) {
        let it = in_hand(&mut self.t, THING);
        self.take(it);
        for _ in 0..20 {
            if self.is_type() {
                return;
            }
            self.advance();
        }
        panic!("no question for a type: {:?}", self.t.request());
    }
}
fn choose(l: &mut Live, name: &str) -> StepResult {
    let value = ChoiceValue::Text(name.into());
    l.send(R::SubmitChoiceValue { value })
}
fn memory(l: &Live, viewer: Viewer) -> Value {
    let v = seen_by(&l.t, viewer);
    let all = v["zones"]["battlefield"].as_array().unwrap().clone();
    let it = all.iter().find(|o| o["cardDefId"] == THING);
    it.unwrap_or_else(|| panic!("{all:?}"))["memory"].clone()
}

/// REQ-CORE-004, REQ-NET-004: the request says whether the choice is hidden. A hidden type is
/// shown to the player who chose it and to nobody else; an open one to everybody.
#[test]
fn req_core_004_a_hidden_entry_choice_is_told_only_to_its_chooser() {
    for hidden in [true, false] {
        let mut l = asked(hidden);
        assert_eq!(l.t.request().hidden, hidden);
        choose(&mut l, TYPE);
        for viewer in VIEWERS {
            let events = l.t.engine.get_domain_events(l.t.session, viewer).unwrap();
            let text = json!(events).to_string();
            assert!(!text.contains(TYPE), "{viewer:?}: {text}");
        }
        let shown = json!({"chosenType": {"kind": "CREATURE_TYPE", "value": TYPE}});
        for l in [l.restored(), l] {
            let kept = &l.permanent(THING)["memory"];
            assert_eq!(*kept, shown, "omniscient");
            assert_eq!(memory(&l, VIEWERS[0]), shown, "the chooser");
            for viewer in &VIEWERS[1..] {
                let expected = if hidden { json!({}) } else { shown.clone() };
                assert_eq!(memory(&l, *viewer), expected, "{viewer:?}, {hidden}");
                let all = seen_by(&l.t, *viewer).to_string();
                assert_eq!(all.contains(TYPE), !hidden, "{viewer:?}");
            }
        }
    }
}

/// REQ-CORE-004, REQ-API-004: a fork for the opponent doesn't depend on a type chosen in secret,
/// in the view of the chooser either; a fork for the chooser keeps it.
#[test]
fn req_core_004_a_fork_for_the_opponent_does_not_know_the_type() {
    let fork = |name: &str, viewer: PlayerId| {
        let mut l = asked(true);
        choose(&mut l, name);
        l.t.session = l.t.fork(Some(viewer), &[(FILLER, 20), (THING, 1)]);
        memory(&l, VIEWERS[0])["chosenType"].clone()
    };
    let [one, other] = [TYPE, "Goblin"].map(|name| fork(name, P2));
    assert_eq!(one, other, "the sample tells the choice");
    assert_eq!(one["kind"], "CREATURE_TYPE");
    assert_eq!(fork(TYPE, P1)["value"], TYPE);
}

/// REQ-ING-008: the other members of the choice have no effect here, so a definition that sets one
/// is refused at registration with a message, and not silently misread.
#[test]
fn req_ing_008_members_that_an_entry_choice_ignores_are_refused() {
    for ok in [
        json!({}),
        json!({"hidden": true}),
        json!({"hidden": false}),
        json!({"chooser": foes()}),
        json!({"min": lit(2), "max": lit(2)}),
    ] {
        let (_, faults) = register(&[chooser(&ok)]);
        assert!(faults.is_empty(), "{ok}: {faults:?}");
    }
    for bad in [
        json!({"chooser": foes(), "random": true}),
        json!({"min": lit(3), "max": lit(3)}),
        json!({"min": lit(1), "max": lit(2)}),
        json!({"upTo": true, "max": lit(1)}),
        json!({"random": true}),
    ] {
        let (_, faults) = register(&[chooser(&bad)]);
        assert!(!faults.is_empty(), "{bad} is accepted");
    }
}
