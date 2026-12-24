// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-TEST-001. Two effects that grant one triggered ability to a permanent make
//! two independent instances: a state trigger waits only for its own instance to leave the
//! stack, and a trigger that waits keeps the ability it triggered with, whichever effect ends or
//! begins (CR 603.8, 113.2c, 113.7a). Black-box: written from the brief of issue #384
//! (decision 3).

#[path = "spec_api_384_support.rs"]
mod support;

use serde_json::{Value, json};
use support::*;

const FISH: &str = "test.fish";
/// Whose presence is the condition of the state triggers.
const LAMP: &str = "test.lamp";

/// What grants a copy of the ability to the fish; the copies have one id and differ in the life
/// they gain, so that a resolution tells which copy it was.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Instance {
    One,
    Hundred,
}
use Instance::{Hundred, One};

impl Instance {
    fn other(self) -> Instance {
        match self {
            One => Hundred,
            Hundred => One,
        }
    }
    fn gain(self) -> i64 {
        match self {
            One => 1,
            Hundred => 100,
        }
    }
    fn add(self) -> &'static str {
        match self {
            One => "add_one",
            Hundred => "add_hundred",
        }
    }
    fn end(self) -> &'static str {
        match self {
            One => "end_one",
            Hundred => "end_hundred",
        }
    }
    fn subtype(self) -> &'static str {
        match self {
            One => "Shrine",
            Hundred => "Cartouche",
        }
    }
}
const BOTH: [Instance; 2] = [One, Hundred];

/// "As long as you control an Equipment": a state trigger.
fn while_lit() -> Value {
    json!({"mode": "STATE", "state": {"pred": "CONTROLS", "player": you(),
        "selector": kin("Equipment")}})
}
/// "Whenever an Equipment enters": an event trigger.
fn when_lit() -> Value {
    on_event("ENTERS", kin("Equipment"))
}
/// The effect that grants copy `copy` of the ability "t".
fn grant(trigger: &Value, copy: Instance) -> Value {
    let ability = triggered("t", trigger.clone(), json!([gain(lit(copy.gain()))]));
    char_effect(
        "6",
        of_type("Creature"),
        json!({"op": "ADD_ABILITY", "ability": ability}),
    )
}

/// The fish and the copies `granted`, in this order, by one enchantment each.
fn table(trigger: &Value, granted: &[Instance]) -> Game {
    let charm = |copy: Instance| {
        card(
            &format!("test.charm_{}", copy.gain()),
            "Enchantment",
            &[copy.subtype()],
            "{0}",
            json!([{"kind": "STATIC", "abilityId": "s", "effects": [grant(trigger, copy)]}]),
        )
    };
    let cards = vec![
        card(FISH, "Creature", &["Fish"], "{0}", json!([])),
        card(LAMP, "Artifact", &["Equipment"], "{0}", json!([])),
        charm(One),
        charm(Hundred),
    ];
    let put = |name: &str| {
        move_to(
            json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
                has_subtype(name), {"pred": "OWNED_BY", "player": you()}]}),
            "BATTLEFIELD",
        )
    };
    let end = |copy: Instance| move_to(kin(copy.subtype()), "GRAVEYARD");
    let mut buttons = vec![
        button("fish", &[], json!([put("Fish")])),
        button("light", &[], json!([put("Equipment")])),
        button("dark", &[], json!([move_to(kin("Equipment"), "GRAVEYARD")])),
        button(
            "resolved_hundred",
            &[],
            json!([lasting(
                "UNTIL_END_OF_TURN",
                json!([grant(trigger, Hundred)])
            )]),
        ),
    ];
    for copy in BOTH {
        buttons.push(button(copy.add(), &[], json!([put(copy.subtype())])));
        buttons.push(button(copy.end(), &[], json!([end(copy)])));
        buttons.push(button(
            &format!("light_and_{}", copy.end()),
            &[],
            json!([put("Equipment"), end(copy)]),
        ));
        buttons.push(button(
            &format!("light_and_{}_for_other", copy.end()),
            &[],
            json!([put("Equipment"), end(copy), put(copy.other().subtype())]),
        ));
    }
    let mut g = Game::new(2, cards, buttons);
    g.press("fish", &[]);
    for copy in granted {
        g.press(copy.add(), &[]);
    }
    assert!(g.stack().is_empty());
    g
}

