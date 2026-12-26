// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What the trusted match checkpoint covers besides the game state (REQ-NFR-006, REQ-CORE-006,
//! REQ-API-005). Every part is written only while it is not empty. Synthetic cards only.
use super::super::test_support::{P1, P2};
use super::host_tests::world;
use super::*;
use crate::choice::{ChoiceSession, ChoiceType, PendingChoiceRequest, Status};
use crate::effects::ContinuousHost;
use crate::interp::{ChosenValue, EvalContext, Referent};
use crate::layers::{EffectOrigin, PlayerAffected, PlayerPassEffect, RuleEffect};
use crate::resolve::{EntryKind, StackEntry};
use crate::sandbox::SandboxCommand;
use crate::triggers::{EventField, PendingTrigger, TriggerOrigin};
use crate::turn::PlanItem;
use crate::turn::control::SkipWindow;
use fineprint_base::ids::{EffectId, LinkId, Timestamp};
use fineprint_dsl::ability::{FilterValue, RuleModification, TriggeredAbilityAST};
use fineprint_dsl::expr::PlayerSelectorAST;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const EFFECT: EffectId = EffectId::new(70);

/// The play encoding of `w`.
fn written(w: &World) -> Vec<u8> {
    let mut out = Vec::new();
    w.play.encode(&w.permanents, &mut out);
    out
}

/// Whether the checkpoint of `w` contains the part `tag`.
fn has(w: &World, tag: &str) -> bool {
    let mut out = written(w);
    if let Some(s) = &w.scheduler {
        s.encode_pending(&mut out);
    }
    out.windows(tag.len()).any(|b| b == tag.as_bytes())
}

/// Every change of `variants` gives a digest of its own, and `undo` restores the first one.
fn assert_part(w: &World, variants: &[&dyn Fn(&mut World)], undo: impl Fn(&mut World)) {
    let empty = w.state_hash();
    let mut seen = BTreeSet::from([empty.to_hex()]);
    for (i, change) in variants.iter().enumerate() {
        let mut changed = w.clone();
        change(&mut changed);
        assert!(seen.insert(changed.state_hash().to_hex()), "variant {i}");
        assert_eq!(changed.game.state_hash(), w.game.state_hash());
        undo(&mut changed);
        assert_eq!(changed.state_hash(), empty, "variant {i}");
    }
}

fn player_effect(source: ObjectId) -> PlayerPassEffect {
    PlayerPassEffect {
        source: Some(source),
        controller: P1,
        timestamp: Timestamp::new(5),
        origin: EffectOrigin::Resolved,
        affected: PlayerAffected::Fixed([P1].into()),
        modification: serde_json::from_value(json!({"op": "TEST_PLAYER_OP"})).expect("op"),
    }
}

fn rule(value: Value) -> RuleModification {
    serde_json::from_value(value).expect("rule")
}

fn rule_effect(source: ObjectId, params: Value) -> RuleEffect {
    let mut modification = json!({"type": "RULE", "kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"});
    for (key, value) in params.as_object().expect("params") {
        modification[key] = value.clone();
    }
    RuleEffect {
        source: Some(source),
        controller: P1,
        timestamp: Timestamp::new(5),
        origin: EffectOrigin::Resolved,
        players: PlayerAffected::Fixed([P1].into()),
        modification: rule(modification),
    }
}

/// CR 611.2a, 611.2c, 613.10: every field of a resolved effect on players counts.
#[test]
fn req_nfr_006_resolved_player_effects_are_covered() {
    let (w, id) = world(1, 0);
    let add = |edit: fn(&mut PlayerPassEffect)| {
        move |w: &mut World| {
            let mut effect = player_effect(id);
            edit(&mut effect);
            let post = &mut w.play.hooks.flow.post;
            post.register_player(EFFECT, effect).expect("registers");
        }
    };
    let other_id = |w: &mut World| {
        let post = &mut w.play.hooks.flow.post;
        post.register_player(EffectId::new(71), player_effect(id))
            .expect("registers");
    };
    assert_part(
        &w,
        &[
            &add(|_| ()),
            &add(|e| e.source = None),
            &add(|e| e.controller = P2),
            &add(|e| e.timestamp = Timestamp::new(6)),
            &add(|e| {
                e.origin = EffectOrigin::Static {
                    granted_at: Some(Timestamp::new(1)),
                }
            }),
            &add(|e| e.affected = PlayerAffected::Fixed([P1, P2].into())),
            &add(|e| {
                e.modification = serde_json::from_value(json!({"op": "TEST_OTHER_OP"})).expect("op")
            }),
            &other_id,
        ],
        |w| {
            for id in [EFFECT, EffectId::new(71)] {
                w.play.hooks.flow.post.remove(id);
            }
        },
    );
}

