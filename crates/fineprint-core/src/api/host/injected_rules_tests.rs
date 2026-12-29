// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-003. The players and references of a rule effect injected through the sandbox: they
//! are those of the same words in a resolved printed effect (CR 608.2h, 611.2c), or the command
//! is refused and changes nothing. Synthetic objects only (R5).
use super::super::test_support::{P1, P2};
use super::environment::context;
use super::host_tests::{with_choices, world};
use super::*;
use crate::interp::{EvalContext, InterpEnv, PlayerStat};
use crate::layers::{EffectOrigin, PlayerAffected, RuleEffect};
use crate::memory::ChoiceValue;
use crate::sandbox::{SandboxCommand, SandboxError};
use crate::sba::LOST_THE_GAME;
use fineprint_dsl::ability::RuleKind;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const P3: PlayerId = PlayerId::new(3);
const P4: PlayerId = PlayerId::new(4);
const MALFORMED: &str = "the `players` selector of the rule effect is malformed";
const NOBODY: &str = "the `players` selector of the rule effect names no player";

/// Four players on P2's turn. The permanent belongs to P1, is attached to P3 and remembers
/// players: P2 as `there`, one that the match doesn't have as `unknown`.
fn table() -> (World, ObjectId) {
    let (mut w, id) = world(1, 0);
    for _ in 0..2 {
        w.game.add_player(20).expect("player");
    }
    w.game.set_active_player(Some(P2)).expect("active");
    w.permanents
        .attach(id, AttachTarget::Player(P3))
        .expect("attaches");
    let memory = w.memories.get_mut_or_default(id);
    memory.set_choice("there", ChoiceValue::Player(P2));
    memory.set_choice("unknown", ChoiceValue::Player(PlayerId::new(9)));
    (w, id)
}

fn depart(w: &mut World, p: PlayerId) {
    w.game
        .player_mut(p)
        .expect("player")
        .set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
}

fn rule(kind: RuleKind, params: Value) -> Value {
    let mut node = json!({"type":"RULE","kind":kind});
    let members = node.as_object_mut().expect("object");
    members.extend(params.as_object().expect("params").clone());
    node
}

fn inject(
    w: &mut World,
    controller: PlayerId,
    source: Option<ObjectId>,
    node: &Value,
) -> Result<RuleEffect, SandboxError> {
    w.edit_components(&SandboxCommand::InjectContinuousEffect {
        node: node.clone(),
        controller,
        source,
    })?;
    let effects = w.play.injected_layers.rule_effects();
    Ok(effects.last().expect("registered").1.clone())
}

/// What an instruction with the same effect registers; `None` if it is left out.
fn printed(w: &World, ctx: &EvalContext, node: &Value) -> Option<RuleEffect> {
    let i = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"PERMANENT"},"effects":[node]}))
    .expect("instruction");
    with_choices(w.clone(), |w, c| {
        w.instruction(c, ctx, &i).expect("the match goes on");
        let mut effects = w.play.hooks.flow.post.rule_effects();
        effects.next().map(|(_, e)| e.clone())
    })
}

/// Everything that an injection writes: the state with its id and timestamp counters, and what
/// the host keeps.
fn everything(w: &World) -> (GameState, String) {
    (w.game.clone(), format!("{:?}", w.play))
}

/// The command is refused with exactly `why`, before anything is written.
fn refused(w: &mut World, controller: PlayerId, source: Option<ObjectId>, node: &Value, why: &str) {
    let before = everything(w);
    let result = inject(w, controller, source, node);
    assert_eq!(result, Err(SandboxError::Rejected(why.into())), "{node}");
    assert!(everything(w) == before, "{node} changed something");
}

fn fixed(players: &[PlayerId]) -> PlayerAffected {
    PlayerAffected::Fixed(players.iter().copied().collect())
}

