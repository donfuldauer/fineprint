// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cost on a mode of a triggered ability is refused at registration and never gives its effect
//! for free in play; on a spell or an activated ability it is charged (REQ-ING-007, REQ-ING-008,
//! REQ-DSL-005, REQ-DSL-006, REQ-DSL-007, REQ-CAST-001, REQ-EVENT-002, REQ-NET-004,
//! REQ-CORE-004; issue #447; CR 601.2b, 602.2b, 603.3c, 603.3d, 700.2b, 700.2h). Black-box:
//! public engine API and DSL JSON only; synthetic cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::support::{CardOverride, Change};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::SupportStatus;
use std::collections::BTreeSet;
use support::*;

/// Ids that occur in a fault only when it names them.
const OWN: &str = "zq_own";
const INNER: &str = "zq_inner";
const DEAR: &str = "zq_dear";
const BEAR: &str = "test.bear";
const RITE: &str = "test.rite";

// ---------------------------------------------------------------------------------------------
// Modes and abilities.

fn pay_life(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": lit(n)})
}
fn sacrifice_itself() -> Value {
    json!({"cost": "SACRIFICE", "selector": itself(), "count": lit(1)})
}
fn free(id: &str, effect: Value) -> Value {
    json!({"id": id, "effect": [effect]})
}
fn costed(id: &str, cost: Value, effect: Value) -> Value {
    json!({"id": id, "cost": [cost], "effect": [effect]})
}
/// `ability` with these modes in place of its effect.
fn modal(mut ability: Value, min: u32, max: u32, modes: Value) -> Value {
    ability["effect"] = json!([]);
    ability["modes"] = json!({"min": min, "max": max, "modes": modes});
    ability
}
/// "When this enters, choose ..."
fn trig(id: &str, min: u32, max: u32, modes: Value) -> Value {
    let event = json!({"kind": "ENTERS", "subject": itself()});
    modal(triggered(id, event, json!([])), min, max, modes)
}
/// The modes of the issue: `a` costs 3 life and gains 5, `b` gains 7.
fn issue_modes() -> Value {
    json!([costed("a", pay_life(3), gain(5)), free("b", gain(7))])
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn grant(ability: &Value) -> Value {
    change(
        "6",
        creatures(),
        json!({"op": "ADD_ABILITY", "ability": ability}),
    )
}
fn static_grant(ability: &Value) -> Value {
    json!({"kind": "STATIC", "abilityId": OWN,
        "effects": [{"type": "CHAR", "layer": "6", "affected": creatures(),
            "modification": {"op": "ADD_ABILITY", "ability": ability}}]})
}
fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})
}
fn act(effect: Value) -> Value {
    activated(OWN, json!([mana("{0}")]), effect)
}
fn delayed(effect: &Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [effect],
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": of_type("Artifact")}}})
}
fn reflexive(effect: &Value) -> Value {
    json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain(1)], "effect": [effect]})
}

