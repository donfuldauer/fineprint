// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers the answers given since the last ordinary decision, and
//! originals, saves and forks agree on it at every decision (REQ-NFR-006, REQ-CORE-006,
//! REQ-API-005). Black-box: from the brief of issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::hand::support::{LAND_GREEN, def, scripted_answer};
use live::*;

/// The rest of the action goes on by itself; then the life totals.
fn rest(t: &mut Table) -> Vec<i64> {
    t.accept = false;
    lives_after(t)
}

// ---------------------------------------------------------------------------------------------
// Answers inside a resolution.

/// Stops at the last of the "may" questions of the button "go", after `answers`.
fn at_the_last_offer(t: &mut Table, answers: &[R]) {
    open_action(t, "go");
    for a in answers {
        answer_next(t, a.clone());
    }
    until_fits(t, &R::Yes);
    assert!(t.stack_len() > 0, "the ability still resolves");
    assert_eq!(lives(t), [20, 20], "nothing has happened yet in the view");
}

/// REQ-NFR-006, REQ-CORE-006: the first of two "may" questions was answered no or yes.
#[test]
fn req_nfr_006_earlier_offer_of_the_same_resolution() {
    assert_covered(
        |second| {
            let mut t = staged(2, vec![button("go", json!([may(gain(3)), may(gain(10))]))]);
            at_the_last_offer(&mut t, &[yes_or_no(second)]);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the same for the first of three questions, two answers ago.
#[test]
fn req_nfr_006_answer_before_the_last_one() {
    assert_covered(
        |second| {
            let go = button("go", json!([may(gain(3)), may(gain(5)), may(gain(10))]));
            let mut t = staged(2, vec![go]);
            at_the_last_offer(&mut t, &[yes_or_no(second), R::Yes]);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: which of two offers was taken, so that as many answers of each kind
/// were given.
#[test]
fn req_nfr_006_order_of_the_answers_of_a_resolution() {
    assert_covered(
        |second| {
            let go = button("go", json!([may(gain(3)), may(gain(5)), may(gain(10))]));
            let mut t = staged(2, vec![go]);
            at_the_last_offer(&mut t, &[yes_or_no(second), yes_or_no(!second)]);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: a mode chosen earlier in the resolution.
#[test]
fn req_nfr_006_mode_chosen_in_the_same_resolution() {
    assert_covered(
        |second| {
            let choice = either(json!([gain(1)]), json!([gain(5)]));
            let mut t = staged(2, vec![button("go", json!([choice, may(gain(10))]))]);
            at_the_last_offer(&mut t, &[mode(second)]);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the first player to answer in the resolution was another one.
#[test]
fn req_nfr_006_answer_of_another_player_in_the_same_resolution() {
    assert_covered(
        |second| {
            let them = json!({"ref": "EACH_OPPONENT"});
            let offer = json!({"op": "MAY", "player": them, "body": [gain(3)]});
            let mut t = staged(2, vec![button("go", json!([offer, may(gain(10))]))]);
            at_the_last_offer(&mut t, &[yes_or_no(second)]);
            assert_eq!(t.request().chooser, P1);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the mode of a trigger, while its target is still to be chosen.
#[test]
fn req_nfr_006_mode_of_a_trigger_whose_target_is_asked() {
    assert_covered(
        |second| {
            let mut w = triggered("w", on_event("LIFE_LOST", you()), json!([]));
            w["modes"] = modes(json!([gain_by(aimed(), 1)]), json!([gain_by(aimed(), 5)]));
            w["targets"] = one_target(a_player());
            let mut t = staged(2, vec![w, button("ping", json!([lose_by(you(), 1)]))]);
            open_action(&mut t, "ping");
            answer_next(&mut t, mode(second));
            assert!(matches!(
                t.request().payload,
                ChoicePayload::ChooseTargets { .. }
            ));
            t
        },
        rest,
    );
}

// ---------------------------------------------------------------------------------------------
// Answers of a cast or an activation.

fn heal(id: &str, n: i64) -> CardDefinitionDSL {
    let targets = one_target(a_player());
    sorcery(id, targets, json!([gain_by(aimed(), n)]), &[])
}
fn hand_with(cards: Vec<CardDefinitionDSL>) -> Table {
    let cards: Vec<_> = cards.into_iter().map(|c| (c, 6)).collect();
    Table::new(&cards, 2, 5)
}
fn at_the_targets(t: &mut Table) {
    until_fits(t, &at_player(P1));
    assert_eq!(lives(t), [20, 20]);
}

/// REQ-NFR-006, REQ-CORE-006: the action that opened the cast.
#[test]
fn req_nfr_006_card_whose_target_is_asked() {
    assert_covered(
        |second| {
            let mut t = hand_with(vec![heal("test.small", 1), heal("test.large", 5)]);
            open_action(&mut t, if second { "test.large" } else { "test.small" });
            at_the_targets(&mut t);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the action that opened an activation, with the same source.
#[test]
fn req_nfr_006_ability_whose_target_is_asked() {
    assert_covered(
        |second| {
            let heal = |id, n| aimed_button(id, a_player(), json!([gain_by(aimed(), n)]));
            let mut t = staged(2, vec![heal("small", 1), heal("large", 5)]);
            open_action(&mut t, if second { "large" } else { "small" });
            at_the_targets(&mut t);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the mode of a spell whose target is asked.
#[test]
fn req_nfr_006_mode_of_a_spell_whose_target_is_asked() {
    assert_covered(
        |second| {
            let modes = modes(json!([gain_by(aimed(), 1)]), json!([gain_by(aimed(), 5)]));
            let spell = json!([{"kind": "SPELL", "abilityId": "run", "effect": [],
                "modes": modes, "targets": one_target(a_player())}]);
            let mut t = hand_with(vec![card("test.modal", "Sorcery", &[], "{0}", spell)]);
            open_action(&mut t, "test.modal");
            answer_next(&mut t, mode(second));
            at_the_targets(&mut t);
            t
        },
        rest,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the optional cost of a spell whose target is asked.
#[test]
fn req_nfr_006_additional_cost_of_a_spell_whose_target_is_asked() {
    assert_covered(
        |second| {
            let kicker = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "KICKER",
                "params": {"cost": [{"cost": "PAY_LIFE", "amount": lit(2)}]}});
            let targets = one_target(a_player());
            let effect = json!([gain_by(aimed(), 1)]);
            let spell = sorcery("test.kicked", targets, effect, &[kicker]);
            let mut t = hand_with(vec![spell]);
            open_action(&mut t, "test.kicked");
            let costs = R::ConfigureCosts {
                alternative: None,
                additional: if second { vec![0] } else { vec![] },
                x: None,
                symbol_options: vec![],
                harmonize: None,
            };
            answer_next(&mut t, costs);
            at_the_targets(&mut t);
            t
        },
        rest,
    );
}

/// The payment of a spell with the given target is open; an untapped land can pay for it. Also the
/// checkpoint from before the cast.
fn at_the_payment(target: PlayerId) -> (Table, String) {
    let mut paid = heal("test.paid", 3);
    paid.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{G}").unwrap());
    let mut t = hand_with(vec![paid.seal().unwrap(), def(LAND_GREEN)]);
    open_action(&mut t, "test.mana_land_green");
    until_priority(&mut t);
    let before = t.checkpoint();
    open_action(&mut t, "test.paid");
    answer_next(&mut t, at_player(target));
    for _ in 0..5 {
        if matches!(t.request().payload, ChoicePayload::PayManaAndCosts { .. }) {
            break;
        }
        t.step();
    }
    assert!(matches!(
        t.request().payload,
        ChoicePayload::PayManaAndCosts { .. }
    ));
    (t, before)
}

/// REQ-NFR-006, REQ-CORE-006: the target of a spell whose payment is asked.
#[test]
fn req_nfr_006_target_of_a_spell_whose_payment_is_asked() {
    assert_covered(
        |second| at_the_payment(if second { P2 } else { P1 }).0,
        |t| {
            while let ChoicePayload::PayManaAndCosts {
                auto_pay,
                mana_abilities,
                ..
            } = t.request().payload
            {
                let mana_abilities = if auto_pay { vec![] } else { mana_abilities };
                t.answer(R::PayCosts {
                    auto_pay,
                    methods: vec![],
                    mana_abilities,
                });
            }
            rest(t)
        },
    );
}

// ---------------------------------------------------------------------------------------------
// A longer line.

const EDITED_LIFE: i64 = 33;

fn edit(settle: bool) -> SandboxRequest {
    SandboxRequest {
        command: SandboxCommand::MutatePlayer {
            player: P2,
            mutations: vec![PlayerMutation::SetLife(EDITED_LIFE)],
        },
        run_sba_and_triggers_after: settle,
    }
}

/// A line with modal and delayed triggers, offers, waiting triggers, targets and turns.
fn line_parts() -> (Vec<Value>, Vec<CardDefinitionDSL>) {
    let mut modal = triggered("t", on_event("LIFE_LOST", you()), json!([]));
    modal["modes"] = modes(json!([gain(1)]), json!([gain(5)]));
    let later = delayed(at_end(), json!([gain(1)]));
    let creature = card("test.beast", "Creature", &[], "{0}", json!([]));
    (
        vec![
            modal,
            triggered("end", at_end(), json!([may(gain(2))])),
            button(
                "go",
                json!([may(gain(3)), lose_by(you(), 1), later, may(gain(10))]),
            ),
            aimed_button("heal", a_player(), json!([gain_by(aimed(), 3)])),
            button("extra", json!([turn("extra_turn", json!({}))])),
        ],
        vec![creature, heal("test.heal", 1)],
    )
}
fn line_table() -> Table {
    let (abilities, others) = line_parts();
    staged_with(2, abilities, others)
}
/// What to open in the main phases of player 1, one after the other.
const LINE: [&str; 6] = ["test.beast", "go", "test.heal", "extra", "heal", "go"];

/// The next answer: opens the next action of the line, takes every other offer, passes.
fn line_answer(t: &Table, next: &mut usize, asked: usize) -> R {
    let q = t.request();
    if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
        && q.chooser == P1
        && t.stack_len() == 0
        && let Some(name) = LINE.get(*next)
        && let Some(action) = actions.iter().find(|a| match a {
            R::InitiateCast { object, .. } => name_of(t, *object) == *name,
            R::Activate { ability_id, .. } => ability_id == name,
            _ => false,
        })
    {
        *next += 1;
        return action.clone();
    }
    if q.validate(&R::Yes).is_ok() {
        return yes_or_no(asked.is_multiple_of(2));
    }
    if let ChoicePayload::DeclareAttackers { .. } | ChoicePayload::PriorityAction { .. } =
        &q.payload
    {
        return scripted_answer(&q);
    }
    if q.validate(&mode(true)).is_ok() {
        return mode(asked.is_multiple_of(2));
    }
    if q.validate(&at_player(P2)).is_ok() {
        return at_player(P2);
    }
    scripted_answer(&q)
}

/// Plays the line. With `edited`, a sandbox command edits the match and its copies at an offer in
/// the middle of a resolution, with the given settling.
fn play_the_line(edited: Option<bool>) {
    let mut t = line_table();
    let own = t.session;
    let copies = [t.restored(), plain_fork(&mut t)];
    let (mut next, mut nested, mut done, mut just_edited) = (0, 0, false, false);
    let mut seen = std::collections::BTreeSet::new();
    for asked in 0..45 {
        let here = t.checkpoint();
        let q = t.request();
        // A new copy of a long match takes a while, so only some of the nested questions get one.
        let fresh = if !just_edited && (has_priority(&t) || nested % 2 == 1) {
            vec![]
        } else {
            vec![t.restored(), plain_fork(&mut t)]
        };
        for s in copies.iter().chain(&fresh) {
            assert_eq!(checkpoint_of(&t, *s), here, "decision {asked}: {q:?}");
            assert_eq!(pending(&t.engine, *s).unwrap().payload, q.payload);
        }
        seen.insert(here);
        just_edited = false;
        let a = line_answer(&t, &mut next, asked);
        nested += usize::from(!has_priority(&t) && t.stack_len() > 0);
        for s in [own, copies[0], copies[1]] {
            within(&mut t, s, |t| t.answer(a.clone()));
        }
        if let Some(settle) = edited
            && !done
            && next >= 2
            && t.stack_len() > 0
            && !has_priority(&t)
            && t.request().validate(&R::Yes).is_ok()
            && nested > 0
        {
            for s in [own, copies[0], copies[1]] {
                t.engine.execute_sandbox_command(s, &edit(settle)).unwrap();
            }
            assert_eq!(t.life(2), EDITED_LIFE);
            assert!(!has_priority(&t), "the nested question is still open");
            (done, just_edited) = (true, true);
        }
    }
    assert_eq!(next, LINE.len(), "the whole line was played");
    assert!(nested >= 5, "{nested} nested questions");
    assert_eq!(done, edited.is_some());
    assert!(seen.len() > 20, "{} checkpoints", seen.len());

    // The log verifies the checkpoints and leads to the last one.
    let log = t.engine.export_replay_log(own).expect("the log");
    let (abilities, mut cards) = line_parts();
    cards.push(console(abilities));
    let mut engine = t.engine;
    let r = engine
        .load_replay_log(&log, &cards, None)
        .expect("it loads");
    assert!(r.drift.is_empty(), "{:?}", r.drift);
    let again = r.session.expect("a session");
    assert_eq!(
        engine.replay_checkpoint(again).unwrap(),
        engine.replay_checkpoint(own).unwrap()
    );
}

/// REQ-API-005, REQ-NFR-006: the match, its save and its fork agree at every decision.
#[test]
fn req_api_005_copies_agree_at_every_decision() {
    play_the_line(None);
}

/// REQ-API-005, REQ-NFR-006: the same after a sandbox edit at a nested question.
#[test]
fn req_api_005_copies_agree_after_an_edit_at_a_nested_question() {
    play_the_line(Some(false));
}

/// REQ-API-005, REQ-NFR-006: the same when the edit also checks state-based actions.
#[test]
fn req_api_005_copies_agree_after_a_settled_edit_at_a_nested_question() {
    play_the_line(Some(true));
}

/// REQ-NFR-006, REQ-API-005: two matches that got the same edit at the second question still
/// differ in the answer before it.
#[test]
fn req_nfr_006_earlier_answer_before_an_edit() {
    for settle in [false, true] {
        assert_covered(
            |second| {
                let mut t = staged(2, vec![button("go", json!([may(gain(3)), may(gain(10))]))]);
                at_the_last_offer(&mut t, &[yes_or_no(second)]);
                let s = t.session;
                t.engine.execute_sandbox_command(s, &edit(settle)).unwrap();
                assert_eq!(t.life(2), EDITED_LIFE);
                t
            },
            rest,
        );
    }
}

/// REQ-NFR-006, REQ-CORE-006: once the action is over, how the same result was reached no longer
/// matters: a resolution without a question, and one whose offers were declined.
#[test]
fn req_nfr_006_equal_situations_have_equal_checkpoints() {
    let run = |answers: [bool; 2]| {
        let mut t = staged(2, vec![button("go", json!([may(gain(3)), may(gain(3))]))]);
        press(&mut t, "go", &answers.map(yes_or_no));
        assert_eq!(t.life(1), 23);
        t
    };
    let (a, b) = (run([true, false]), run([false, true]));
    assert_eq!(a.view()["zones"], b.view()["zones"]);
    assert_eq!(a.checkpoint(), b.checkpoint());
}

// ---------------------------------------------------------------------------------------------
// Refused answers.

/// REQ-API-005, REQ-NFR-006: a refused answer, one of another player, a stale one or a refused
/// proposal changes neither the checkpoint nor the save, at any decision of the line.
#[test]
fn req_api_005_a_refused_answer_leaves_the_checkpoint() {
    let mut t = line_table();
    let (mut next, mut refused) = (0, [0; 2]);
    let wrong = [
        R::PassPriority,
        R::Yes,
        R::No,
        mode(true),
        R::SelectModes { modes: vec![7] },
        R::OrderTriggers { order: vec![1, 1] },
        at_player(P1),
        at_player(PlayerId::new(9)),
        R::SelectTargets { targets: vec![] },
        R::SelectReplacement { index: 5 },
        R::CancelAndRollback,
        R::Accept,
        R::Shorten { at_index: 0 },
        R::SubmitBlockers { blocks: vec![] },
    ];
    for asked in 0..60 {
        let q = t.request();
        let s = t.session;
        let (checkpoint, save) = (t.checkpoint(), bytes(&t.engine, s));
        let nested = usize::from(!has_priority(&t));
        let kept = |t: &Table, what: &dyn std::fmt::Debug| {
            assert_eq!(t.checkpoint(), checkpoint, "{what:?} to {q:?}");
            assert_eq!(bytes(&t.engine, s), save, "{what:?} to {q:?}");
        };
        for a in wrong.iter().filter(|a| q.validate(a).is_err()) {
            respond(&mut t.engine, s, q.chooser, q.request_id, a.clone()).unwrap_err();
            kept(&t, a);
            refused[nested] += 1;
        }
        let a = line_answer(&t, &mut next, asked);
        let other = if q.chooser == P1 { P2 } else { P1 };
        respond(&mut t.engine, s, other, q.request_id, a.clone()).unwrap_err();
        kept(&t, &"another player");
        let late = fineprint_core::choice::RequestId::new(q.request_id.get() + 1);
        respond(&mut t.engine, s, q.chooser, late, a.clone()).unwrap_err();
        kept(&t, &"another request");
        t.engine
            .propose_shortcut(s, other, vec![(other, R::PassPriority)])
            .unwrap_err();
        kept(&t, &"a proposal");
        t.answer(a);
    }
    assert!(refused.iter().all(|&n| n > 50), "{refused:?}");
}

/// REQ-API-005, REQ-NFR-006: a payment that fails, and one that is called off, reverse the cast,
/// and the checkpoint is the one from before it.
#[test]
fn req_api_005_a_failed_payment_leads_back_to_the_checkpoint() {
    let nothing = R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities: vec![],
    };
    for answer in [nothing, R::CancelAndRollback] {
        let (mut t, before) = at_the_payment(P1);
        t.answer(answer);
        assert!(has_priority(&t));
        assert_eq!((t.stack_len(), lives(&t)), (0, vec![20, 20]));
        assert_eq!(t.checkpoint(), before);
    }
}