fn open(players: &Value) -> PlayerAffected {
    PlayerAffected::Selector(serde_json::from_value(players.clone()).expect("selector"))
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

/// Every form of `players`, well-formed or not.
fn selectors() -> Vec<Value> {
    let mut all = vec![everyone(), json!({"players":"TEAMMATES"})];
    let plain = "SELF SOURCE_LKI CONTROLLER OWNER ACTIVE_PLAYER DEFENDING_PLAYER ENCHANTED EQUIPPED
        ATTACHED_TO THAT_PLAYER EACH_OPPONENT";
    all.extend(plain.split_whitespace().map(|r| json!({"ref":r})));
    all.extend([
        json!({"ref":"TARGET","slot":0}),
        json!({"ref":"CHOSEN","key":"k"}),
        json!({"ref":"BOUND","var":"$p"}),
        json!({"ref":"LINKED","linkId":"l"}),
        json!({"ref":"REMEMBERED","key":"there"}),
        json!({"ref":"REMEMBERED","key":"unknown"}),
    ]);
    all.extend(malformed());
    all
}

fn malformed() -> Vec<Value> {
    vec![
        json!(1),
        json!("CONTROLLER"),
        json!([]),
        json!({}),
        json!({"ref":"NO_SUCH_REFERENCE"}),
        json!({"players":"NO_SUCH_GROUP"}),
        json!({"pred":"IS_PLAYER"}),
    ]
}

/// REQ-API-003; CR 608.2h, 611.2c. For every rule kind and selector, in boards with everybody,
/// without P2, without P1, and with a range of influence of 1: the injection registers what the
/// printed effect registers, and is refused where that applies to nobody.
#[test]
fn req_api_003_injected_players_are_those_of_a_printed_effect() {
    let (whole, id) = table();
    let without = |p| {
        let mut w = whole.clone();
        depart(&mut w, p);
        w
    };
    let mut near = whole.clone();
    Arc::make_mut(&mut near.format).players.range_of_influence = Some(1);
    let boards = [
        (whole.clone(), P1),
        (whole.clone(), P4),
        (without(P2), P1),
        (without(P1), P1),
        (without(P1), P4),
        (near.clone(), P1),
        (near, P4),
    ];
    let (mut accepted, mut rejected) = (0, 0);
    for (board, (w, controller)) in boards.iter().enumerate() {
        for &kind in RuleKind::ALL {
            let mut cases = vec![json!({})];
            cases.extend(selectors().into_iter().map(|s| json!({"players":s})));
            for params in cases {
                let node = rule(kind, params);
                let as_printed = printed(w, &context(*controller, id), &node);
                let named = as_printed.filter(|e| e.players != fixed(&[]));
                let mut w = w.clone();
                if let Some(expected) = named {
                    let e = inject(&mut w, *controller, Some(id), &node).expect("accepted");
                    let label = format!("{node} on board {board}");
                    assert_eq!(e.players, expected.players, "{label}");
                    assert_eq!(e.modification, expected.modification, "{label}");
                    assert_eq!(e.origin, EffectOrigin::Resolved);
                    assert_eq!((e.controller, e.source), (*controller, Some(id)));
                    accepted += 1;
                } else {
                    let bad = node.get("players").is_some_and(|p| malformed().contains(p));
                    let why = if bad { MALFORMED } else { NOBODY };
                    refused(&mut w, *controller, Some(id), &node, why);
                    rejected += 1;
                }
            }
        }
    }
    assert!(accepted > 1000 && rejected > 1000, "{accepted} {rejected}");
}

/// REQ-API-003; CR 608.2h, 611.2c. The same, written out for one board, so that an error that
/// both paths share shows too.
#[test]
fn req_api_003_injected_players_by_selector() {
    let (w, id) = table();
    let players = |kind, players: Option<Value>, source| {
        let node = rule(kind, players.map_or(json!({}), |p| json!({"players":p})));
        inject(&mut w.clone(), P1, source, &node).map(|e| e.players)
    };
    let life = |s: Value| players(RuleKind::LifeRule, Some(s), Some(id));
    // Without `players`, a permission is its controller's and any other rule is everyone's.
    let unnamed = |kind| players(kind, None, None);
    assert_eq!(unnamed(RuleKind::MaxHandSize), Ok(fixed(&[P1])));
    assert_eq!(unnamed(RuleKind::LifeRule), Ok(fixed(&[P1, P2, P3, P4])));
    for group in [
        everyone(),
        json!({"players":"TEAMMATES"}),
        json!({"ref":"EACH_OPPONENT"}),
    ] {
        assert_eq!(life(group.clone()), Ok(open(&group)));
    }
    for (reference, named) in [
        (json!({"ref":"CONTROLLER"}), P1),
        (json!({"ref":"OWNER"}), P1),
        (json!({"ref":"ACTIVE_PLAYER"}), P2),
        (json!({"ref":"REMEMBERED","key":"there"}), P2),
        (json!({"ref":"ENCHANTED"}), P3),
    ] {
        assert_eq!(life(reference), Ok(fixed(&[named])));
    }
}

/// REQ-API-003. Each kind of `players` that the injection can't carry out is refused, and nothing
/// is written: no timestamp and no effect.
#[test]
fn req_api_003_refused_players_change_nothing() {
    let (mut w, id) = table();
    let node = |s: &Value| rule(RuleKind::LifeRule, json!({"players":s}));
    for s in malformed() {
        refused(&mut w, P1, Some(id), &node(&s), MALFORMED);
    }
    // The DSL itself refuses this one.
    let before = everything(&w);
    let null = inject(&mut w, P1, Some(id), &node(&Value::Null));
    assert!(matches!(null, Err(SandboxError::Rejected(_))));
    assert!(everything(&w) == before);
    // The evaluation fails.
    let unbound = json!({"ref":"BOUND","var":"$p"});
    refused(&mut w, P1, Some(id), &node(&unbound), NOBODY);
    // It names no player here.
    for s in [
        json!({"ref":"TARGET","slot":0}),
        json!({"ref":"THAT_PLAYER"}),
        json!({"ref":"LINKED","linkId":"l"}),
        json!({"ref":"CHOSEN","key":"k"}),
        json!({"ref":"DEFENDING_PLAYER"}),
        json!({"ref":"SELF"}),
        json!({"ref":"SOURCE_LKI"}),
        json!({"ref":"REMEMBERED","key":"unknown"}),
    ] {
        refused(&mut w, P1, Some(id), &node(&s), NOBODY);
    }
    for s in ["OWNER", "SELF", "ENCHANTED"] {
        refused(&mut w, P1, None, &node(&json!({"ref":s})), NOBODY);
    }
    // One that was there, and has left.
    depart(&mut w, P2);
    let gone = json!({"ref":"REMEMBERED","key":"there"});
    refused(&mut w, P1, Some(id), &node(&gone), NOBODY);
}

/// REQ-API-003 (R12). The refusal repeats nothing of the node, however long it is.
#[test]
fn req_api_003_refused_players_are_not_repeated() {
    let (mut w, id) = table();
    let long = "x".repeat(100_000);
    let node = |s: Value| rule(RuleKind::LifeRule, json!({"players":s}));
    for (s, why) in [
        (json!(long), MALFORMED),
        (json!({"ref":long}), MALFORMED),
        (json!({"ref":"BOUND","var":format!("${long}")}), NOBODY),
        (json!({"ref":"CHOSEN","key":long}), NOBODY),
    ] {
        refused(&mut w, P1, Some(id), &node(s), why);
    }
}

/// Life totals after `controller` injected "`players` can't gain life" and each player gained 1.
fn gains(w: &World, controller: PlayerId, players: &Value) -> Vec<i64> {
    let mut w = w.clone();
    let node = rule(
        RuleKind::LifeRule,
        json!({"action":"CANT_GAIN_LIFE","players":players}),
    );
    inject(&mut w, controller, None, &node).expect("accepted");
    totals_after_gain(w)
}

fn totals_after_gain(w: World) -> Vec<i64> {
    let gain = serde_json::from_value(json!({"op":"GAIN_LIFE","player":everyone(),
        "amount":{"LITERAL":1}}))
    .expect("instruction");
    with_choices(w, |w, c| {
        w.instruction(c, &EvalContext::new(P1), &gain)
            .expect("gain");
        let seats = w.game.turn_order().to_vec();
        seats
            .into_iter()
            .map(|p| w.player_stat(p, &PlayerStat::Life).expect("life"))
            .collect()
    })
}

/// REQ-API-003; CR 611.2c. The rule in a match with four players, for two controllers.
#[test]
fn req_api_003_injected_life_rule_binds_the_players_it_names() {
    let (w, _) = table();
    let opponents = json!({"ref":"EACH_OPPONENT"});
    let controller = json!({"ref":"CONTROLLER"});
    assert_eq!(gains(&w, P1, &controller), [20, 21, 21, 21]);
    assert_eq!(gains(&w, P1, &opponents), [21, 20, 20, 20]);
    assert_eq!(gains(&w, P1, &everyone()), [20, 20, 20, 20]);
    assert_eq!(gains(&w, P3, &controller), [21, 21, 20, 21]);
    assert_eq!(gains(&w, P3, &opponents), [20, 20, 21, 20]);
    assert_eq!(
        gains(&w, P1, &json!({"players":"TEAMMATES"})),
        [21, 21, 21, 21]
    );
}

/// REQ-API-003; CR 608.2h, 611.2c. A group is matched when the rule is asked, any other
/// reference was fixed when the rule was injected.
#[test]
fn req_api_003_a_group_stays_open_and_a_reference_is_fixed() {
    let (w, _) = table();
    let bound = |players: Value| {
        let mut w = w.clone();
        let node = rule(RuleKind::LifeRule, json!({"players":players}));
        inject(&mut w, P1, None, &node).expect("accepted");
        let p5 = w.game.add_player(20).expect("player");
        assert_eq!(p5, PlayerId::new(5));
        w.game.set_active_player(Some(P4)).expect("active");
        let rules = w.live_rules().expect("rules");
        rules.entries(RuleKind::LifeRule)[0].players.clone()
    };
    let set = |ids: &[u64]| {
        ids.iter()
            .map(|&n| PlayerId::new(n))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(bound(everyone()), set(&[1, 2, 3, 4, 5]));
    assert_eq!(bound(json!({"ref":"EACH_OPPONENT"})), set(&[2, 3, 4, 5]));
    assert_eq!(bound(json!({"ref":"ACTIVE_PLAYER"})), set(&[2]));
}

/// REQ-API-003; CR 608.2h. References in the other parameters are fixed by the shared binding,
/// within the range of influence of the controller as for a printed effect, and the context of
/// the injection doesn't outlive it.
#[test]
fn req_api_003_injected_references_are_fixed() {
    let (mut w, id) = table();
    let node = rule(
        RuleKind::AttackRestriction,
        json!({"attackTarget":{"ref":"ENCHANTED"},
            "attackers":{"pred":"CONTROLLED_BY","player":{"ref":"ACTIVE_PLAYER"}}}),
    );
    let mut near = w.clone();
    let e = inject(&mut w, P1, Some(id), &node).expect("accepted");
    let params = &e.modification.params;
    assert_eq!(params["boundPlayers:attackTarget"], json!([3]));
    assert_eq!(params["fixed:references"], json!([[{"player":2}]]));
    assert!(w.play.hooks.current.is_none());
    // P3 sits two seats from P1.
    Arc::make_mut(&mut near.format).players.range_of_influence = Some(1);
    let e = inject(&mut near, P1, Some(id), &node).expect("accepted");
    let expected = printed(&near, &context(P1, id), &node).expect("registered");
    assert_eq!(e.modification, expected.modification);
    let bound = e.modification.params.get("boundPlayers:attackTarget");
    assert_eq!(bound, None);
    let host = rule(RuleKind::LifeRule, json!({"players":{"ref":"ENCHANTED"}}));
    refused(&mut near, P1, Some(id), &host, NOBODY);
    assert!(near.play.hooks.current.is_none());
}

/// REQ-API-003 (R12). The parameters that only the engine writes are taken out of the node, so
/// they neither name an object or a player nor replace what the binding finds.
#[test]
fn req_api_003_injected_engine_keys_are_ignored() {
    let (mut w, id) = table();
    let honest = json!({"action":"TRANSFORM","players":everyone(),
        "attackTarget":{"ref":"ENCHANTED"},
        "objects":{"pred":"SAME_AS","ref":"LINKED","linkId":"fixed:0"}});
    let mut forged = honest.clone();
    for (key, value) in [
        ("bound:objects", json!([id.get()])),
        ("bound:attackTarget", json!([id.get()])),
        ("boundPlayers:attackTarget", json!([4])),
        ("boundPlayers:players", json!([4])),
        ("fixed:references", json!([[{"object":id.get()}]])),
        ("fixed:other", json!(1)),
    ] {
        forged[key] = value;
    }
    let honest = rule(RuleKind::Prohibition, honest);
    let forged = rule(RuleKind::Prohibition, forged);
    let expected = inject(&mut w.clone(), P1, Some(id), &honest).expect("accepted");
    let e = inject(&mut w, P1, Some(id), &forged).expect("accepted");
    assert_eq!(e.modification, expected.modification);
    let params = &e.modification.params;
    assert_eq!(params["boundPlayers:attackTarget"], json!([3]));
    let rules = w.live_rules().expect("rules");
    let entry = &rules.entries(RuleKind::Prohibition)[0];
    assert!(!w.combat_selects(entry, "objects", id));
}

/// REQ-API-003. Through the public command: a refused rule leaves the match as it was, and an
/// accepted one is part of it.
#[test]
fn req_api_003_the_command_refuses_or_applies() {
    use super::super::test_support::started;
    use crate::api::IRulesEngine;
    let (mut e, id) = started(crate::format::TimeoutPolicy::AutoPass, 7);
    let command = |players: Value| crate::sandbox::SandboxRequest {
        command: SandboxCommand::InjectContinuousEffect {
            node: rule(
                RuleKind::LifeRule,
                json!({"action":"CANT_GAIN_LIFE","players":players}),
            ),
            controller: P1,
            source: None,
        },
        run_sba_and_triggers_after: false,
    };
    let before = e.replay_checkpoint(id).expect("checkpoint");
    for (players, why) in [
        (json!(1), MALFORMED),
        (json!({"ref":"TARGET","slot":0}), NOBODY),
    ] {
        let error = e
            .execute_sandbox_command(id, &command(players))
            .unwrap_err();
        assert!(error.to_string().contains(why), "{error}");
        assert_eq!(e.replay_checkpoint(id).expect("checkpoint"), before);
    }
    e.execute_sandbox_command(id, &command(json!({"ref":"EACH_OPPONENT"})))
        .expect("accepted");
    assert_ne!(e.replay_checkpoint(id).expect("checkpoint"), before);
}

/// REQ-API-003. A context that was current before the injection is current again after it,
/// whether the rule is accepted or refused.
#[test]
fn req_api_003_the_injection_keeps_the_current_context() {
    let (mut w, id) = table();
    let mut outer = context(P4, id);
    outer.x = Some(3);
    w.play.hooks.current = Some(outer.clone());
    let node = |s: Value| rule(RuleKind::LifeRule, json!({"players":s}));
    inject(&mut w, P1, None, &node(json!({"ref":"CONTROLLER"}))).expect("accepted");
    assert_eq!(w.play.hooks.current, Some(outer.clone()));
    refused(&mut w, P1, None, &node(json!({"ref":"OWNER"})), NOBODY);
    assert_eq!(w.play.hooks.current, Some(outer.clone()));
    refused(&mut w, P1, None, &node(json!(1)), MALFORMED);
    assert_eq!(w.play.hooks.current, Some(outer));
}

/// REQ-API-003, REQ-DSL-010; CR 608.2h. Exactly what the shared binding writes for a parameter
/// that is a reference: the objects under `bound:`, the players under `boundPlayers:`, and an
/// empty list of objects only for a source that is attached to nothing.
#[test]
fn req_api_003_references_bind_exactly_what_they_name() {
    use crate::interp::{ChosenValue, Referent};
    let (mut w, id) = table();
    let hosts = [P1, P2].map(|p| {
        w.lend_permanent(p, p);
        *w.permanents.ids().last().expect("permanent")
    });
    let [a, b] = hosts;
    assert!(a != b && a != id && b != id);
    let mut ctx = context(P1, id);
    let (object, player) = (Referent::Object, Referent::Player);
    ctx.targets = vec![Some(object(a)), Some(object(b)), Some(player(P2)), None];
    for (name, list) in [
        ("both", vec![object(a), player(P2), object(b), player(P3)]),
        ("objects", vec![object(b), object(a)]),
        ("players", vec![player(P3)]),
        ("none", vec![]),
    ] {
        ctx.bindings.insert(format!("${name}"), list.clone());
        ctx.linked.insert(name.into(), list);
    }
    ctx.chosen.insert("object".into(), ChosenValue::Object(b));
    ctx.chosen.insert("player".into(), ChosenValue::Player(P2));
    let ids = |list: &[ObjectId]| json!(list.iter().map(|o| o.get()).collect::<Vec<_>>());
    let check = |w: &World, reference: Value, objects: Option<Value>, players: Option<Value>| {
        let mut rule = fineprint_dsl::ability::RuleModification::new(RuleKind::Prohibition);
        rule.params.insert("k".into(), reference.clone());
        let mut expected = rule.params.clone();
        expected.extend(objects.map(|v| ("bound:k".to_owned(), v)));
        expected.extend(players.map(|v| ("boundPlayers:k".to_owned(), v)));
        w.bind_rule_references(&ctx, &mut rule);
        assert_eq!(rule.params, expected, "{reference}");
    };
    // CR 611.2. A player from a target slot binds just like one from
    // a chosen value. Keep single objects scalar for saved games. Empty
    // and out-of-range slots bind neither players nor objects.
    for (slot, object, players) in [
        (0, Some(a), None),
        (1, Some(b), None),
        (2, None, Some(json!([P2.get()]))),
        (3, None, None),
        (9, None, None),
    ] {
        let bound = object.map(|o| json!(o.get()));
        check(&w, json!({"ref":"TARGET","slot":slot}), bound, players);
    }
    for relation in ["CONTROLLER_OF", "OWNER_OF"] {
        check(
            &w,
            json!({"ref":relation,"of":{"ref":"TARGET","slot":1}}),
            None,
            Some(json!([P2.get()])),
        );
    }
    for (name, objects, players) in [
        ("both", Some(ids(&[a, b])), Some(json!([2, 3]))),
        ("objects", Some(ids(&[b, a])), None),
        ("players", None, Some(json!([3]))),
        ("none", None, None),
        // Nothing binds this variable, which is an error of the evaluation.
        ("missing", None, None),
    ] {
        for reference in [
            json!({"ref":"BOUND","var":format!("${name}")}),
            json!({"ref":"LINKED","linkId":name}),
            json!({"ref":"REMEMBERED","key":name}),
        ] {
            check(&w, reference, objects.clone(), players.clone());
        }
    }
    let chosen = |key| json!({"ref":"CHOSEN","key":key});
    check(&w, chosen("object"), Some(ids(&[b])), None);
    check(&w, chosen("player"), None, Some(json!([2])));
    check(&w, chosen("missing"), None, None);
    // The rule keeps its source and controller, so these are read later.
    check(&w, json!({"ref":"SELF"}), None, None);
    check(&w, json!({"ref":"CONTROLLER"}), None, None);
    let attached = ["ENCHANTED", "EQUIPPED", "ATTACHED_TO"];
    for name in attached {
        check(&w, json!({"ref":name}), None, Some(json!([3])));
    }
    w.permanents.detach(id).expect("detaches");
    for name in attached {
        check(&w, json!({"ref":name}), Some(json!([])), None);
    }
    w.permanents
        .attach(id, AttachTarget::Permanent(b))
        .expect("attaches");
    for name in attached {
        check(&w, json!({"ref":name}), Some(ids(&[b])), None);
    }
}