/// CR 611.2c, 613.11: every field of a resolved effect on the rules counts, a selector of its
/// players and the parameters the engine added included.
#[test]
fn req_nfr_006_resolved_rule_effects_are_covered() {
    let (w, id) = world(1, 0);
    let add = |params: Value, edit: fn(&mut RuleEffect)| {
        move |w: &mut World| {
            let mut effect = rule_effect(id, params.clone());
            edit(&mut effect);
            let post = &mut w.play.hooks.flow.post;
            post.register_rule(EFFECT, effect).expect("registers");
        }
    };
    let opponents = |e: &mut RuleEffect| {
        let selector = serde_json::from_value(json!({"ref": "EACH_OPPONENT"})).expect("selector");
        e.players = PlayerAffected::Selector(selector);
    };
    let everyone = |e: &mut RuleEffect| {
        let selector = serde_json::from_value(json!({"players": "ALL_PLAYERS"})).expect("selector");
        e.players = PlayerAffected::Selector(selector);
    };
    assert_part(
        &w,
        &[
            &add(json!({}), |_| ()),
            &add(json!({}), |e| e.source = None),
            &add(json!({}), |e| e.controller = P2),
            &add(json!({}), |e| e.timestamp = Timestamp::new(6)),
            &add(json!({}), |e| {
                e.origin = EffectOrigin::Static { granted_at: None }
            }),
            &add(json!({}), |e| {
                e.players = PlayerAffected::Fixed([P2].into())
            }),
            &add(json!({}), opponents),
            &add(json!({}), everyone),
            &add(json!({"amount": 1}), |_| ()),
            &add(json!({"fixed:references": [[id.get()]]}), |_| ()),
            &add(json!({"fixed:references": [[id.get() + 1]]}), |_| ()),
            &add(json!({"bound:objects": [id.get()]}), |_| ()),
            &add(json!({"boundPlayers:objects": [1]}), |_| ()),
            &add(json!({"boundPlayers:objects": [2]}), |_| ()),
        ],
        |w| {
            w.play.hooks.flow.post.remove(EFFECT);
        },
    );
}

/// REQ-CORE-006, CR 613.10, 613.11: the effects of static abilities are rebuilt from the board,
/// so they are never stored with the resolved ones and an ordinary state keeps its bytes.
#[test]
fn req_nfr_006_static_abilities_store_no_resolved_effect() {
    let (mut w, id) = world(1, 0);
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("def");
    def.faces[0].abilities = serde_json::from_value(json!([
        {"kind": "STATIC", "abilityId": "s", "effects": [
            {"type": "RULE", "kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE",
                "players": {"ref": "EACH_OPPONENT"}},
            {"type": "PLAYER", "affected": {"ref": "CONTROLLER"},
                "modification": {"op": "TEST_PLAYER_OP"}}]}
    ]))
    .expect("abilities");
    let before = w.state_hash();
    w.refresh_rules().expect("rules");
    assert!(w.life_prohibited(P2, 1), "the static ability applies");
    assert!(w.play.hooks.flow.post.is_empty());
    assert_eq!(w.state_hash(), before);
}

/// CR 611.2a, 613.10: a selector that is still read keeps the context it resolved in. Every
/// field of the context counts.
#[test]
fn req_nfr_006_live_player_selectors_are_covered() {
    let (w, id) = world(1, 0);
    let add = |selector: Value, edit: fn(&mut EvalContext)| {
        move |w: &mut World| {
            let selector: PlayerSelectorAST =
                serde_json::from_value(selector.clone()).expect("selector");
            let mut ctx = environment::context(P1, id);
            edit(&mut ctx);
            let unlocked = &mut w.play.hooks.flow.unlocked;
            unlocked.insert(EFFECT, (selector, ctx));
        }
    };
    let opponents = || json!({"ref": "EACH_OPPONENT"});
    assert_part(
        &w,
        &[
            &add(opponents(), |_| ()),
            &add(json!({"players": "ALL_PLAYERS"}), |_| ()),
            &add(opponents(), |c| c.source = None),
            &add(opponents(), |c| c.controller = P2),
            &add(opponents(), |c| c.x = Some(3)),
            &add(opponents(), |c| c.that_player = Some(P2)),
            &add(opponents(), |c| {
                c.targets = vec![Some(Referent::Player(P2))]
            }),
            &add(opponents(), |c| {
                c.chosen.insert("k".into(), ChosenValue::Player(P2));
            }),
            &add(opponents(), |c| {
                c.bindings.insert("$k".into(), vec![Referent::Player(P2)]);
            }),
            &add(opponents(), |c| {
                c.linked.insert("k".into(), vec![Referent::Player(P2)]);
            }),
        ],
        |w| w.play.hooks.flow.unlocked.clear(),
    );
}

/// CR 613.10: the selector of a resolving effect is the part `live-player-selectors`.
#[test]
fn req_nfr_006_registered_selector_is_written() {
    let (mut w, id) = world(1, 0);
    w.play.hooks.current = Some(environment::context(P1, id));
    let mut effect = player_effect(id);
    effect.affected = PlayerAffected::Selector(
        serde_json::from_value(json!({"ref": "EACH_OPPONENT"})).expect("selector"),
    );
    assert!(!has(&w, "player-effects") && !has(&w, "live-player-selectors"));
    w.register_player_effect(EFFECT, effect).expect("registers");
    assert!(has(&w, "player-effects") && has(&w, "live-player-selectors"));
}