/// Resolves the top of the stack and tells which copy it was.
fn resolve(g: &mut Game) -> Instance {
    let life = g.life(1);
    g.resolve_top();
    match g.life(1) - life {
        1 => One,
        100 => Hundred,
        n => panic!("no copy gains {n}"),
    }
}
/// Ends the condition and resolves what is left on the stack; gives the life gained.
fn finish(g: &mut Game) -> i64 {
    let (life, left) = (g.life(1), g.stack().len());
    g.press("dark", &[]);
    assert_eq!(g.stack().len(), left, "nothing triggers in the dark");
    g.settle();
    g.life(1) - life
}
/// The ids of the abilities put on the stack so far, in order.
fn stacked_ids(g: &Game) -> Vec<String> {
    g.events
        .iter()
        .filter(|e| e["type"] == "TriggerPutOnStackEvent")
        .map(|e| e["abilityId"].as_str().unwrap().to_owned())
        .collect()
}
/// The ids of the fish's triggered abilities, as shown to clients.
fn shown(g: &Game) -> Vec<String> {
    let fish = g.permanent(FISH);
    let all = fish["evaluatedCharacteristics"]["abilities"].clone();
    all.as_array()
        .unwrap()
        .iter()
        .filter(|a| a["kind"] == "TRIGGERED")
        .map(|a| a["abilityId"].as_str().unwrap().to_owned())
        .collect()
}

/// Control, REQ-EVENT-002, CR 603.8, 113.2c: with nothing granted or ended meanwhile, both copies
/// trigger, each triggers again only after its own instance has left the stack, and none does
/// once the condition is false.
#[test]
fn req_event_002_cr_603_8_control_copies_trigger_independently() {
    for reverse in [false, true] {
        let mut g = table(&while_lit(), &BOTH);
        g.reverse = reverse;
        g.press("light", &[]);
        assert_eq!(g.stack().len(), 2, "one instance for each copy");
        let first = resolve(&mut g);
        assert_eq!(g.stack().len(), 2, "that copy triggered again");
        assert_eq!(resolve(&mut g), first, "and its new instance is on top");
        assert_eq!(g.stack().len(), 2);
        assert_eq!(finish(&mut g), 101);
        assert!(g.stack().is_empty());
    }
}

/// Both copies are on the stack and one of them ends. Nothing
/// triggers because of that. The copy that is left triggers again when its own instance leaves
/// the stack, and not when the instance of the ended copy does.
fn end_one_of_two(granted: [Instance; 2], ended: Instance) {
    let mut tops = vec![];
    for reverse in [false, true] {
        let name = format!("{granted:?}, {ended:?} ends, reverse: {reverse}");
        let mut g = table(&while_lit(), &granted);
        g.reverse = reverse;
        g.press("light", &[]);
        assert_eq!(g.stack().len(), 2, "{name}");
        g.press(ended.end(), &[]);
        assert_eq!(g.stack().len(), 2, "nothing left or came: {name}");
        let first = resolve(&mut g);
        tops.push(first);
        if first == ended {
            assert_eq!(g.stack().len(), 1, "the other instance still waits: {name}");
            assert_eq!(resolve(&mut g), ended.other(), "{name}");
            assert_eq!(g.stack().len(), 1, "it triggers again: {name}");
            assert_eq!(finish(&mut g), ended.other().gain(), "{name}");
        } else {
            assert_eq!(g.stack().len(), 2, "it triggers again: {name}");
            assert_eq!(resolve(&mut g), ended.other(), "{name}");
            assert_eq!(finish(&mut g), 101, "{name}");
        }
    }
    assert_ne!(tops[0], tops[1], "both orders of resolution");
}

/// REQ-EVENT-002, CR 603.8, 113.2c: the copy of the effect that is older ends.
#[test]
fn req_event_002_cr_603_8_older_copy_ends() {
    end_one_of_two([One, Hundred], One);
}
/// REQ-EVENT-002, CR 603.8, 113.2c: the same with the two effects swapped.
#[test]
fn req_event_002_cr_603_8_older_copy_ends_other_order() {
    end_one_of_two([Hundred, One], Hundred);
}
/// REQ-EVENT-002, CR 603.8, 113.2c: the copy of the effect that is newer ends.
#[test]
fn req_event_002_cr_603_8_newer_copy_ends() {
    end_one_of_two([One, Hundred], Hundred);
}
/// REQ-EVENT-002, CR 603.8, 113.2c: the same with the two effects swapped.
#[test]
fn req_event_002_cr_603_8_newer_copy_ends_other_order() {
    end_one_of_two([Hundred, One], One);
}

/// REQ-EVENT-002, CR 603.8, 113.2c: a copy granted while the instance of another one waits
/// triggers at once, and the waiting one does not trigger again.
#[test]
fn req_event_002_cr_603_8_copy_added_while_another_waits() {
    for old in BOTH {
        let mut g = table(&while_lit(), &[old]);
        g.press("light", &[]);
        assert_eq!(g.stack().len(), 1);
        g.press(old.other().add(), &[]);
        assert_eq!(g.stack().len(), 2, "the new copy triggers: {old:?} first");
        assert_eq!(resolve(&mut g), old.other());
        assert_eq!(g.stack().len(), 2, "and again");
        assert_eq!(finish(&mut g), 101);
    }
}

