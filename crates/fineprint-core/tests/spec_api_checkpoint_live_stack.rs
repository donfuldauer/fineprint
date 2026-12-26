// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers the objects of the stack, the triggers on their way to it
//! and the effects a sandbox command adds (REQ-NFR-006, REQ-CORE-006). The two matches of a
//! pair differ in one answer or one injected node. Black-box: from the brief of issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

// ---------------------------------------------------------------------------------------------
// Triggered abilities on the stack.

/// "Whenever you lose life, choose one: gain 1, or gain 5", and a button that loses life.
fn modal_trigger() -> Vec<Value> {
    let mut t = triggered("t", on_event("LIFE_LOST", you()), json!([]));
    t["modes"] = modes(json!([gain(1)]), json!([gain(5)]));
    vec![t, button("ping", json!([lose_by(you(), 1)]))]
}

/// REQ-NFR-006, REQ-CORE-006: the mode chosen as a triggered ability went on the stack.
#[test]
fn req_nfr_006_mode_of_a_trigger_on_the_stack() {
    assert_covered(
        |second| {
            let mut t = staged(2, modal_trigger());
            open_action(&mut t, "ping");
            answer_next(&mut t, mode(second));
            until_priority(&mut t);
            assert_eq!((t.stack_len(), t.life(1)), (1, 19));
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the instructions of a one-shot delayed trigger that has triggered.
#[test]
fn req_nfr_006_instructions_of_a_delayed_trigger_on_the_stack() {
    assert_covered(
        |second| {
            let later = |n| json!([delayed(at_end(), json!([gain(n)]))]);
            let mut t = staged(
                2,
                vec![button("later", json!([either(later(1), later(5))]))],
            );
            press(&mut t, "later", &[mode(second)]);
            while t.stack_len() == 0 {
                t.step();
            }
            assert_eq!(t.view()["turnInfo"]["step"], "END");
            assert_eq!((t.stack_len(), lives(&t)), (1, vec![20, 20]));
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the target a delayed trigger remembers from its creator.
#[test]
fn req_nfr_006_remembered_target_of_a_delayed_trigger_on_the_stack() {
    assert_covered(
        |second| {
            let bound = json!({"ref": "BOUND", "var": "$p"});
            let mut later = delayed(at_end(), json!([gain_by(bound, 3)]));
            later["captures"] = json!({"$p": aimed()});
            let mut t = staged(2, vec![aimed_button("later", a_player(), json!([later]))]);
            press(&mut t, "later", &[at_player(if second { P2 } else { P1 })]);
            while t.stack_len() == 0 {
                t.step();
            }
            assert_eq!((t.stack_len(), lives(&t)), (1, vec![20, 20]));
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the instructions of a reflexive trigger on the stack.
#[test]
fn req_nfr_006_instructions_of_a_reflexive_trigger_on_the_stack() {
    assert_covered(
        |second| {
            let reflexive = |n| {
                json!([{"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [lose_by(you(), 1)],
                    "effect": [gain(n)]}])
            };
            let mut t = staged(
                2,
                vec![button("go", json!([either(reflexive(2), reflexive(6))]))],
            );
            open_action(&mut t, "go");
            answer_next(&mut t, mode(second));
            until_priority(&mut t);
            assert_eq!((t.stack_len(), t.life(1)), (1, 19));
            t
        },
        lives_after,
    );
}

/// Whoever is targeted loses 1 life and gains it back; "whenever a player loses life, that
/// player gains 3".
fn bound_trigger(id: &str, n: i64) -> Value {
    let mut trigger = on_event("LIFE_LOST", everyone());
    trigger["event"]["bind"] = json!({"player": "$p"});
    triggered(
        id,
        trigger,
        json!([gain_by(json!({"ref": "BOUND", "var": "$p"}), n)]),
    )
}
fn blink() -> Value {
    aimed_button(
        "blink",
        a_player(),
        json!([lose_by(aimed(), 1), gain_by(aimed(), 1)]),
    )
}

/// REQ-NFR-006, REQ-CORE-006: the same when both players lost and gained as much, and the ability
/// triggers only once each turn: the first of them is bound.
#[test]
fn req_nfr_006_binding_of_a_trigger_after_equal_events() {
    assert_covered(
        |second| {
            let blink = |p: &Value| json!([lose_by(p.clone(), 1), gain_by(p.clone(), 1)]);
            let (me, them) = (blink(&you()), blink(&json!({"ref": "EACH_OPPONENT"})));
            let both = |a: &Value, b: &Value| json!([a[0], a[1], b[0], b[1]]);
            let both = either(both(&me, &them), both(&them, &me));
            let mut once = bound_trigger("t", 3);
            once["limit"] = json!({"perTurn": 1});
            let mut t = staged(2, vec![once, button("both", json!([both]))]);
            open_action(&mut t, "both");
            answer_next(&mut t, mode(second));
            until_priority(&mut t);
            assert_eq!((t.stack_len(), lives(&t)), (1, vec![20, 20]));
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the player a trigger event bound.
#[test]
fn req_nfr_006_binding_of_a_trigger_on_the_stack() {
    assert_covered(
        |second| {
            let mut t = staged(2, vec![bound_trigger("t", 3), blink()]);
            hold(&mut t, "blink", &[at_player(if second { P2 } else { P1 })]);
            t.answer(R::PassPriority);
            t.answer(R::PassPriority);
            until_priority(&mut t);
            assert_eq!((t.stack_len(), lives(&t)), (1, vec![20, 20]));
            t
        },
        lives_after,
    );
}

// ---------------------------------------------------------------------------------------------
// Activated abilities and copies.

/// REQ-NFR-006, REQ-CORE-006: the mode of an activated ability on the stack.
#[test]
fn req_nfr_006_mode_of_an_activated_ability_on_the_stack() {
    assert_covered(
        |second| {
            let choice = modal_button("choice", json!([gain(1)]), json!([gain(5)]));
            let mut t = staged(2, vec![choice]);
            hold(&mut t, "choice", &[mode(second)]);
            assert_eq!(t.stack_len(), 1);
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the target of an activated ability on the stack.
#[test]
fn req_nfr_006_target_of_an_activated_ability_on_the_stack() {
    assert_covered(
        |second| {
            let heal = aimed_button("heal", a_player(), json!([gain_by(aimed(), 3)]));
            let mut t = staged(2, vec![heal]);
            hold(&mut t, "heal", &[at_player(if second { P2 } else { P1 })]);
            assert_eq!(t.stack_len(), 1);
            t
        },
        lives_after,
    );
}

/// The ids on the stack, ascending: the order in which the objects were put there.
fn stack_ids(t: &Table) -> Vec<u64> {
    let v = t.view();
    let mut ids: Vec<u64> = v["zones"]["stack"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let id = o["objectId"].as_str().unwrap();
            id.trim_start_matches("OBJ_").parse().unwrap()
        })
        .collect();
    ids.sort_unstable();
    ids
}
fn copier() -> Value {
    aimed_button(
        "copy",
        json!({"zones": ["STACK"]}),
        json!([{"op": "COPY_SPELL_OR_ABILITY", "objects": aimed()}]),
    )
}
/// Copies the `index`th object of the stack; the originals and the copy stay.
fn copy_one(t: &mut Table, index: usize) {
    let ids = stack_ids(t);
    let aim = R::SelectTargets {
        targets: vec![vec![ChoiceTarget::Object(ObjectId::new(ids[index]))]],
    };
    hold(t, "copy", &[aim]);
    let full = t.stack_len();
    t.answer(R::PassPriority);
    t.answer(R::PassPriority);
    until_priority(t);
    assert_eq!(t.stack_len(), full, "the copy took the place of the copier");
}

/// REQ-NFR-006, REQ-CORE-006: which of two activated abilities a copy on the stack repeats.
#[test]
fn req_nfr_006_copy_of_an_activated_ability_on_the_stack() {
    assert_covered(
        |second| {
            let choice = modal_button("choice", json!([gain(1)]), json!([gain(5)]));
            let mut t = staged(2, vec![choice, copier()]);
            hold(&mut t, "choice", &[mode(false)]);
            hold(&mut t, "choice", &[mode(true)]);
            copy_one(&mut t, second.into());
            assert_eq!(t.stack_len(), 3);
            t
        },
        lives_after,
    );
}

/// REQ-NFR-006, REQ-CORE-006: which of two triggered abilities a copy on the stack repeats.
#[test]
fn req_nfr_006_copy_of_a_triggered_ability_on_the_stack() {
    assert_covered(
        |second| {
            let mut abilities = modal_trigger();
            abilities.push(copier());
            let mut t = staged(2, abilities);
            for (n, m) in [(1, false), (2, true)] {
                open_action(&mut t, "ping");
                answer_next(&mut t, mode(m));
                until_priority(&mut t);
                assert_eq!(t.stack_len(), n);
            }
            copy_one(&mut t, second.into());
            assert_eq!((t.stack_len(), t.life(1)), (3, 18));
            t
        },
        lives_after,
    );
}

// ---------------------------------------------------------------------------------------------
// Triggers waiting to be put on the stack.

fn order(first_last: bool) -> R {
    R::OrderTriggers {
        order: if first_last { vec![1, 0] } else { vec![0, 1] },
    }
}

/// REQ-NFR-006: two triggers wait while their order is asked, one of them a one-shot delayed
/// trigger that is no longer in the list of delayed triggers.
#[test]
fn req_nfr_006_instructions_of_a_waiting_delayed_trigger() {
    assert_covered(
        |second| {
            let later = |n| json!([delayed(at_end(), json!([gain(n)]))]);
            let mut t = staged(
                2,
                vec![
                    button("later", json!([either(later(1), later(5))])),
                    triggered("other", at_end(), json!([gain(10)])),
                ],
            );
            press(&mut t, "later", &[mode(second)]);
            until_fits(&mut t, &order(false));
            assert_eq!((t.stack_len(), lives(&t)), (0, vec![20, 20]));
            t
        },
        |t| {
            answer_next(t, order(false));
            lives_after(t)
        },
    );
}

/// REQ-NFR-006: the event binding of triggers that wait while their order is asked.
#[test]
fn req_nfr_006_binding_of_a_waiting_trigger() {
    assert_covered(
        |second| {
            let watchers = vec![bound_trigger("t", 3), bound_trigger("u", 4), blink()];
            let mut t = staged(2, watchers);
            hold(&mut t, "blink", &[at_player(if second { P2 } else { P1 })]);
            until_fits(&mut t, &order(false));
            assert_eq!(lives(&t), [20, 20]);
            t
        },
        |t| {
            answer_next(t, order(false));
            lives_after(t)
        },
    );
}

/// REQ-NFR-006: the order that was chosen, once the triggers are on the stack.
#[test]
fn req_nfr_006_order_of_triggers_put_on_the_stack() {
    assert_covered(
        |second| {
            let mut t = staged(
                2,
                vec![
                    triggered(
                        "set",
                        at_end(),
                        json!([{"op": "SET_LIFE", "player": you(),
                        "amount": lit(30)}]),
                    ),
                    triggered("add", at_end(), json!([gain(1)])),
                ],
            );
            answer_next(&mut t, order(second));
            until_priority(&mut t);
            assert_eq!((t.stack_len(), lives(&t)), (2, vec![20, 20]));
            t
        },
        lives_after,
    );
}

// ---------------------------------------------------------------------------------------------
// Effects added by sandbox commands.

/// Everyone gains 1 life, loses 1 life or is dealt 1 damage; each creature is destroyed. There
/// is one creature.
fn plain_console() -> Table {
    let creature = card("test.beast", "Creature", &[], "{0}", json!([]));
    let abilities = vec![
        button("gain", json!([gain_by(everyone(), 1)])),
        button("ping", json!([lose_by(everyone(), 1)])),
        button(
            "burn",
            json!([{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "recipients": everyone(),
                "amount": lit(1)}]),
        ),
        button(
            "kill",
            json!([{"op": "DESTROY", "objects": of_type("Creature")}]),
        ),
    ];
    let mut t = staged_with(2, abilities, vec![creature]);
    t.act("test.beast", None);
    t
}
fn rule(kind: &str, action: &str) -> Value {
    json!({"type": "RULE", "kind": kind, "action": action, "players": you()})
}
fn continuous(node: Value, controller: PlayerId) -> SandboxCommand {
    SandboxCommand::InjectContinuousEffect {
        node,
        controller,
        source: None,
    }
}
/// "If a player would be dealt damage, that player is dealt `n` times as much."
fn times(n: i64) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "r",
        "match": {"event": "DAMAGE_DEALT", "affected": everyone()},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"multiply": n}}]})
}
/// "If a creature would die, you gain `n` life instead."
fn instead(n: i64) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "r",
        "match": {"event": "ZONE_CHANGE", "affected": of_type("Creature"),
            "filters": {"from": "BATTLEFIELD", "to": "GRAVEYARD"}},
        "replaceWith": [{"op": "INSTEAD", "instructions": [gain(n)]}]})
}
fn replacement(node: Value, controller: PlayerId) -> SandboxCommand {
    SandboxCommand::InjectReplacementEffect {
        node,
        controller,
        source: None,
    }
}
fn trigger(node: Value, controller: PlayerId) -> SandboxCommand {
    SandboxCommand::InjectTrigger {
        node,
        controller,
        source: None,
    }
}
fn answering(n: i64) -> Value {
    triggered("w", on_event("LIFE_LOST", you()), json!([gain(n)]))
}
/// Two commands (or none) give two matches; pressing `button` shows the difference.
#[track_caller]
fn assert_injections(button: &str, a: Option<&SandboxCommand>, b: &SandboxCommand) {
    assert_covered(
        |second| {
            let mut t = plain_console();
            if let Some(c) = if second { Some(b) } else { a } {
                t.sandbox(c.clone());
            }
            t
        },
        |t| {
            press(t, button, &[]);
            lives(t)
        },
    );
}

/// REQ-NFR-006: an injected rule effect counts: whether it is there, and whose it is.
#[test]
fn req_nfr_006_injected_rule_effect() {
    let mine = continuous(rule("LIFE_RULE", "CANT_GAIN_LIFE"), P1);
    let theirs = continuous(rule("LIFE_RULE", "CANT_GAIN_LIFE"), P2);
    assert_injections("gain", None, &mine);
    assert_injections("gain", Some(&mine), &theirs);
}

/// REQ-NFR-006: an injected rule effect counts: what it says.
#[test]
fn req_nfr_006_kind_of_an_injected_rule_effect() {
    let life = continuous(rule("LIFE_RULE", "CANT_GAIN_LIFE"), P1);
    let cast = continuous(rule("PROHIBITION", "CAST"), P1);
    assert_injections("gain", Some(&life), &cast);
}

/// REQ-NFR-006: an injected replacement effect of the event bus counts.
#[test]
fn req_nfr_006_injected_damage_replacement() {
    let double = replacement(times(2), P1);
    let triple = replacement(times(3), P1);
    assert_injections("burn", None, &double);
    assert_injections("burn", Some(&double), &triple);
}

/// REQ-NFR-006: an injected replacement of a zone change counts: whether it is there, what it
/// says, and whose it is.
#[test]
fn req_nfr_006_injected_zone_change_replacement() {
    let mine = replacement(instead(1), P1);
    let more = replacement(instead(5), P1);
    let theirs = replacement(instead(1), P2);
    assert_injections("kill", None, &mine);
    assert_injections("kill", Some(&mine), &more);
    assert_injections("kill", Some(&mine), &theirs);
}

/// REQ-NFR-006: an injected triggered ability counts: what it says and who controls it.
#[test]
fn req_nfr_006_injected_trigger() {
    let mine = trigger(answering(2), P1);
    let more = trigger(answering(3), P1);
    let theirs = trigger(answering(2), P2);
    assert_injections("ping", None, &mine);
    assert_injections("ping", Some(&mine), &more);
    assert_injections("ping", Some(&mine), &theirs);
}

/// REQ-NFR-006: the source of an injected ability decides which creature it watches.
#[test]
fn req_nfr_006_source_of_an_injected_trigger() {
    let deaths = |t: &mut Table| {
        press(t, "kill", &[]);
        lives(t)
    };
    assert_covered(
        |second| {
            let kill = json!([{"op": "DESTROY", "objects": of_type("Creature")}]);
            let beasts = ["test.first", "test.second"].map(|id| {
                let kind = if id == "test.first" {
                    "Creature"
                } else {
                    "Enchantment"
                };
                card(id, kind, &[], "{0}", json!([]))
            });
            let mut t = staged_with(2, vec![button("kill", kill)], beasts.to_vec());
            t.act("test.first", None);
            t.act("test.second", None);
            let name = if second { "test.second" } else { "test.first" };
            let id = t.objects("battlefield", name)[0]["objectId"].clone();
            let id = id.as_str().unwrap().trim_start_matches("OBJ_").parse();
            let node = triggered(
                "w",
                on_event("DIES", json!({"ref": "SELF"})),
                json!([gain(3)]),
            );
            t.sandbox(SandboxCommand::InjectTrigger {
                node,
                controller: P1,
                source: Some(ObjectId::new(id.unwrap())),
            });
            t
        },
        deaths,
    );
}