/// CR 611.2a: who controls a permanent once a change of control ends, and which effects change it.
#[test]
fn req_nfr_006_control_changes_are_covered() {
    let (w, id) = world(1, 0);
    let base = |object, player| {
        move |w: &mut World| {
            w.play.hooks.flow.base_controllers.insert(object, player);
        }
    };
    let effect = |effect, object| {
        move |w: &mut World| {
            let effects = &mut w.play.hooks.flow.control_effects;
            effects.insert(EffectId::new(effect), object);
        }
    };
    let other = w.library(P1)[0];
    assert_part(
        &w,
        &[
            &base(id, P1),
            &base(id, P2),
            &base(other, P1),
            &effect(1, id),
            &effect(2, id),
            &effect(1, other),
        ],
        |w| {
            w.play.hooks.flow.base_controllers.clear();
            w.play.hooks.flow.control_effects.clear();
        },
    );
}

/// CR 607.1: the name under which an ability finds its linked objects.
#[test]
fn req_nfr_006_linked_names_are_covered() {
    let (w, id) = world(1, 0);
    let other = w.library(P1)[0];
    let add = |object, name: &'static str, link| {
        move |w: &mut World| {
            let links = &mut w.play.hooks.flow.links;
            let names = links.entry(object).or_default();
            names.insert(name.into(), LinkId::new(link));
        }
    };
    let none = |w: &mut World| {
        w.play.hooks.flow.links.entry(id).or_default();
    };
    assert_part(
        &w,
        &[
            &add(id, "a", 1),
            &add(id, "b", 1),
            &add(id, "a", 2),
            &add(other, "a", 1),
        ],
        |w| w.play.hooks.flow.links.clear(),
    );
    let mut empty = w.clone();
    none(&mut empty);
    assert_eq!(empty.state_hash(), w.state_hash());
}