/// Every place of a triggered ability in a card: its label, the card's own ability and the id of
/// the triggered ability. `make` builds the triggered ability with a given id.
fn places(make: &dyn Fn(&str) -> Value) -> Vec<(&'static str, Value, &'static str)> {
    let inner = make(INNER);
    let given = grant(&inner);
    let several = change(
        "6",
        creatures(),
        json!({"op": "ADD_ABILITIES", "abilities": [inner]}),
    );
    let in_enters = triggered(
        OWN,
        json!({"kind": "ENTERS", "subject": itself()}),
        json!([given]),
    );
    vec![
        ("printed", make(OWN), OWN),
        ("granted by a static", static_grant(&inner), INNER),
        ("granted by a spell", spell(json!([given])), INNER),
        ("one of several granted", spell(json!([several])), INNER),
        ("granted by an activated", act(json!([given])), INNER),
        ("granted by a triggered", in_enters, INNER),
        ("delayed", act(json!([delayed(&given)])), INNER),
        ("reflexive", act(json!([reflexive(&given)])), INNER),
        (
            "reflexive action",
            act(json!([
                {"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [given], "effect": [gain(1)]}
            ])),
            INNER,
        ),
        (
            "keyword parameter",
            keyword(OWN, "BACKUP", json!({"n": 1, "ability": inner})),
            INNER,
        ),
        (
            "then not taken",
            spell(json!([{"op": "IF", "cond": always(false), "then": [given]}])),
            INNER,
        ),
        (
            "else not taken",
            spell(json!([
                {"op": "IF", "cond": always(true), "then": [gain(1)], "else": [given]}
            ])),
            INNER,
        ),
    ]
}
/// A card with these abilities, the first of which decides its card type.
fn built(abilities: Value) -> CardDefinitionDSL {
    let kind = match abilities[0]["kind"].as_str() {
        Some("SPELL") => "Sorcery",
        Some("KEYWORD") => "Creature",
        _ => "Artifact",
    };
    card(THING, kind, &[], "{0}", abilities)
}

// ---------------------------------------------------------------------------------------------
// Registration.

fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, faults) = register(std::slice::from_ref(d));
    let status = engine.card_definition(&d.card_def_id).unwrap();
    (status.support_status, faults)
}
#[track_caller]
fn accepted(d: &CardDefinitionDSL) {
    assert_eq!(judged(d), (SupportStatus::AutoParsed, vec![]));
}
/// UNSUPPORTED, with one fault that contains every one of `parts`.
#[track_caller]
fn refused(d: &CardDefinitionDSL, parts: &[&str]) {
    let (status, faults) = judged(d);
    assert_eq!(status, SupportStatus::Unsupported, "{faults:?}");
    assert!(
        faults.iter().any(|f| parts.iter().all(|p| f.contains(p))),
        "wanted {parts:?} in {faults:?}"
    );
}
/// `old` is accepted; `new` is refused as its override, and nothing changes.
#[track_caller]
fn override_refused(old: &CardDefinitionDSL, new: &CardDefinitionDSL) {
    accepted(old);
    let (mut engine, _) = register(std::slice::from_ref(old));
    let before = engine.card_definition(&old.card_def_id).cloned().unwrap();
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: old.card_def_id.clone(),
        rules_text_hash: old.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::Definition(Box::new(new.clone())),
        tests: vec![],
    }]);
    assert!(report.accepted.is_empty(), "{:?}", report.accepted);
    assert_eq!(report.rejected.len(), 1, "{:?}", report.rejected);
    assert_eq!(engine.card_definition(&old.card_def_id), Some(&before));
}
/// The modes without their costs.
fn without_costs(modes: &Value) -> Value {
    let mut modes = modes.clone();
    for m in modes.as_array_mut().unwrap() {
        m.as_object_mut().unwrap().remove("cost");
    }
    modes
}
/// In every place: with the costs refused, also as an override, and without them accepted.
fn check_places(min: u32, max: u32, modes: &Value, dear: &[&'static str]) {
    let plain = without_costs(modes);
    let good = places(&|id| trig(id, min, max, plain.clone()));
    let bad = places(&|id| trig(id, min, max, modes.clone()));
    let cases = good.into_iter().zip(bad);
    each_case(
        cases.map(|((label, good, _), (_, bad, id))| (label.to_owned(), (good, bad, id))),
        |(good, bad, id)| {
            let (good, bad) = (built(json!([good])), built(json!([bad])));
            for mode in dear {
                refused(&bad, &[OWN, id, mode, "cost"]);
            }
            override_refused(&good, &bad);
        },
    );
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-006 (CR 603.3d, 700.2h): a cost on the first mode is
/// refused in every place; without it the same card is accepted.
#[test]
fn req_ing_008_costed_mode_of_a_trigger_is_refused_in_every_place() {
    let modes = json!([costed(DEAR, pay_life(3), gain(5)), free("zq_free", gain(7))]);
    check_places(1, 1, &modes, &[DEAR]);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-006 (CR 603.3d, 700.2h): a cost on a later mode only.
#[test]
fn req_ing_008_costed_later_mode_of_a_trigger_is_refused_in_every_place() {
    let dear = costed(DEAR, pay_life(3), gain(5));
    let second = json!([free("zq_free", gain(7)), dear]);
    check_places(1, 1, &second, &[DEAR]);
    let middle = json!([free("zq_free", gain(7)), dear, free("zq_other", gain(9))]);
    check_places(2, 3, &middle, &[DEAR]);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-006 (CR 603.3d, 700.2h): every kind of cost, a cost of
/// nothing and several costs; and a card whose only mode has the cost.
#[test]
fn req_ing_008_every_cost_kind_is_refused() {
    let costs = [
        json!([pay_life(3)]),
        json!([pay_life(0)]),
        json!([mana("{2}")]),
        json!([mana("{0}")]),
        json!([sacrifice_itself()]),
        json!([tap()]),
        json!([mana("{1}"), pay_life(1)]),
    ];
    let cases = costs.map(|c| (c.to_string(), c));
    each_case(cases, |cost| {
        let dear = json!({"id": DEAR, "cost": cost, "effect": [gain(5)]});
        for modes in [
            json!([dear]),
            json!([dear, free("zq_free", gain(7))]),
            json!([free("zq_free", gain(7)), dear]),
        ] {
            let bad = built(json!([trig(OWN, 1, 1, modes.clone())]));
            refused(&bad, &[OWN, DEAR, "cost"]);
            let good = built(json!([trig(OWN, 1, 1, without_costs(&modes))]));
            override_refused(&good, &bad);
        }
    });
}

/// REQ-ING-007, REQ-ING-008 (CR 603.3d): the kind of trigger makes no difference, and neither
/// does a harmless ability before the faulty one.
#[test]
fn req_ing_008_every_trigger_kind_is_refused() {
    let triggers = [
        json!({"mode": "STATE", "state": while_artifact()}),
        json!({"mode": "PHASE_STEP", "step": "UPKEEP", "whose": you()}),
        json!({"mode": "EVENT", "event": {"kind": "CAST", "subject": anything()}}),
    ];
    let cases = triggers.map(|t| (t.to_string(), t));
    each_case(cases, |trigger| {
        let make = |modes: Value| {
            let mut t = trig(OWN, 1, 1, modes);
            t["trigger"] = trigger.clone();
            let mut first = act(json!([gain(1)]));
            first["abilityId"] = json!("zq_first");
            built(json!([first, t]))
        };
        let modes = json!([costed(DEAR, pay_life(3), gain(5)), free("zq_free", gain(7))]);
        let good = make(without_costs(&modes));
        let bad = make(modes);
        refused(&bad, &[OWN, DEAR, "cost"]);
        override_refused(&good, &bad);
    });
}
/// "You control an artifact."
fn while_artifact() -> Value {
    json!({"pred": "CONTROLS", "player": you(), "selector": of_type("Artifact")})
}

/// REQ-ING-008, REQ-DSL-005, REQ-DSL-007 (CR 700.2h, 602.2b): costed modes of spells and of
/// activated abilities stay accepted, also when an effect grants the activated ability.
#[test]
fn req_ing_008_costed_modes_of_spells_and_activated_abilities_are_accepted() {
    let on_spell = modal(spell(json!([])), 1, 1, issue_modes());
    let on_act = modal(act(json!([])), 1, 1, issue_modes());
    let mut inner = on_act.clone();
    inner["abilityId"] = json!(INNER);
    let cases = [
        ("spell", json!([on_spell])),
        ("activated", json!([on_act])),
        ("granted activated", json!([static_grant(&inner)])),
        (
            "activated granted by a spell",
            json!([spell(json!([grant(&inner)]))]),
        ),
        (
            "activated in a keyword parameter",
            json!([keyword(OWN, "BACKUP", json!({"n": 1, "ability": inner}))]),
        ),
        // A trigger beside the costed activated modes, or one that grants them, is no fault.
        (
            "beside a modal trigger",
            json!([on_act, trig(INNER, 1, 1, without_costs(&issue_modes()))]),
        ),
        (
            "granted by a trigger",
            json!([triggered(
                OWN,
                json!({"kind": "ENTERS", "subject": itself()}),
                json!([grant(&inner)])
            )]),
        ),
    ];
    each_case(cases.map(|(n, a)| (n.to_owned(), a)), |abilities| {
        accepted(&built(abilities));
    });
}

/// REQ-ING-008, REQ-DSL-006 (CR 603.3c): CHOOSE_MODE within a triggered ability, a modal
/// trigger without costs, and an event matcher of kind TRIGGERED beside costed modes.
#[test]
fn req_ing_008_near_misses_are_accepted() {
    let choose = json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
        "modes": without_costs(&issue_modes())});
    accepted(&built(json!([triggered(
        OWN,
        json!({"kind": "ENTERS", "subject": itself()}),
        json!([choose])
    )])));
    let plain = trig(OWN, 1, 1, without_costs(&issue_modes()));
    accepted(&built(json!([plain])));
    let on_trigger = triggered(
        INNER,
        json!({"kind": "TRIGGERED", "subject": anything()}),
        json!([gain(1)]),
    );
    let on_act = modal(act(json!([])), 1, 1, issue_modes());
    accepted(&built(json!([on_act, on_trigger.clone()])));
    let mut from_grave = on_trigger;
    from_grave["functionsIn"] = json!(["GRAVEYARD"]);
    let on_spell = modal(spell(json!([])), 1, 1, issue_modes());
    accepted(&built(json!([on_spell, from_grave])));
}

/// REQ-DSL-005, REQ-DSL-006: the delayed and the reflexive instruction have no modes at all.
#[test]
fn req_dsl_006_delayed_and_reflexive_instructions_have_no_modes() {
    let read = |i: &Value| serde_json::from_value::<AbilityAST>(act(json!([i])));
    for i in [delayed(&gain(1)), reflexive(&gain(1))] {
        read(&i).expect("the control is read");
        for modes in [issue_modes(), without_costs(&issue_modes())] {
            let mut with = i.clone();
            with["modes"] = json!({"min": 1, "max": 1, "modes": modes});
            assert!(read(&with).is_err(), "{with}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Play under Warn.

/// What happened between the cast of a card and the empty stack after it.
#[derive(Debug, Default)]
struct Seen {
    /// The labels and costs of each mode question.
    modes: Vec<(Vec<String>, Vec<String>)>,
    /// Every other question.
    others: Vec<PendingChoiceRequest>,
    /// Player 1's life at every step.
    lives: Vec<i64>,
    /// The most objects on the stack at a priority after the card itself has entered.
    stacked: usize,
}
/// Casts `id` and answers until the stack is empty; every mode question gets the first `max`
/// labels after `skip` of them.
#[track_caller]
fn run(l: &mut Live, id: &str, skip: usize) -> Seen {
    let it = in_hand(&mut l.t, id);
    l.take(it);
    watch(l, id, skip)
}
#[track_caller]
fn watch(l: &mut Live, id: &str, skip: usize) -> Seen {
    let mut seen = Seen::default();
    let before = l.t.count("battlefield", id);
    for _ in 0..200 {
        seen.lives.push(l.t.life(1));
        let q = l.t.request();
        if has_priority(&l.t) {
            let n = stack(&l.t);
            if n == 0 {
                return seen;
            }
            if l.t.count("battlefield", id) > before {
                seen.stacked = seen.stacked.max(n);
            }
            l.advance();
        } else if let ChoicePayload::ChooseModes {
            labels, mode_costs, ..
        } = &q.payload
        {
            seen.modes.push((labels.clone(), mode_costs.clone()));
            let last = u32::try_from(labels.len()).unwrap();
            let first = u32::try_from(skip).unwrap();
            let wanted = u32::try_from(q.max).unwrap();
            let modes = (first..last.min(first + wanted)).collect();
            l.send(R::SelectModes { modes });
        } else {
            seen.others.push(q);
            l.advance();
        }
    }
    panic!("the match does not go on: {seen:?}");
}
fn labels(names: &[&str]) -> (Vec<String>, Vec<String>) {
    (names.iter().map(|n| (*n).to_owned()).collect(), vec![])
}
/// If a mode question came at all, it was one, and it offered exactly these, without costs.
#[track_caller]
fn offered_only(seen: &Seen, names: &[&str]) {
    assert!(seen.modes.len() <= 1, "{seen:?}");
    for asked in &seen.modes {
        assert_eq!(asked, &labels(names), "{seen:?}");
    }
}
#[track_caller]
fn errors(l: &Live, n: usize) {
    assert_eq!(l.counted(), (n, 0), "{:?}", l.faults);
    assert_eq!(stack(&l.t), 0);
}
/// Nothing of the ability happened, except its one error for each of `n` placements.
#[track_caller]
fn nothing(l: &Live, seen: &Seen, n: usize) {
    assert!(seen.modes.is_empty(), "{seen:?}");
    assert!(seen.lives.iter().all(|x| *x == 20), "{seen:?}");
    assert_eq!(l.life(), (20, 20));
    assert_eq!(seen.stacked, 0, "the ability stays on the stack");
    errors(l, n);
}

/// REQ-EVENT-002, REQ-NET-004, REQ-CORE-004 (CR 603.3c, 700.2b): the issue. Mode `a` can't be
/// chosen, mode `b` can, and the placement has one error, wherever the costed mode is printed.
#[test]
fn req_event_002_costed_mode_cannot_be_chosen() {
    let mut turned = issue_modes();
    turned.as_array_mut().unwrap().reverse();
    let cases = [("first", issue_modes()), ("last", turned)];
    each_case(cases.map(|(n, m)| (n.to_owned(), m)), |modes| {
        let mut l = open(&[thing(json!([trig(OWN, 1, 1, modes)]))]);
        let seen = run(&mut l, THING, 0);
        offered_only(&seen, &["b"]);
        assert!(seen.lives.iter().all(|x| [20, 27].contains(x)), "{seen:?}");
        assert_eq!(l.life(), (27, 20));
        assert_eq!(l.t.count("battlefield", THING), 1);
        errors(&l, 1);
        l.goes_on();
    });
}

/// REQ-EVENT-002, REQ-CORE-004 (CR 603.3c): the index of the costed mode is no answer either,
/// and the refusal changes nothing.
#[test]
fn req_event_002_costed_mode_is_refused_as_an_answer() {
    let modes = json!([
        costed("a", pay_life(3), gain(5)),
        free("b", gain(7)),
        free("c", gain(11))
    ]);
    let mut l = open(&[thing(json!([trig(OWN, 1, 1, modes)]))]);
    let it = in_hand(&mut l.t, THING);
    l.take(it);
    for _ in 0..20 {
        if l.t.request().choice_type == ChoiceType::ChooseModes {
            break;
        }
        l.advance();
    }
    let ChoicePayload::ChooseModes {
        labels: shown,
        mode_costs,
        ..
    } = l.t.request().payload
    else {
        panic!("no mode question: {:?}", l.t.request())
    };
    assert_eq!((shown, mode_costs), labels(&["b", "c"]));
    l.refused(&R::SelectModes { modes: vec![2] });
    l.refused(&R::SelectModes { modes: vec![0, 1] });
    l.send(R::SelectModes { modes: vec![1] });
    l.resolve();
    assert_eq!(l.life(), (31, 20));
    errors(&l, 1);
    l.goes_on();
}

/// REQ-EVENT-002, REQ-NET-004 (CR 603.3c, 700.2b): too few modes are left, so the ability is
/// removed: no question, no effect, one error, and the match goes on.
#[test]
fn req_event_002_too_few_modes_left_removes_the_ability() {
    let dear = |id: &str| costed(id, pay_life(3), gain(5));
    let cases = [
        ("one costed", 1, 1, json!([dear("a")])),
        ("two costed", 1, 2, json!([dear("a"), dear("b")])),
        ("two wanted", 2, 2, issue_modes()),
        (
            "two wanted of three",
            2,
            3,
            json!([dear("a"), free("b", gain(7)), dear("c")]),
        ),
        ("none wanted, only costed", 0, 1, json!([dear("a")])),
    ];
    each_case(
        cases.map(|(n, min, max, m)| (n.to_owned(), (min, max, m))),
        |(min, max, modes)| {
            let mut l = open(&[thing(json!([trig(OWN, min, max, modes)]))]);
            let seen = run(&mut l, THING, 0);
            nothing(&l, &seen, 1);
            assert_eq!(l.t.count("battlefield", THING), 1);
            l.goes_on();
        },
    );
}

/// REQ-EVENT-002, REQ-DSL-006 (CR 603.3c, 603.3d): no other cost is paid, or skipped for free.
#[test]
fn req_event_002_no_cost_kind_gives_the_effect_for_free() {
    let costs = [
        ("sacrifice itself", sacrifice_itself()),
        ("nine mana", mana("{9}")),
        ("no mana", mana("{0}")),
        ("tap", tap()),
    ];
    let mut cases = vec![];
    for (name, cost) in costs {
        for alone in [true, false] {
            cases.push((format!("{name}, alone: {alone}"), (cost.clone(), alone)));
        }
    }
    each_case(cases, |(cost, alone)| {
        let mut modes = vec![costed("a", cost, gain(5))];
        if !alone {
            modes.push(free("b", gain(7)));
        }
        let mut l = open(&[thing(json!([trig(OWN, 1, 1, json!(modes))]))]);
        let seen = run(&mut l, THING, 0);
        if alone {
            nothing(&l, &seen, 1);
        } else {
            offered_only(&seen, &["b"]);
            assert_eq!(l.life(), (27, 20));
            errors(&l, 1);
        }
        assert_eq!(l.permanent(THING)["status"]["tapped"], json!(false));
        l.goes_on();
    });
}

/// REQ-EVENT-002 (CR 603.3c, 700.2b): two cost-free modes are enough for "choose two"; both are
/// offered under their own names and happen, wherever the costed mode is printed.
#[test]
fn req_event_002_enough_modes_left_all_happen() {
    let cases = [0, 1, 2].map(|at| (format!("costed at {at}"), at));
    each_case(cases, |at| {
        for max in [2, 3] {
            let mut modes = vec![free("b", gain(7)), free("c", gain(11))];
            modes.insert(at, costed("a", pay_life(3), gain(5)));
            let mut l = open(&[thing(json!([trig(OWN, 2, max, json!(modes))]))]);
            let seen = run(&mut l, THING, 0);
            offered_only(&seen, &["b", "c"]);
            assert_eq!(l.life(), (38, 20), "{seen:?}");
            errors(&l, 1);
            l.goes_on();
        }
    });
}

/// REQ-EVENT-002, REQ-NET-004 (CR 603.3c, 603.3d): a placement that asks for a mode and a
/// target has one error; a second placement has another one.
#[test]
fn req_net_004_one_error_for_each_placement() {
    let mut aimed = free("b", destroy_target());
    aimed["targets"] = json!([target(0, creatures())]);
    aimed["effect"] = json!([destroy_target(), gain(7)]);
    let modes = json!([
        costed("a", pay_life(3), gain(5)),
        aimed,
        free("c", gain(11))
    ]);
    let cards = [
        thing(json!([trig(OWN, 1, 1, modes)])),
        bear(BEAR, json!([])),
    ];
    let mut l = open(&cards);
    for _ in 0..3 {
        field(&mut l.t, BEAR);
    }
    for n in 1..=2 {
        let seen = run(&mut l, THING, 0);
        assert_eq!(seen.modes, [labels(&["b", "c"])], "{seen:?}");
        let aims = seen.others.iter();
        let aims = aims.filter(|q| q.choice_type == ChoiceType::ChooseTargets);
        assert_eq!(aims.count(), 1, "{seen:?}");
        assert_eq!(l.t.count("battlefield", BEAR), 3 - n);
        assert_eq!(l.life(), (20 + 7 * i64::try_from(n).unwrap(), 20));
        errors(&l, n);
    }
    // The other mode asks for no target.
    let seen = run(&mut l, THING, 1);
    assert!(
        seen.others
            .iter()
            .all(|q| q.choice_type != ChoiceType::ChooseTargets)
    );
    assert_eq!(l.life(), (45, 20));
    errors(&l, 3);
    l.goes_on();
}

/// REQ-EVENT-002, REQ-NET-004 (CR 603.3c): a removed ability has an error at every placement.
#[test]
fn req_net_004_a_removed_ability_is_reported_at_each_placement() {
    let modes = json!([costed("a", pay_life(3), gain(5))]);
    let mut l = open(&[thing(json!([trig(OWN, 1, 1, modes)]))]);
    for n in 1..=2 {
        let seen = run(&mut l, THING, 0);
        nothing(&l, &seen, n);
    }
    l.goes_on();
}

/// REQ-EVENT-002, REQ-DSL-006 (CR 603.3c, 700.2b): the same for a trigger that a static ability,
/// a spell or a delayed trigger grants to a creature, which then enters.
#[test]
fn req_event_002_granted_costed_mode_cannot_be_chosen() {
    let mut cases = vec![];
    for how in ["static", "spell", "delayed"] {
        for left in [true, false] {
            cases.push((format!("{how}, a mode is left: {left}"), (how, left)));
        }
    }
    each_case(cases, |(how, left)| {
        let modes = if left {
            issue_modes()
        } else {
            json!([costed("a", pay_life(3), gain(5))])
        };
        // The static grants it to the entering creature itself; the resolved effects grant it to
        // the host, which sees the other creature enter.
        let subject = if how == "static" {
            itself()
        } else {
            creatures()
        };
        let event = json!({"kind": "ENTERS", "subject": subject});
        let inner = modal(triggered(INNER, event, json!([])), 1, 1, modes);
        let source = match how {
            "static" => thing(json!([static_grant(&inner)])),
            "spell" => ritual(RITE, json!([grant(&inner)])),
            _ => ritual(RITE, json!([delayed(&grant(&inner))])),
        };
        let cards = [
            source,
            bear(BEAR, json!([])),
            bear("test.host", json!([])),
            card("test.lamp", "Artifact", &[], "{0}", json!([])),
        ];
        let mut l = open(&cards);
        if how == "static" {
            l.play(THING);
        } else {
            l.play("test.host");
            l.play(RITE);
            if how == "delayed" {
                l.play("test.lamp");
            }
        }
        errors(&l, 0);
        let seen = run(&mut l, BEAR, 0);
        if left {
            offered_only(&seen, &["b"]);
            assert!(seen.lives.iter().all(|x| [20, 27].contains(x)), "{seen:?}");
            assert_eq!(l.life(), (27, 20));
            errors(&l, 1);
        } else {
            nothing(&l, &seen, 1);
        }
        l.goes_on();
    });
}

/// A state trigger with these modes, on an artifact, while its controller has an artifact.
fn state_trigger(modes: Value) -> CardDefinitionDSL {
    let mut a = trig(OWN, 1, 1, modes);
    a["trigger"] = json!({"mode": "STATE", "state": while_artifact()});
    thing(json!([a]))
}
/// Casts the card and passes 30 times at most. Gives whether the game ended, and how.
fn passes(l: &mut Live) -> Option<String> {
    let it = in_hand(&mut l.t, THING);
    l.take(it);
    for _ in 0..30 {
        let a = if has_priority(&l.t) {
            R::PassPriority
        } else {
            reply(&l.t.request(), true)
        };
        if let Some(over) = l.send(a).game_over {
            return Some(format!("{over:?}"));
        }
    }
    None
}

/// The match goes on after `card` is cast: its state trigger is reported once and does nothing, the
/// next player gets priority, and the game reaches the next turn.
#[track_caller]
fn used_up_once(card: CardDefinitionDSL) {
    let mut l = open(&[card]);
    let it = in_hand(&mut l.t, THING);
    l.take(it);
    let mut asked = BTreeSet::new();
    for _ in 0..12 {
        let q = l.t.request();
        if has_priority(&l.t) {
            asked.insert(q.chooser);
        }
        let a = if has_priority(&l.t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        let over = l.send(a).game_over;
        assert!(over.is_none(), "the match ended: {over:?}");
    }
    assert_eq!(asked.len(), 2, "both players get priority");
    assert_eq!(l.life(), (20, 20));
    errors(&l, 1);
    l.goes_on();
    assert_eq!(l.life(), (20, 20));
    errors(&l, 1);
}

/// REQ-EVENT-002, REQ-LOOP-001, REQ-NET-004 (CR 603.3c, 603.8, 104.4b): a state trigger that loses
/// its only mode for its cost is used up. It gives nothing and is reported once, nothing repeats,
/// and the match goes on.
#[test]
fn req_event_002_state_trigger_without_a_mode_does_not_stall() {
    used_up_once(state_trigger(json!([costed("a", pay_life(3), gain(5))])));
}

/// REQ-LOOP-001, REQ-EVENT-002 (CR 603.3c, 603.8, 104.4b, 733.4): an accepted state trigger whose
/// only mode has no legal target leaves the stack and triggers again at once, without end. That
/// is a mandatory loop, so the game is a draw.
#[test]
fn req_loop_001_state_trigger_without_a_target_is_a_draw() {
    let mut aimed = free("a", destroy_target());
    aimed["targets"] = json!([target(0, creatures())]);
    let card = state_trigger(json!([aimed]));
    accepted(&card);
    let mut l = open(&[card]);
    let end = passes(&mut l).expect("the match ends");
    assert!(end.contains("Draw"), "{end}");
    errors(&l, 0);
}

/// REQ-LOOP-001, REQ-EVENT-002, REQ-NET-004 (CR 601.2d, 603.3d, 603.8, 104.4b): the same for a state
/// trigger whose division can't give each target one, whether the slot can't be asked or the
/// division fails once the targets are chosen.
#[test]
fn req_loop_001_state_trigger_with_a_broken_division_is_used_up() {
    let divide = json!([{"op": "DEAL_DAMAGE", "source": itself(), "divided": true,
        "recipients": {"ref": "TARGET", "slot": 0}, "amount": lit(1)}]);
    let targets = json!([{"slot": 0, "min": 2, "max": 2, "selector": {"pred": "IS_PLAYER"}}]);
    let of_state = |effect: Value| {
        json!({"kind": "TRIGGERED", "abilityId": OWN, "effect": effect, "targets": targets,
            "trigger": {"mode": "STATE", "state": while_artifact()}})
    };
    used_up_once(thing(json!([of_state(divide.clone())])));
    let mut late = of_state(json!([]));
    late["modes"] = json!({"min": 1, "max": 1, "modes": [{"id": "m", "effect": divide}]});
    used_up_once(thing(json!([late])));
}

/// REQ-EVENT-002, REQ-NET-004 (CR 603.3c, 700.2b): a state trigger with a mode left uses it, with
/// one error for the placement. The mode ends the condition, so the match goes on.
#[test]
fn req_event_002_state_trigger_uses_the_mode_that_is_left() {
    let leave = json!({"id": "b", "effect":
        [gain(7), {"op": "DESTROY", "objects": of_type("Artifact")}]});
    let modes = json!([costed("a", pay_life(3), gain(5)), leave]);
    let mut l = open(&[state_trigger(modes)]);
    let seen = run(&mut l, THING, 0);
    offered_only(&seen, &["b"]);
    assert_eq!(l.life(), (27, 20));
    assert_eq!(l.t.count("graveyards", THING), 1);
    errors(&l, 1);
    l.goes_on();
}

// ---------------------------------------------------------------------------------------------
// Controls.

/// REQ-EVENT-002, REQ-DSL-006 (CR 603.3c): a modal trigger without costs offers every mode.
#[test]
fn req_event_002_trigger_without_costs_offers_every_mode() {
    for (skip, life) in [(0, 25), (1, 27)] {
        let plain = trig(OWN, 1, 1, without_costs(&issue_modes()));
        let mut l = open(&[thing(json!([plain]))]);
        let seen = run(&mut l, THING, skip);
        assert_eq!(seen.modes, [labels(&["a", "b"])]);
        assert_eq!(l.life(), (life, 20));
        errors(&l, 0);
    }
}

/// The costs of a mode question about the issue's modes: only `a` has one, of 3 life.
#[track_caller]
fn lists_the_cost(asked: &[(Vec<String>, Vec<String>)]) {
    let [(names, costs)] = asked else {
        panic!("{asked:?}")
    };
    assert_eq!(names, &["a", "b"]);
    assert_eq!(costs.len(), 2, "{costs:?}");
    assert!(costs[0].contains("PAY_LIFE"), "{costs:?}");
    assert_eq!(costs[1], "", "the other mode has none");
}

/// REQ-CAST-001, REQ-DSL-005 (CR 601.2b, 601.2f-h, 700.2h): a spell lists the cost of its mode
/// and charges it once, as it is cast.
#[test]
fn req_cast_001_spell_charges_the_cost_of_its_mode() {
    for (skip, cast, end) in [(0, 17, 22), (1, 20, 27)] {
        let c = built(json!([modal(spell(json!([])), 1, 1, issue_modes())]));
        accepted(&c);
        let mut l = open(&[c]);
        let seen = run(&mut l, THING, skip);
        lists_the_cost(&seen.modes);
        let mut steps = seen.lives.clone();
        steps.dedup();
        let mut want = vec![20, cast, end];
        want.dedup();
        assert_eq!(steps, want, "cast at 20, then {cast} on the stack");
        errors(&l, 0);
        l.goes_on();
    }
}

/// REQ-CAST-001, REQ-DSL-007 (CR 602.2b, 601.2b, 601.2f-h, 118.8a): the same for an activated
/// ability: the cost is paid at activation, with the ability still on the stack.
#[test]
fn req_dsl_007_activated_ability_charges_the_cost_of_its_mode() {
    for (skip, paid, end) in [(0, 17, 22), (1, 20, 27)] {
        let c = thing(json!([modal(act(json!([])), 1, 1, issue_modes())]));
        accepted(&c);
        let mut l = open(&[c]);
        let it = field(&mut l.t, THING);
        activate(&mut l.t, it, OWN);
        let seen = watch(&mut l, THING, skip);
        lists_the_cost(&seen.modes);
        let mut steps = seen.lives.clone();
        steps.dedup();
        let mut want = vec![20, paid, end];
        want.dedup();
        assert_eq!(steps, want);
        errors(&l, 0);
        l.goes_on();
    }
}