/// REQ-EVENT-002, CR 603.8, 113.2c: one copy ends while its instance waits, and another effect
/// grants the ability. The new copy is not blocked by the instance of the old one.
#[test]
fn req_event_002_cr_603_8_waiting_copy_is_replaced_by_another() {
    for old in BOTH {
        let mut g = table(&while_lit(), &[old]);
        g.press("light", &[]);
        g.press(old.end(), &[]);
        assert_eq!(g.stack().len(), 1, "the instance stays (CR 113.7a)");
        g.press(old.other().add(), &[]);
        assert_eq!(g.stack().len(), 2, "the new copy triggers: {old:?} ended");
        assert_eq!(resolve(&mut g), old.other());
        assert_eq!(g.stack().len(), 2, "and again");
        assert_eq!(finish(&mut g), 101);
    }
}

/// REQ-EVENT-002, CR 603.8, 113.2c: the same with a copy that a resolved effect grants: the
/// static effect ends and the other copy is neither released nor blocked.
#[test]
fn req_event_002_cr_603_8_copy_of_a_resolved_effect() {
    for static_first in [true, false] {
        for reverse in [false, true] {
            let name = format!("static first: {static_first}, reverse: {reverse}");
            let mut g = table(&while_lit(), &[]);
            g.reverse = reverse;
            let mut grants = [One.add(), "resolved_hundred"];
            if !static_first {
                grants.reverse();
            }
            for ability in grants {
                g.press(ability, &[]);
            }
            g.press("light", &[]);
            assert_eq!(g.stack().len(), 2, "{name}");
            g.press(One.end(), &[]);
            assert_eq!(g.stack().len(), 2, "{name}");
            let left = if resolve(&mut g) == One { 1 } else { 2 };
            assert_eq!(g.stack().len(), left, "{name}");
        }
    }
}

/// REQ-EVENT-002, CR 113.7a, 113.2c: event triggers of both copies are on the stack and one copy
/// ends. Each resolves with the ability it triggered with.
#[test]
fn req_event_002_cr_113_7a_stacked_trigger_keeps_its_body() {
    for granted in [[One, Hundred], [Hundred, One]] {
        for ended in BOTH {
            let mut g = table(&when_lit(), &granted);
            g.press("light", &[]);
            assert_eq!(g.stack().len(), 2);
            g.press(ended.end(), &[]);
            let mut seen = vec![resolve(&mut g), resolve(&mut g)];
            seen.sort_by_key(|c| c.gain());
            assert_eq!(seen, BOTH, "{granted:?}, {ended:?} ended");
            assert!(g.stack().is_empty());
        }
    }
}

/// REQ-EVENT-002, CR 113.7a, 113.2c: one effect makes both copies trigger and then ends one of
/// them, before the triggers are put on the stack. Each still has the ability it triggered with.
#[test]
fn req_event_002_cr_113_7a_waiting_trigger_keeps_its_body() {
    for granted in [[One, Hundred], [Hundred, One]] {
        for ended in BOTH {
            let mut g = table(&when_lit(), &granted);
            g.press(&format!("light_and_{}", ended.end()), &[]);
            assert_eq!(g.permanents(LAMP).len(), 1);
            assert_eq!(g.stack().len(), 2, "{granted:?}, {ended:?} ended");
            let mut seen = vec![resolve(&mut g), resolve(&mut g)];
            seen.sort_by_key(|c| c.gain());
            assert_eq!(seen, BOTH, "{granted:?}, {ended:?} ended");
            assert!(g.stack().is_empty());
        }
    }
}

/// REQ-EVENT-002, CR 113.7a, 113.2c: the copy that triggered ends and another effect grants the
/// ability, while the trigger is on the stack or before it is put there. It keeps the ability it
/// triggered with, and the new copy, which was not there for the event, does not trigger.
#[test]
fn req_event_002_cr_113_7a_replaced_copy_keeps_the_body_of_its_trigger() {
    for old in BOTH {
        for stacked in [true, false] {
            let mut g = table(&when_lit(), &[old]);
            if stacked {
                g.press("light", &[]);
                g.press(old.end(), &[]);
                g.press(old.other().add(), &[]);
            } else {
                g.press(&format!("light_and_{}_for_other", old.end()), &[]);
            }
            assert_eq!(shown(&g), ["t"], "the new copy");
            assert_eq!(g.stack().len(), 1, "{old:?}, stacked: {stacked}");
            assert_eq!(resolve(&mut g), old, "stacked: {stacked}");
            assert!(g.stack().is_empty());
        }
    }
}

/// REQ-EVENT-002: the ids shown to clients are those of before: the shared id in the view of the
/// permanent, and a numbered one for the second copy when it is put on the stack.
#[test]
fn req_event_002_shown_ability_ids_do_not_change() {
    for trigger in [while_lit(), when_lit()] {
        for ended in BOTH {
            let mut g = table(&trigger, &BOTH);
            assert_eq!(shown(&g), ["t", "t"]);
            g.press("light", &[]);
            assert_eq!(stacked_ids(&g), ["t", "t.instance.1"]);
            g.press(ended.end(), &[]);
            assert_eq!(shown(&g), ["t"]);
            assert_eq!(stacked_ids(&g).len(), 2);
        }
    }
}