/// CR 107.3f, 603.3d: the X chosen as a trigger was put on the stack. An undetermined number is
/// 0, so no X and X = 0 play alike and give the same digest.
#[test]
fn req_nfr_006_trigger_x_is_covered() {
    let (w, id) = world(1, 0);
    let with = |x: Option<i64>| {
        let mut w = w.clone();
        let ability = json!({"kind": "TRIGGERED", "abilityId": "t",
            "trigger": {"mode": "PHASE_STEP", "step": "UPKEEP", "whose": {"ref": "CONTROLLER"}},
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": "X"}]});
        let ability = serde_json::from_value(ability).expect("ability");
        let trigger = PendingTrigger {
            snapshot: Some(Box::new(ability)),
            occurrences: vec![],
            origin: TriggerOrigin::State,
            controller: P1,
            source: Some(id),
            ability_id: "t".into(),
            bindings: x
                .map(|x| {
                    let value = EventField::Value(FilterValue::Int(x));
                    (undefined_x::TRIGGER_X.to_owned(), value)
                })
                .into_iter()
                .collect(),
            optional: false,
            responds_to_trigger: false,
            targets: vec![],
            modes: None,
        };
        w.play.stack.push(StackEntry {
            id: ObjectId::new(900),
            controller: P1,
            owner: P1,
            source: Some(id),
            kind: EntryKind::Triggered(trigger),
            has_intervening_if: false,
            instructions: vec![],
            targets: vec![],
        });
        (w.state_hash(), has(&w, "trigger-x"))
    };
    assert_eq!(with(None), with(Some(0)));
    assert!(!with(Some(0)).1);
    assert!(with(Some(1)).1 && with(Some(2)).1);
    let digests = [with(None).0, with(Some(1)).0, with(Some(2)).0];
    assert_eq!(
        digests
            .iter()
            .map(Digest::to_hex)
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
}

/// `w` in its first turn, with the items up to and including `reached` yielded.
fn in_turn(w: &World, reached: PlanItem) -> World {
    let mut plan = TurnScheduler::new(P1);
    plan.next_turn(w.game.turn_order(), &|_| true, false)
        .expect("turn");
    while plan.next_item().expect("item") != reached {}
    let mut w = w.clone();
    w.scheduler = Some(plan);
    w
}

fn plan(w: &mut World) -> &mut TurnScheduler {
    w.scheduler.as_mut().expect("plan")
}

fn step(step: Step) -> PlanItem {
    PlanItem::Segment(crate::turn::Segment::Step(step))
}

/// CR 500.8, 500.9, 500.10: phases and steps that an effect added count until they have begun,
/// with their place among the normal ones.
#[test]
fn req_nfr_006_added_phases_and_steps_are_covered() {
    let w = in_turn(&world(1, 0).0, step(Step::Upkeep));
    let empty = w.state_hash();
    assert!(!has(&w, "turn-plan"));
    let added: [&dyn Fn(&mut TurnScheduler) -> bool; 6] = [
        &|s| s.add_extra_phase(Phase::Combat, Phase::Combat, None),
        &|s| s.add_extra_phase(Phase::PostcombatMain, Phase::Combat, None),
        &|s| s.add_extra_step_after(Step::Upkeep, Step::Upkeep, None),
        &|s| s.add_extra_step_after(Step::Draw, Step::Upkeep, None),
        &|s| s.add_extra_step_before(Step::End, Step::End, None),
        &|s| s.add_extra_step_after_phase(Phase::Beginning, Step::Upkeep, None),
    ];
    let mut seen = BTreeSet::from([empty.to_hex()]);
    for (i, add) in added.iter().enumerate() {
        let mut changed = w.clone();
        assert!(add(plan(&mut changed)), "{i}");
        assert!(has(&changed, "turn-plan"), "{i}");
        assert!(seen.insert(changed.state_hash().to_hex()), "{i}");
        // CR 725.1d. Ending the turn discards what was added.
        plan(&mut changed).end_turn_now();
        let mut ended = w.clone();
        plan(&mut ended).end_turn_now();
        assert_eq!(changed.state_hash(), ended.state_hash(), "{i}");
        assert_eq!(ended.state_hash(), empty, "{i}");
    }
}

/// CR 614.10: pending skips keep their own part beside the plan.
#[test]
fn req_nfr_006_added_step_and_skip_are_separate_parts() {
    let mut w = in_turn(&world(1, 0).0, step(Step::Upkeep));
    let skip = fineprint_dsl::ability::ReplacementOp::Skip;
    plan(&mut w)
        .install_skip(&skip, P1, SkipWindow::Step(Step::Draw), None)
        .expect("skip");
    assert!(has(&w, "step-skips") && !has(&w, "turn-plan"));
    let before = w.state_hash();
    assert!(plan(&mut w).add_extra_step_after(Step::Draw, Step::Draw, None));
    assert!(has(&w, "step-skips") && has(&w, "turn-plan"));
    assert_ne!(w.state_hash(), before);
}

/// CR 103.8a, 500.9: only the first draw step of the first turn is skipped, so the used skip
/// counts while another draw step is to come.
#[test]
fn req_nfr_006_used_first_draw_skip_is_covered() {
    let w = in_turn(&world(1, 0).0, step(Step::Draw));
    let used = |w: &World| {
        let mut w = w.clone();
        w.turn_state = TurnState::with_draw_skip_used();
        w.state_hash()
    };
    assert_eq!(used(&w), w.state_hash());
    let mut more = w.clone();
    assert!(plan(&mut more).add_extra_step_after(Step::Draw, Step::Draw, None));
    assert_ne!(used(&more), more.state_hash());
    // The added step has begun.
    assert_eq!(plan(&mut more).next_item(), Some(step(Step::Draw)));
    assert_eq!(used(&more), more.state_hash());
    assert_eq!(more.state_hash(), w.state_hash());
}

/// `{ref: CONTROLLER}` may gain 2 life.
fn may_gain() -> Value {
    json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [
        {"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 2}}]})
}

fn assert_no_position(w: &World) {
    let flow = &w.play.hooks.flow;
    assert_eq!(flow.effect_start, None);
    assert_eq!(flow.life_lost, 0);
    assert!(w.play.hooks.resolving_x.is_none());
    assert!(w.play.hooks.replacing.is_empty());
}

/// REQ-CORE-001, CR 608.2h: the live world of a match whose resolution waits for a choice, as
/// [`procedure`] records it, has no position in the event log: the resolution ran on a clone
/// and finds its beginning again when it runs again.
#[test]
fn req_nfr_006_waiting_resolution_leaves_no_event_position() {
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    let (mut w, _) = world(12, 1);
    let object = GameStartHost::hand(&w, P1)[0];
    let card = w.zones.object(object).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("def");
    def.faces[0].card_types = vec!["Instant".into()];
    def.faces[0].abilities = serde_json::from_value(json!([{"kind": "SPELL", "abilityId": "run",
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": 1}}, may_gain()]}]))
    .expect("abilities");
    w.game.set_active_player(Some(P1)).expect("active");
    let request = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let id = w.put_on_stack(&request);
    w.finish_entry(&request, id, &Proposal::default())
        .expect("cast");
    w.scheduler = Some(TurnScheduler::new(P1));
    let tap = Tap::default();
    let mut session = ChoiceSession::start(w, procedure(Arc::clone(&tap))).expect("starts");
    let mut passes = 0;
    let asked = loop {
        let q = session.pending().expect("a question").clone();
        if q.choice_type != ChoiceType::PriorityAction {
            break q;
        }
        passes += 1;
        assert!(passes < 10, "the spell resolves");
        session
            .submit(q.request_id, ChoiceResponse::PassPriority)
            .expect("pass");
    };
    let live = read_tap(&tap).expect("recorded");
    assert!(!live.stack_is_empty(), "it is still resolving");
    assert_eq!(live.game.player(P1).map(|p| p.life()), Some(20));
    assert_no_position(&live);
    session
        .submit(asked.request_id, ChoiceResponse::Yes)
        .expect("answer");
    let live = read_tap(&tap).expect("recorded");
    assert!(live.stack_is_empty());
    assert_eq!(live.game.player(P1).map(|p| p.life()), Some(23));
    assert_no_position(&live);
}

/// CR 614.6: the same outside a resolution, for the body of an "instead" that waits.
#[test]
fn req_nfr_006_waiting_replacement_leaves_no_event_position() {
    let (mut w, id) = world(5, 0);
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("def");
    def.faces[0].abilities = serde_json::from_value(json!([{"kind": "REPLACEMENT",
        "abilityId": "r", "match": {"event": "DRAWN", "affected": {"players": "ALL_PLAYERS"}},
        "replaceWith": [{"op": "INSTEAD", "instructions": [may_gain()]}]}]))
    .expect("abilities");
    let tap = Tap::default();
    let cell = Arc::clone(&tap);
    let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let result = w.draw_card(P1, c);
        write_tap(&cell, Some(w.clone()));
        result
    })
    .expect("starts");
    assert!(matches!(session.status(), Status::Pending(_)), "the MAY");
    assert_no_position(&read_tap(&tap).expect("recorded"));
}

fn upkeep_ability(life: i64) -> TriggeredAbilityAST {
    serde_json::from_value(json!({"kind": "TRIGGERED", "abilityId": "t",
        "trigger": {"mode": "PHASE_STEP", "step": "UPKEEP", "whose": {"ref": "CONTROLLER"}},
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": life}}]}))
    .expect("ability")
}

fn a_trigger(source: ObjectId) -> PendingTrigger {
    PendingTrigger {
        snapshot: Some(Box::new(upkeep_ability(1))),
        occurrences: vec![],
        origin: TriggerOrigin::Event,
        controller: P1,
        source: Some(source),
        ability_id: "t".into(),
        bindings: Default::default(),
        optional: false,
        responds_to_trigger: false,
        targets: vec![],
        modes: None,
    }
}

fn bound(t: &mut PendingTrigger, name: &str, value: i64) {
    let value = EventField::Value(FilterValue::Int(value));
    t.bindings.insert(name.into(), value);
}

fn entry(id: u64, source: ObjectId, kind: EntryKind) -> StackEntry {
    StackEntry {
        id: ObjectId::new(id),
        controller: P1,
        owner: P1,
        source: Some(source),
        kind,
        has_intervening_if: false,
        instructions: vec![],
        targets: vec![],
    }
}

fn slot(max: u64) -> fineprint_dsl::ability::TargetSlotAST {
    serde_json::from_value(
        json!({"slot": 0, "min": 0, "max": max, "selector": {"pred": "IS_PLAYER"}}),
    )
    .expect("slot")
}

const LATER: ObjectId = ObjectId::new(900);

fn pop(w: &mut World) {
    w.play.stack.clear();
    w.play.slots.clear();
}

/// REQ-NFR-006, REQ-CORE-006, CR 603.3. Every field of a triggered ability on the stack that
/// decides what it does, once. The number `trigger-x` holds is not written again.
#[test]
fn req_nfr_006_triggers_on_the_stack_are_covered() {
    let (w, id) = world(1, 0);
    let add = |edit: fn(&mut PendingTrigger)| {
        move |w: &mut World| {
            let mut t = a_trigger(id);
            edit(&mut t);
            let entry = entry(900, id, EntryKind::Triggered(t));
            w.play.stack.push(entry);
        }
    };
    let instructions = |w: &mut World| {
        add(|_| ())(w);
        w.play.stack[0].instructions = upkeep_ability(1).effect;
    };
    let slots = |max: u64| {
        move |w: &mut World| {
            add(|_| ())(w);
            w.play.slots.insert(LATER, vec![slot(max)]);
        }
    };
    assert_part(
        &w,
        &[
            &add(|_| ()),
            &add(|t| t.origin = TriggerOrigin::State),
            &add(|t| t.origin = TriggerOrigin::Delayed),
            &add(|t| t.origin = TriggerOrigin::Reflexive),
            &add(|t| t.ability_id = "u".into()),
            &add(|t| bound(t, "amount", 1)),
            &add(|t| bound(t, "amount", 2)),
            &add(|t| bound(t, undefined_x::TRIGGER_X, 2)),
            &add(|t| t.snapshot = None),
            &add(|t| t.snapshot = Some(Box::new(upkeep_ability(5)))),
            &instructions,
            &slots(1),
            &slots(2),
        ],
        pop,
    );
    let mut with_x = w.clone();
    add(|t| bound(t, undefined_x::TRIGGER_X, 2))(&mut with_x);
    let key = undefined_x::TRIGGER_X.as_bytes();
    let bytes = written(&with_x);
    assert!(!bytes.windows(key.len()).any(|b| b == key));
    assert!(has(&with_x, "stack-triggers") && !has(&with_x, "stack-activated"));
    assert!(!has(&w, "stack-triggers"));
}

/// REQ-NFR-006, CR 602.2a. An activated ability on the stack has its instructions and slots.
#[test]
fn req_nfr_006_activated_abilities_on_the_stack_are_covered() {
    let (w, id) = world(1, 0);
    let add = |life: Option<i64>, slots: bool| {
        move |w: &mut World| {
            let mut entry = entry(900, id, EntryKind::Activated);
            entry.instructions = life.map(|n| upkeep_ability(n).effect).unwrap_or_default();
            w.play.stack.push(entry);
            if slots {
                w.play.slots.insert(LATER, vec![slot(1)]);
            }
        }
    };
    assert_part(
        &w,
        &[
            &add(None, false),
            &add(Some(1), false),
            &add(Some(5), false),
            &add(Some(1), true),
        ],
        pop,
    );
    let mut on_stack = w.clone();
    add(Some(1), false)(&mut on_stack);
    assert!(has(&on_stack, "stack-activated") && !has(&on_stack, "stack-triggers"));
    assert!(!has(&w, "stack-activated"));
}

/// REQ-NFR-006, CR 603.3, 603.3b. Every field of a waiting trigger, and their order.
#[test]
fn req_nfr_006_waiting_triggers_are_covered() {
    let (w, id) = world(1, 0);
    let add = |edit: fn(&mut PendingTrigger), life: i64| {
        move |w: &mut World| {
            let mut t = a_trigger(id);
            t.snapshot = None;
            edit(&mut t);
            w.play.waiting.push((t, upkeep_ability(life)));
        }
    };
    let inherent = |w: &mut World| {
        let mut t = a_trigger(id);
        t.snapshot = None;
        w.play.inherent.push(t);
    };
    let two = |first: i64, second: i64| {
        move |w: &mut World| {
            add(|_| (), first)(w);
            add(|_| (), second)(w);
        }
    };
    assert_part(
        &w,
        &[
            &add(|_| (), 1),
            &add(|_| (), 5),
            &add(|t| t.origin = TriggerOrigin::Delayed, 1),
            &add(|t| t.controller = P2, 1),
            &add(|t| t.source = None, 1),
            &add(|t| t.ability_id = "u".into(), 1),
            &add(|t| bound(t, "amount", 1), 1),
            &add(|t| bound(t, undefined_x::TRIGGER_X, 1), 1),
            &inherent,
            &two(1, 5),
            &two(5, 1),
        ],
        |w| {
            w.play.waiting.clear();
            w.play.inherent.clear();
        },
    );
    assert!(!has(&w, "waiting-triggers"));
}

/// REQ-NFR-006, CR 724.1a. Pending and active control of another player.
#[test]
fn req_nfr_006_control_of_a_player_is_covered() {
    let (w, _) = world(1, 0);
    let add =
        |of: PlayerId, by: PlayerId| move |w: &mut World| w.play.control.add_control_effect(of, by);
    let both = |w: &mut World| {
        add(P1, P2)(w);
        add(P2, P1)(w);
    };
    let active = |w: &mut World| {
        add(P2, P1)(w);
        w.play.control.begin_turn(P2);
    };
    assert_part(&w, &[&add(P2, P1), &add(P1, P2), &both, &active], |w| {
        w.play.control = Default::default()
    });
    assert!(!has(&w, "player-control"));
}

/// REQ-NFR-006, CR 730.5. The children that ended in the open resolution, in order.
#[test]
fn req_nfr_006_returned_children_are_covered() {
    let (w, _) = world(1, 0);
    let ended = |children: &[&[u64]]| {
        let children: Vec<BTreeSet<CardId>> = children
            .iter()
            .map(|c| c.iter().copied().map(CardId::new).collect())
            .collect();
        move |w: &mut World| w.play.returned_children = children.clone().into()
    };
    assert_part(
        &w,
        &[
            &ended(&[&[]]),
            &ended(&[&[1]]),
            &ended(&[&[1, 2]]),
            &ended(&[&[1], &[2]]),
            &ended(&[&[2], &[1]]),
        ],
        |w| w.play.returned_children.clear(),
    );
    assert!(!has(&w, "returned-children"));
}

/// REQ-NFR-006. The open action is no part of the digest that rollbacks and edits compare. Every
/// field of it is written, and nothing at an ordinary decision.
#[test]
fn req_nfr_006_open_action_is_written_apart_from_the_state() {
    use super::play::OpenAction;
    let edit = |command: Option<SandboxCommand>, settle: bool, answers: Vec<ChoiceResponse>| {
        Intervention {
            movement: command,
            settle,
            answers,
            given: 0,
        }
    };
    let open = |answers: &[ChoiceResponse], departures: &[(u64, PlayerId)], edits| OpenAction {
        answers: answers.to_vec(),
        departures: departures.to_vec(),
        edits,
    };
    let back = SandboxCommand::RewindToSnapshot { ticks: 1 };
    let mut seen = BTreeSet::new();
    let (mut w, _) = world(1, 0);
    let digest = w.state_hash();
    for (n, part) in [
        open(&[], &[], vec![]),
        open(&[ChoiceResponse::No], &[], vec![]),
        open(&[ChoiceResponse::Yes], &[], vec![]),
        open(&[], &[(1, P1)], vec![]),
        open(&[], &[(2, P1)], vec![]),
        open(&[], &[(1, P2)], vec![]),
        open(&[], &[], vec![edit(None, false, vec![])]),
        open(&[], &[], vec![edit(None, true, vec![])]),
        open(&[], &[], vec![edit(Some(back), false, vec![])]),
        open(&[], &[], vec![edit(None, false, vec![ChoiceResponse::No])]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut out = Vec::new();
        part.encode(&mut out);
        assert_eq!(out.is_empty(), n == 0);
        assert!(seen.insert(out), "{n}");
        w.play.open = part;
        assert_eq!(w.state_hash(), digest);
    }
}

/// REQ-API-004, REQ-CORE-004. The part of a determinized fork for player 1 with these answers.
fn sampled_part(
    w: &World,
    viewers: &[PlayerId],
    given: bool,
    answers: &[(&PendingChoiceRequest, ChoiceResponse)],
) -> Vec<u8> {
    use super::play::{OpenAction, SampledOpen};
    let mut w = w.clone();
    let asked = |(q, a): &(&PendingChoiceRequest, _)| crate::choice::Asked::of(q, a, given);
    w.play.sampled_open = Some(SampledOpen {
        viewers: viewers.iter().copied().collect(),
        asked: answers.iter().map(asked).collect(),
    });
    w.play.open = OpenAction {
        answers: answers.iter().map(|(_, a)| a.clone()).collect(),
        ..Default::default()
    };
    let mut out = Vec::new();
    w.play.encode_open(&w, &mut out);
    out
}

/// REQ-API-004, REQ-CORE-004, CR 116.2h, 400.2, 734.1. For each kind of question whether a fork
/// for player 1 tells what player 2 answered. A secret answer says only who gave it.
#[test]
fn req_api_004_fork_says_only_who_gave_a_secret_answer() {
    use crate::choice::{
        ChoiceOptions, ChoicePayload, ChoiceReason, ValidatorContract, ValidatorRule,
    };
    use ChoiceResponse as R;
    let (mut w, seen) = world(1, 0);
    let mut in_hand = || {
        let to = MoveRequest::new(ZoneKind::Hand);
        let card = CardId::new(500 + w.zones.all_object_ids().len() as u64);
        w.zones
            .create_object(&mut w.ids, card, P2, to)
            .expect("card")
    };
    let (a, b) = (in_hand(), in_hand());
    assert!(
        w.zones
            .object(seen)
            .expect("object")
            .zone
            .kind()
            .is_public()
    );
    // Made by the action, so the recorded world doesn't have it.
    let new = ObjectId::new(9_999);
    let ask = |hidden: bool, payload: ChoicePayload| PendingChoiceRequest {
        request_id: crate::choice::RequestId::new(0),
        chooser: P2,
        choice_type: payload.choice_type(),
        reason: ChoiceReason {
            cr: "CR 608.2d".into(),
            source: None,
        },
        min: 0,
        max: 9,
        hidden,
        reveal_to: vec![],
        default_on_timeout: R::PassPriority,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max: 9,
            rule: ValidatorRule::Payload,
        }),
        payload,
    };
    let from = |candidates: &[ObjectId]| ChoicePayload::SelectObjectsFromZone {
        candidates: candidates.to_vec(),
    };
    let pick = |objects: &[ObjectId]| R::SubmitObjectSelection {
        objects: objects.to_vec(),
    };
    let modes = |hidden| {
        ask(
            hidden,
            ChoicePayload::ChooseModes {
                labels: vec![],
                repeats_allowed: false,
                mode_costs: vec![],
            },
        )
    };
    let mode = |n| R::SelectModes { modes: vec![n] };
    let priority = |cr: &str| {
        let mut q = ask(
            true,
            ChoicePayload::PriorityAction {
                can_pass: true,
                can_propose_shortcut: false,
                actions: vec![],
            },
        );
        q.reason.cr = cr.into();
        q
    };
    let cast = |object, mode: &str| R::InitiateCast {
        object,
        face_index: 0,
        cast_mode: mode.into(),
    };
    let special = |object, kind: &str| R::SpecialAction {
        object,
        kind: kind.into(),
    };
    let pay = |n| R::PayCosts {
        auto_pay: false,
        methods: vec![(0, vec![n])],
        mana_abilities: vec![],
    };
    let order = |top: &[ObjectId]| R::SubmitOrdering {
        top: top.to_vec(),
        bottom: vec![],
        graveyard: vec![],
    };
    let cards = |cards: &[ObjectId]| ChoicePayload::OrderCards {
        cards: cards.to_vec(),
        destinations: vec![],
    };
    let costs = |objects: &[ObjectId]| ChoicePayload::PayManaAndCosts {
        locked_total: String::new(),
        methods: vec![("DISCARD".into(), objects.to_vec())],
        mana_abilities: vec![],
        auto_pay: false,
        optional: false,
        cancellable: false,
    };
    let pregame = |eligible: &[ObjectId]| ChoicePayload::PregameAction {
        eligible: eligible.to_vec(),
    };
    let begin = |objects: &[ObjectId]| R::SubmitPregame {
        objects: objects.to_vec(),
    };
    let normal = priority("CR 117.3");
    let window = priority("CR 734.1");
    let table = [
        // Which cards, and how many.
        (ask(false, from(&[a, b])), pick(&[a]), pick(&[b]), true),
        (ask(false, from(&[a, b])), pick(&[a]), pick(&[a, b]), true),
        (
            ask(false, from(&[seen, b])),
            pick(&[seen]),
            pick(&[b]),
            true,
        ),
        (
            ask(false, from(&[seen, new])),
            pick(&[seen]),
            pick(&[new]),
            true,
        ),
        (ask(false, from(&[seen])), pick(&[seen]), pick(&[]), false),
        (ask(true, from(&[seen])), pick(&[seen]), pick(&[]), true),
        (
            ask(false, cards(&[a, b])),
            order(&[a, b]),
            order(&[b, a]),
            true,
        ),
        (ask(false, costs(&[a, b])), pay(a), pay(b), true),
        (ask(false, costs(&[seen])), pay(seen), pay(new), false),
        (ask(false, pregame(&[a, b])), begin(&[a]), begin(&[b]), true),
        (modes(true), mode(0), mode(1), true),
        (modes(false), mode(0), mode(1), false),
        // With priority the menu is hidden, but not what they do.
        (normal.clone(), R::PassPriority, cast(a, "NORMAL"), false),
        (normal.clone(), cast(a, "NORMAL"), cast(b, "NORMAL"), false),
        (normal.clone(), cast(a, "MORPH"), cast(b, "MORPH"), true),
        (
            normal.clone(),
            cast(a, "DISGUISE"),
            cast(b, "DISGUISE"),
            true,
        ),
        (
            normal.clone(),
            special(a, "FORETELL"),
            special(b, "FORETELL"),
            true,
        ),
        (normal, special(a, "SUSPEND"), special(b, "SUSPEND"), false),
        (window.clone(), R::PassPriority, cast(a, "MORPH"), true),
        (window, R::PassPriority, cast(a, "SEARCH"), false),
    ];
    for (n, (q, first, other, secret)) in table.iter().enumerate() {
        let part = |q: &PendingChoiceRequest, viewers: &[PlayerId], given| {
            [first, other].map(|a| sampled_part(&w, viewers, given, &[(q, a.clone())]))
        };
        let equal = |[a, b]: [Vec<u8>; 2]| a == b;
        assert_eq!(equal(part(q, &[P1], true)), *secret, "{n}");
        // Not of an answer that was given in the fork itself, or by the viewer.
        assert!(!equal(part(q, &[P1], false)), "{n}");
        assert!(!equal(part(q, &[P2], true)), "{n}");
        // One viewer who isn't told is enough.
        assert_eq!(equal(part(q, &[P1, P2], true)), *secret, "{n}");
        let mut shown = q.clone();
        shown.reveal_to = vec![P1];
        assert!(!equal(part(&shown, &[P1], true)), "{n}");
        // CR 724.4. Who controls player 2 sees what they do.
        let mut control = w.clone();
        control.play.control.add_control_effect(P2, P1);
        control.play.control.begin_turn(P2);
        let [x, y] = [first, other].map(|a| sampled_part(&control, &[P1], true, &[(q, a.clone())]));
        assert_ne!(x, y, "{n}");
        // Who gave it, and that it was given.
        if *secret {
            let mut by_another = q.clone();
            by_another.chooser = PlayerId::new(3);
            let parts = [q, &by_another].map(|q| part(q, &[P1], true));
            assert_ne!(parts[0], parts[1], "{n}");
        }
        let one = (q, first.clone());
        let twice = sampled_part(&w, &[P1], true, &[one.clone(), one]);
        assert_ne!(twice, part(q, &[P1], true)[0], "{n}");
    }
}

/// REQ-API-004, REQ-NFR-006. Of the answers that wait behind an edit, a fork tells those that
/// weren't given in the match, and how many were. Everything else is written as in a match.
#[test]
fn req_api_004_fork_tells_its_own_answers_behind_an_edit() {
    use super::play::{OpenAction, SampledOpen};
    use ChoiceResponse::{No, Yes};
    let (mut w, _) = world(1, 0);
    let mut part =
        |answers: &[ChoiceResponse], given, settle, back: bool, left: &[(u64, PlayerId)]| {
            let movement = back.then_some(SandboxCommand::RewindToSnapshot { ticks: 1 });
            w.play.sampled_open = Some(SampledOpen {
                viewers: BTreeSet::from([P1]),
                asked: vec![],
            });
            w.play.open = OpenAction {
                answers: vec![],
                departures: left.to_vec(),
                edits: vec![Intervention {
                    movement,
                    settle,
                    answers: answers.to_vec(),
                    given,
                }],
            };
            let mut out = Vec::new();
            w.play.encode_open(&w, &mut out);
            out
        };
    let first = part(&[Yes, Yes], 1, true, false, &[]);
    assert_eq!(first, part(&[No, Yes], 1, true, false, &[]));
    let others = [
        part(&[Yes, No], 1, true, false, &[]),
        part(&[Yes], 1, true, false, &[]),
        part(&[Yes, Yes], 2, true, false, &[]),
        part(&[Yes, Yes], 1, false, false, &[]),
        part(&[Yes, Yes], 1, true, true, &[]),
        part(&[Yes, Yes], 1, true, false, &[(1, P2)]),
    ];
    let all: BTreeSet<_> = others.iter().chain([&first]).collect();
    assert_eq!(all.len(), 7);
}
