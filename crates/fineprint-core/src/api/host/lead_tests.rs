// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Events, triggers, last known information and combat removal on the live host (#384):
//! REQ-EVENT-002, REQ-FMT-003, REQ-DSL-003, REQ-DSL-010, REQ-TURN-002, REQ-TEST-001.
use super::super::test_support::{P1, P2, defs};
use super::environment::context;
use super::host_tests::{with_choices, world};
use super::*;
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::permanent::AttachTarget;
use crate::resolve::EntryKind;
use crate::view::Holder;
use fineprint_base::ids::{EffectId, Timestamp};
use fineprint_dsl::ability::{RuleKind, TriggeredAbilityAST};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

const P3: PlayerId = PlayerId::new(3);

fn decode<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("decodes")
}

/// A deterministic sequence of numbers below its argument.
fn random(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |n| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).expect("small")
    }
}

/// Creates a card owned by `owner` with the given types and abilities.
fn create(
    w: &mut World,
    owner: PlayerId,
    kind: ZoneKind,
    types: &[&str],
    abilities: Value,
) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    let mut def = defs().remove(0);
    def.faces[0].card_types = types.iter().map(|t| (*t).to_owned()).collect();
    def.faces[0].abilities = decode(abilities);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(kind))
        .expect("object");
    w.game
        .stamp_object(id, crate::layers::StampReason::EntersZone)
        .expect("stamp");
    if kind == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 1).expect("enters");
    }
    id
}

fn creature(w: &mut World, owner: PlayerId) -> ObjectId {
    create(w, owner, ZoneKind::Battlefield, &["Creature"], json!([]))
}

/// `seats` players with a few library cards each and an empty battlefield, on P2's turn.
fn table(seats: usize) -> World {
    let (mut w, _) = world(0, 0);
    while w.game.turn_order().len() < seats {
        w.game.add_player(20).expect("player");
    }
    w.zones = Zones::new(w.game.turn_order(), Default::default());
    w.permanents = Permanents::new();
    w.game.set_active_player(Some(P2)).expect("active");
    w.game.set_turn_number(1);
    for p in w.game.turn_order().to_vec() {
        for _ in 0..4 {
            create(&mut w, p, ZoneKind::Library, &["Creature"], json!([]));
        }
    }
    w
}

// ---------------------------------------------------------------------------------------------
// Decision 1: attachments when a player leaves.

/// The links reported as ended, in order.
fn ended(w: &World) -> Vec<(ObjectId, Holder)> {
    crate::api::domain::collect(w, 0, w.play.domain.clone(), Vec::new())
        .into_iter()
        .filter_map(|e| match e {
            Domain::AttachmentChanged {
                attachment,
                from: Some(from),
                to: None,
            } => Some((attachment, from)),
            _ => None,
        })
        .collect()
}

fn unattached_ability(subject: Value) -> TriggeredAbilityAST {
    decode(json!({"kind":"TRIGGERED","abilityId":"u",
        "trigger":{"mode":"EVENT","event":{"kind":"UNATTACHED","subject":subject}},
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}))
}

/// Every player's watcher of any attachment that becomes unattached.
fn watch(w: &mut World, source: ObjectId) {
    for controller in [P1, P2, P3] {
        w.play.injected.push(crate::triggers::TriggerRegistration {
            source,
            controller,
            ability: unattached_ability(json!({"pred":"IS_PERMANENT"})),
        });
    }
}

fn waiting_for(w: &World, p: PlayerId) -> usize {
    let waiting = w.play.waiting.iter();
    waiting.filter(|(t, _)| t.controller == p).count()
}

/// REQ-EVENT-002, REQ-FMT-003; CR 701.3d, 603.10c, 800.4a, 800.4d: a departure reports each link
/// that it ends once, to the remaining players' abilities only, naming the old host.
#[test]
fn req_fmt_003_departure_reports_each_ended_link_once() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        HostLeft,
        HostIsPlayer,
        AttachmentLeft,
        BothLeft,
        ExiledAttachment,
        ExiledAttachmentOfPlayer,
    }
    use Case::*;
    for case in [
        HostLeft,
        HostIsPlayer,
        AttachmentLeft,
        BothLeft,
        ExiledAttachment,
        ExiledAttachmentOfPlayer,
    ] {
        let mut w = table(3);
        let watcher = creature(&mut w, P2);
        watch(&mut w, watcher);
        let (attachment, host) = match case {
            HostLeft => (P2, Some(P1)),
            HostIsPlayer => (P2, None),
            AttachmentLeft => (P1, Some(P2)),
            BothLeft => (P1, Some(P1)),
            ExiledAttachment => (P2, Some(P2)),
            ExiledAttachmentOfPlayer => (P2, None),
        };
        let attachment = creature(&mut w, attachment);
        let host = match host {
            Some(p) => AttachTarget::Permanent(creature(&mut w, p)),
            None => AttachTarget::Player(P1),
        };
        if matches!(case, ExiledAttachment | ExiledAttachmentOfPlayer) {
            // The departing player controls it without owning it.
            w.permanents
                .set_controller(attachment, P1, 1)
                .expect("control");
        }
        w.permanents.attach(attachment, host).expect("attach");
        w.lose_seat(P1).expect("exit");
        let host = match host {
            AttachTarget::Permanent(o) | AttachTarget::Card(o) => Holder::Object(o),
            AttachTarget::Player(p) => Holder::Player(p),
        };
        assert_eq!(ended(&w), [(attachment, host)], "{case:?}");
        assert_eq!(
            [P1, P2, P3].map(|p| waiting_for(&w, p)),
            [0, 1, 1],
            "{case:?}"
        );
        assert_eq!(w.permanents.attached_to(attachment), None);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, REQ-SBA-001; CR 701.3d, 704.5m, 800.4a: losing as a state-based
/// action reports the same links, and the later state-based action that puts the Aura of the
/// departed player into a graveyard reports nothing again.
#[test]
fn req_fmt_003_state_based_loss_reports_links_once() {
    let mut w = table(3);
    let [aura, equipment] =
        [("Enchantment", "Aura"), ("Artifact", "Equipment")].map(|(kind, subtype)| {
            let id = create(&mut w, P2, ZoneKind::Battlefield, &[kind], json!([]));
            let card = w.zones.object(id).expect("object").card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("card");
            def.faces[0].subtypes = vec![subtype.into()];
            id
        });
    w.permanents
        .attach(aura, AttachTarget::Player(P1))
        .expect("attach");
    let host = creature(&mut w, P1);
    w.permanents
        .attach(equipment, AttachTarget::Permanent(host))
        .expect("attach");
    w.game.player_mut(P1).expect("player").set_life(0);
    with_choices(w, |w, c| {
        for _ in 0..3 {
            w.sba_pass(c).expect("pass");
        }
        assert!(w.has_lost(P1));
        assert_eq!(
            ended(w),
            [
                (equipment, Holder::Object(host)),
                (aura, Holder::Player(P1)),
            ]
        );
        assert!(w.zones.object(aura).is_none(), "CR 704.5m");
    });
}

/// REQ-FMT-003; CR 702.26k: a phased-out permanent that leaves with its owner reports nothing.
#[test]
fn req_fmt_003_phased_out_links_are_silent() {
    for (attachment, host) in [(P1, P2), (P2, P1), (P1, P1)] {
        let mut w = table(3);
        let watcher = creature(&mut w, P2);
        watch(&mut w, watcher);
        let attachment = creature(&mut w, attachment);
        let host = creature(&mut w, host);
        w.permanents
            .attach(attachment, AttachTarget::Permanent(host))
            .expect("attach");
        for id in [attachment, host] {
            w.permanents.set_phased_out(id, true).expect("phase");
        }
        w.lose_seat(P1).expect("exit");
        assert_eq!(ended(&w), []);
        assert!(w.play.waiting.is_empty());
    }
}

/// REQ-EVENT-002, REQ-FMT-003; CR 603.10c: the ability of an attachment looks back to the board
/// before the departure, where it was still attached; its other host is not named.
#[test]
fn req_event_002_departure_unattachment_looks_back() {
    let mut w = table(3);
    let equipment = creature(&mut w, P2);
    let host = creature(&mut w, P1);
    let other = creature(&mut w, P2);
    w.permanents
        .attach(equipment, AttachTarget::Permanent(host))
        .expect("attach");
    // Triggers when an attachment of a creature that P1 controls becomes unattached. Only the
    // board before the departure has one.
    let look_back = json!({"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"SELF"},
        {"pred":"COMPARE","cmp":"EQ","rhs":{"LITERAL":1},
            "lhs":{"COUNT":{"pred":"SAME_AS","ref":"EQUIPPED"}}}]});
    for source in [equipment, other] {
        w.play.injected.push(crate::triggers::TriggerRegistration {
            source,
            controller: P2,
            ability: unattached_ability(look_back.clone()),
        });
    }
    w.lose_seat(P1).expect("exit");
    let sources: Vec<_> = w.play.waiting.iter().map(|(t, _)| t.source).collect();
    assert_eq!(sources, [Some(equipment)]);
}

/// REQ-FMT-003, REQ-EVENT-002, REQ-CORE-006; CR 701.3d, 800.4a: over many boards, with one or two
/// players leaving at once, every link that the departure ends is reported exactly once, every
/// other link stays, and the reports name the host from before.
#[test]
fn req_fmt_003_every_ended_link_is_reported_once_on_any_board() {
    let mut next = random(0x9e37_79b9);
    let players = [P1, P2, P3, PlayerId::new(4)];
    let mut total = 0;
    for _ in 0..200 {
        let mut w = table(4);
        w.play.suppress_triggers = next(4) == 0;
        let ids: Vec<_> = (0..8).map(|_| creature(&mut w, players[next(4)])).collect();
        for &id in &ids {
            if next(4) == 0 {
                w.permanents
                    .set_controller(id, players[next(4)], 1)
                    .expect("control");
            }
            // Links that would form a cycle are refused.
            let _ = w.permanents.attach(
                id,
                match next(10) {
                    n @ 0..4 => AttachTarget::Player(players[n]),
                    _ => AttachTarget::Permanent(ids[next(8)]),
                },
            );
        }
        let before: BTreeMap<_, _> = ids
            .iter()
            .filter_map(|&id| Some((id, w.permanents.attached_to(id)?)))
            .collect();
        for &p in &players[..=next(2)] {
            w.game
                .player_mut(p)
                .expect("player")
                .set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
        w.departures().expect("exit");
        let mut expected: Vec<_> = before
            .iter()
            .filter(|(id, host)| w.permanents.attached_to(**id) != Some(**host))
            .map(|(&id, &host)| {
                (
                    id,
                    match host {
                        AttachTarget::Permanent(o) | AttachTarget::Card(o) => Holder::Object(o),
                        AttachTarget::Player(p) => Holder::Player(p),
                    },
                )
            })
            .collect();
        let mut reported = ended(&w);
        expected.sort_unstable_by_key(|(id, _)| *id);
        reported.sort_unstable_by_key(|(id, _)| *id);
        assert_eq!(reported, expected);
        for (id, host) in &before {
            let gone = match host {
                AttachTarget::Player(p) => w.has_lost(*p),
                AttachTarget::Permanent(o) => w.permanents.get(*o).is_none(),
                AttachTarget::Card(o) => w.zones.object(*o).is_none(),
            };
            let ended = gone || w.permanents.get(*id).is_none();
            assert_eq!(ended, w.permanents.attached_to(*id).is_none());
        }
        total += expected.len();
    }
    assert!(total > 100);
}

// ---------------------------------------------------------------------------------------------
// Decision 2: ATTR on an object that has gone.

fn gain(amount: Value) -> Instruction {
    decode(json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount}))
}

/// The power of what `reference` names.
fn power(mut reference: Value) -> Value {
    reference["attr"] = json!("POWER");
    json!({ "ATTR": reference })
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).expect("player").life()
}

fn leave(w: &mut World, id: ObjectId, to: ZoneKind) -> ObjectId {
    w.move_card(id, to, None, crate::events::ZoneChangeCause::Other)
        .expect("move")
}

/// A creature whose last known power, 5, is not the power of the card (2).
fn grown(w: &mut World, owner: PlayerId) -> ObjectId {
    let id = creature(w, owner);
    w.execute_one(GameEvent::AddCounters {
        target: crate::events::CounterTarget::Object(id),
        kind: "+1/+1".into(),
        amount: 3,
    })
    .expect("counters");
    assert_eq!(w.object(id).expect("creature").power, Some(5));
    id
}

fn read(w: &World, ctx: &EvalContext, value: Value) -> i64 {
    let mut ctx = ctx.clone();
    ctx.bindings
        .insert(crate::interp::CARRYING_OUT.into(), vec![]);
    w.install_links(&mut ctx);
    crate::interp::eval_value(w, &ctx, &decode(value)).expect("value")
}

/// REQ-DSL-003; CR 608.2h, 400.7: `ATTR` through a target, a bound variable or a choice reads
/// the last known information of an object that has gone to any zone, never the new object; an
/// empty slot (CR 608.2b) and an object without information give 0.
#[test]
fn req_dsl_003_attr_reads_the_last_known_information() {
    for to in [
        ZoneKind::Library,
        ZoneKind::Hand,
        ZoneKind::Graveyard,
        ZoneKind::Exile,
    ] {
        let mut w = table(2);
        let source = creature(&mut w, P1);
        let gone = grown(&mut w, P1);
        let stays = grown(&mut w, P1);
        let new = leave(&mut w, gone, to);
        assert_eq!(w.object(new).expect("card").power, Some(2));
        let object = |id| Referent::Object(id);
        let mut ctx = context(P1, source);
        ctx.targets = vec![Some(object(gone)), None, Some(object(ObjectId::new(9_999)))];
        ctx.bindings
            .insert("$all".into(), vec![object(gone), object(stays)]);
        ctx.chosen
            .insert("pick".into(), crate::interp::ChosenValue::Object(gone));
        for (reference, expected) in [
            (json!({"ref":"TARGET","slot":0}), 5),
            (json!({"ref":"TARGET","slot":1}), 0),
            (json!({"ref":"TARGET","slot":2}), 0),
            (json!({"ref":"BOUND","var":"$all"}), 10),
            (json!({"ref":"CHOSEN","key":"pick"}), 5),
        ] {
            assert_eq!(
                read(&w, &ctx, power(reference.clone())),
                expected,
                "{reference} {to:?}"
            );
        }
        // Only information: an action does nothing to the object that has gone or its card.
        let target = json!({"ref":"TARGET","slot":0});
        with_choices(w, |w, c| {
            for action in [
                json!({"op":"PUT_COUNTERS","objects":target,"kind":"+1/+1","count":{"LITERAL":1}}),
                json!({"op":"DESTROY","objects":target}),
                json!({"op":"MOVE","objects":target,"toZone":"EXILE"}),
            ] {
                w.instruction(c, &ctx, &decode(action)).expect("nothing");
            }
            assert!(w.zones.object(new).is_some());
            assert_eq!(w.events.markers().counter(new, "+1/+1"), 0);
        });
    }
}

/// REQ-DSL-003; CR 608.2h, 113.7a: the source itself, also from a hidden zone.
#[test]
fn req_dsl_003_attr_self_reads_the_old_object() {
    let mut w = table(2);
    let source = grown(&mut w, P1);
    leave(&mut w, source, ZoneKind::Hand);
    let ctx = context(P1, source);
    assert_eq!(read(&w, &ctx, power(json!({"ref":"SELF"}))), 5);
    assert_eq!(read(&w, &ctx, power(json!({"ref":"SOURCE_LKI"}))), 5);
}

/// REQ-DSL-003, REQ-CORE-007; CR 608.2h: a remembered object that has gone still gives its last
/// known information through REMEMBERED, LINKED and CHOSEN; one still there is the choice.
#[test]
fn req_dsl_003_attr_of_a_remembered_object() {
    let mut w = table(2);
    let source = creature(&mut w, P1);
    let gone = grown(&mut w, P1);
    let ctx = context(P1, source);
    with_choices(w, |w, c| {
        let remember = |object: ObjectId| {
            let mut ctx = ctx.clone();
            ctx.targets = vec![Some(Referent::Object(object))];
            let i: Instruction = decode(json!({"op":"REMEMBER","into":"LINKED","key":"seen",
                "objects":{"ref":"TARGET","slot":0}}));
            (ctx, i)
        };
        let (first, i) = remember(gone);
        w.instruction(c, &first, &i).expect("remember");
        let begin = |w: &mut World| {
            let log = w.events.log().len();
            w.play.hooks.flow.begin_resolution(log);
        };
        begin(w);
        leave(w, gone, ZoneKind::Library);
        for reference in [
            json!({"ref":"REMEMBERED","key":"seen"}),
            json!({"ref":"LINKED","linkId":"seen"}),
            json!({"ref":"CHOSEN","key":"seen"}),
        ] {
            assert_eq!(read(w, &ctx, power(reference.clone())), 5, "{reference}");
        }
        // It names nothing for an action.
        let count = json!({"COUNT":{"ref":"LINKED","linkId":"seen"}});
        assert_eq!(read(w, &ctx, count.clone()), 0);
        let there = creature(w, P1);
        let (second, i) = remember(there);
        w.instruction(c, &second, &i).expect("remember");
        assert_eq!(read(w, &ctx, count), 1);
        assert_eq!(
            read(w, &ctx, power(json!({"ref":"LINKED","linkId":"seen"}))),
            7
        );
        assert_eq!(
            read(w, &ctx, power(json!({"ref":"CHOSEN","key":"seen"}))),
            2
        );
        // CR 607.2a, 604.7. The next resolution, or a read outside one, no longer refers to the
        // card that has gone through the link. A remembered object does not depend on that.
        for inside in [true, false] {
            begin(w);
            if !inside {
                w.play.hooks.flow.end_resolution();
            }
            for (reference, expected) in [
                (json!({"ref":"LINKED","linkId":"seen"}), 2),
                (json!({"ref":"REMEMBERED","key":"seen"}), 7),
            ] {
                assert_eq!(read(w, &ctx, power(reference)), expected, "{inside}");
            }
        }
        // Nor does the context of anything but an instruction, such as the text of a rule.
        begin(w);
        leave(w, there, ZoneKind::Library);
        let mut other = ctx.clone();
        w.install_links(&mut other);
        let linked = decode(power(json!({"ref":"LINKED","linkId":"seen"})));
        assert_eq!(crate::interp::eval_value(w, &other, &linked), Ok(0));
        assert_eq!(
            read(w, &ctx, power(json!({"ref":"LINKED","linkId":"seen"}))),
            2
        );
    });
}

/// REQ-DSL-003, REQ-EVENT-002; CR 603.7c, 608.2h: a delayed trigger reads what it captured,
/// also when the object had gone before the capture.
#[test]
fn req_dsl_003_delayed_capture_reads_last_known_information() {
    for gone_first in [false, true] {
        let mut w = table(2);
        w.game.set_active_player(Some(P1)).expect("active");
        let source = creature(&mut w, P1);
        let id = grown(&mut w, P1);
        let mut ctx = context(P1, source);
        ctx.targets = vec![Some(Referent::Object(id))];
        if gone_first {
            leave(&mut w, id, ZoneKind::Hand);
        }
        with_choices(w, |w, c| {
            let delayed = decode(json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER"}},
                "captures":{"$it":{"ref":"TARGET","slot":0}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                    "amount":power(json!({"ref":"BOUND","var":"$it"}))}]}));
            w.instruction(c, &ctx, &delayed).expect("delayed");
            if !gone_first {
                leave(w, id, ZoneKind::Hand);
            }
            w.expire_effects(ExpiryPoint::BeginStep(Step::Upkeep))
                .expect("upkeep");
            w.place_triggers(&[P1, P2], c).expect("stack");
            w.resolve_top(c).expect("resolve");
            assert_eq!(life(w, P1), 25, "{gone_first}");
        });
    }
}

/// An attachment of P1 with one triggered and one activated ability that read its host.
fn equipment(w: &mut World, reference: &str) -> ObjectId {
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
        "amount":power(json!({"ref":reference}))});
    create(
        w,
        P1,
        ZoneKind::Battlefield,
        &["Artifact"],
        json!([
            {"kind":"TRIGGERED","abilityId":"dies",
                "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":reference}}},
                "effect":[gain]},
            {"kind":"ACTIVATED","abilityId":"use","cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[gain]},
            {"kind":"ACTIVATED","abilityId":"destroy","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
                "effect":[{"op":"DESTROY","objects":{"ref":reference}}, gain]}
        ]),
    )
}

/// REQ-DSL-003, REQ-EVENT-002; CR 608.2h, 113.7a: the object that the source was attached to
/// when the ability triggered, was activated or began to resolve.
#[test]
fn req_dsl_003_attr_of_the_former_host() {
    for reference in ["ENCHANTED", "EQUIPPED", "ATTACHED_TO"] {
        let begin = || {
            let mut w = table(2);
            w.game.set_active_player(Some(P1)).expect("active");
            w.begin_turn(P1).expect("turn");
            w.begin_phase(Phase::PrecombatMain).expect("main");
            let item = equipment(&mut w, reference);
            let host = grown(&mut w, P1);
            w.permanents
                .attach(item, AttachTarget::Permanent(host))
                .expect("attach");
            (w, item, host)
        };
        let activate = |item, ability: &str| ChoiceResponse::Activate {
            object: item,
            ability_id: ability.into(),
        };
        let (w, _, host) = begin();
        with_choices(w, |w, c| {
            leave(w, host, ZoneKind::Graveyard);
            w.place_triggers(&[P1, P2], c).expect("stack");
            w.resolve_top(c).expect("resolve");
            assert_eq!(life(w, P1), 25, "triggered {reference}");
        });
        let (w, item, host) = begin();
        with_choices(w, |w, c| {
            w.take_action(P1, &activate(item, "use"), c).expect("use");
            leave(w, host, ZoneKind::Hand);
            w.resolve_top(c).expect("resolve");
            assert_eq!(life(w, P1), 25, "activated {reference}");
            // The ability of an attachment that is attached to nothing names nothing.
            w.take_action(P1, &activate(item, "use"), c).expect("use");
            w.resolve_top(c).expect("resolve");
            assert_eq!(life(w, P1), 25, "stale {reference}");
        });
        let (w, item, _) = begin();
        with_choices(w, |w, c| {
            w.take_action(P1, &activate(item, "destroy"), c)
                .expect("destroy");
            // It moves to another host before the ability resolves.
            let other = creature(w, P1);
            w.permanents
                .attach(item, AttachTarget::Permanent(other))
                .expect("attach");
            w.resolve_top(c).expect("resolve");
            assert!(w.zones.object(other).is_none());
            assert_eq!(life(w, P1), 22, "destroyed {reference}");
        });
        let (w, item, host) = begin();
        with_choices(w, |w, c| {
            w.take_action(P1, &activate(item, "use"), c).expect("use");
            leave(w, item, ZoneKind::Graveyard);
            assert!(w.zones.object(host).is_some());
            w.resolve_top(c).expect("resolve");
            assert_eq!(life(w, P1), 25, "source gone {reference}");
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Decision 3: copies of one state trigger, and waiting triggers.

/// Grants `ability` to `id` with a resolved effect of the given timestamp.
fn grant(w: &mut World, id: ObjectId, ability: &Value, timestamp: Timestamp) -> EffectId {
    use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
    w.game
        .register_effect(
            ContinuousEffect {
                source: Some(id),
                controller: P1,
                origin: EffectOrigin::Resolved,
                timestamp,
                layer: fineprint_dsl::ability::Layer::L6,
                is_cda: false,
                affected: Affected::Objects([id].into()),
                modification: LayerModification::AddAbility(decode(ability.clone())),
            },
            None,
        )
        .expect("grant")
}

fn state_trigger() -> Value {
    json!({"kind":"TRIGGERED","abilityId":"t",
        "trigger":{"mode":"STATE","state":{"pred":"COMPARE","cmp":"EQ",
            "lhs":{"LITERAL":0},"rhs":{"LITERAL":0}}},
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})
}

/// Puts the triggers on the stack and returns the new entries with their ability ids.
fn stack(w: &mut World, c: &mut ChoiceContext<'_>) -> Vec<(ObjectId, String)> {
    let old: Vec<_> = w.play.stack.iter().map(|e| e.id).collect();
    w.place_triggers(&[P1, P2], c).expect("stack");
    w.play
        .stack
        .iter()
        .filter(|e| !old.contains(&e.id))
        .map(|e| match &e.kind {
            EntryKind::Triggered(t) => (e.id, t.ability_id.clone()),
            _ => panic!("trigger"),
        })
        .collect()
}

/// REQ-EVENT-002; CR 603.8, 113.2c: with two granted copies of one state trigger, an instance on
/// the stack holds back only its own copy, whichever copy comes or goes and in either order.
#[test]
fn req_event_002_state_trigger_copies_are_independent() {
    for older_first in [true, false] {
        for remove_older in [true, false] {
            let mut w = table(2);
            let id = creature(&mut w, P1);
            let times = [(); 2].map(|()| w.game.stamp_resolved_effect().expect("time"));
            let (first, second) = if older_first { (0, 1) } else { (1, 0) };
            with_choices(w, |w, c| {
                let a = grant(w, id, &state_trigger(), times[first]);
                let on_stack = stack(w, c);
                assert_eq!(on_stack.len(), 1);
                assert_eq!(on_stack[0].1, "t");
                let b = grant(w, id, &state_trigger(), times[second]);
                // Only the new copy triggers, with the id that it is shown under.
                let next = stack(w, c);
                assert_eq!(next.len(), 1, "{older_first}");
                assert_eq!(next[0].1, if older_first { "t.instance.1" } else { "t" });
                assert_eq!(stack(w, c), []);
                let (removed, kept, own, other) = if remove_older == older_first {
                    (a, b, next[0].0, on_stack[0].0)
                } else {
                    (b, a, on_stack[0].0, next[0].0)
                };
                assert!(w.game.remove_effect(removed));
                assert_eq!(stack(w, c), []);
                // The instance of the copy that is gone leaves.
                w.pop_entry(other);
                assert_eq!(stack(w, c), [], "{older_first} {remove_older}");
                w.pop_entry(own);
                let again = stack(w, c);
                assert_eq!(again.len(), 1, "{older_first} {remove_older}");
                assert_eq!(again[0].1, "t");
                assert!(w.game.remove_effect(kept));
            });
        }
    }
}

/// REQ-EVENT-002; CR 603.8: a copy of a state trigger on the stack is not the ability that
/// triggered, so its departure does not let the state trigger again.
#[test]
fn req_event_002_copy_of_a_state_trigger_releases_nothing() {
    for granted in [false, true] {
        let mut w = table(2);
        let printed = if granted {
            json!([])
        } else {
            json!([state_trigger()])
        };
        let id = create(&mut w, P1, ZoneKind::Battlefield, &["Creature"], printed);
        if granted {
            let time = w.game.stamp_resolved_effect().expect("time");
            grant(&mut w, id, &state_trigger(), time);
        }
        with_choices(w, |w, c| {
            let [(original, _)] = stack(w, c)[..] else {
                panic!("one trigger")
            };
            let mut copy = w.play.stack.last().expect("entry").clone();
            copy.id = w.ids.issue().expect("id");
            let copied = copy.id;
            w.play.stack.push(copy);
            w.pop_entry(copied);
            assert_eq!(stack(w, c), []);
            w.pop_entry(original);
            assert_eq!(stack(w, c).len(), 1);
        });
    }
}

/// REQ-EVENT-002, REQ-CORE-006; CR 603.8, 113.2c: over random grants, losses, checks and
/// departures from the stack, the copies that trigger are exactly those without an instance.
#[test]
fn req_event_002_state_trigger_copies_over_random_changes() {
    let mut w = table(2);
    let id = creature(&mut w, P1);
    with_choices(w, |w, c| {
        let mut next = random(0x1234_5678_9abc);
        let mut times: Vec<_> = (0..60)
            .map(|_| w.game.stamp_resolved_effect().expect("time"))
            .collect();
        let mut copies: Vec<EffectId> = Vec::new();
        let mut busy: Vec<(ObjectId, String)> = Vec::new();
        let key = |e: EffectId| format!("t@effect.{}", e.get());
        for step in 0..160 {
            match next(4) {
                0 if copies.len() < 4 && !times.is_empty() => {
                    let time = times.remove(next(times.len()));
                    copies.push(grant(w, id, &state_trigger(), time));
                }
                1 if !copies.is_empty() => {
                    let gone = copies.remove(next(copies.len()));
                    assert!(w.game.remove_effect(gone));
                }
                2 if !busy.is_empty() => {
                    let (entry, _) = busy.remove(next(busy.len()));
                    w.pop_entry(entry);
                }
                _ => {}
            }
            let new = stack(w, c);
            let mut keys: Vec<_> = new
                .into_iter()
                .map(|(entry, name)| (entry, w.limit_key(id, &name)))
                .collect();
            let mut expected: Vec<_> = copies
                .iter()
                .map(|&e| key(e))
                .filter(|k| busy.iter().all(|(_, b)| b != k))
                .collect();
            expected.sort();
            let mut triggered: Vec<_> = keys.iter().map(|(_, k)| k.clone()).collect();
            triggered.sort();
            assert_eq!(triggered, expected, "step {step}");
            busy.append(&mut keys);
        }
    });
}

/// REQ-EVENT-002; CR 603.3, 113.2c, 113.7a: a waiting trigger keeps the effect that it had when
/// it triggered, although other copies with its id come and go before it is put on the stack.
#[test]
fn req_event_002_waiting_trigger_keeps_its_body() {
    let body = |n: i64| {
        json!({"kind":"TRIGGERED","abilityId":"t",
            "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED",
                "subject":{"players":"ALL_PLAYERS"}}},
            "effect":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]})
    };
    for remove_older in [true, false] {
        let mut w = table(2);
        let id = creature(&mut w, P1);
        let times = [(); 3].map(|()| w.game.stamp_resolved_effect().expect("time"));
        let older = grant(&mut w, id, &body(1), times[1]);
        let newer = grant(&mut w, id, &body(3), times[2]);
        with_choices(w, |w, c| {
            w.instruction(c, &context(P1, id), &gain(json!({"LITERAL":1})))
                .expect("gain");
            assert_eq!(w.play.waiting.len(), 2);
            assert!(
                w.game
                    .remove_effect(if remove_older { older } else { newer })
            );
            grant(w, id, &body(9), times[0]);
            assert_eq!(stack(w, &mut ChoiceContext::auto_default()).len(), 2);
            for _ in 0..2 {
                w.resolve_top(c).expect("resolve");
            }
            assert_eq!(life(w, P1), 17);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Decision 4: references inside a Filter of a resolved effect.

/// Applies a rule effect with this `objects` filter and returns the rule.
fn rule(
    w: &mut World,
    c: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    predicate: Value,
) -> crate::layers::RuleEntry {
    let i = decode(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"PROHIBITION","action":"TRANSFORM",
            "objects":predicate}]}));
    w.instruction(c, ctx, &i).expect("apply");
    let rules = w.live_rules().expect("rules");
    rules
        .entries(RuleKind::Prohibition)
        .last()
        .expect("rule")
        .clone()
}

/// The permanents that the rule covers, by both ways to read it.
fn covered(w: &World, entry: &crate::layers::RuleEntry) -> Vec<ObjectId> {
    let ids: Vec<_> = w
        .permanents
        .ids()
        .into_iter()
        .filter(|&id| w.combat_selects(entry, "objects", id))
        .collect();
    let views: Vec<_> = w
        .permanents
        .ids()
        .into_iter()
        .filter(|&id| w.covers(entry, &w.object(id).expect("view")))
        .collect();
    assert_eq!(ids, views);
    ids
}

/// REQ-DSL-010, REQ-LAYER-005; CR 608.2h, 611.2c: references to objects are fixed when the
/// effect is applied. The object fixed there matches nothing once it is gone, and a reference
/// that names nothing matches nothing, also under NOT, where every object then matches.
#[test]
fn req_dsl_010_filter_object_references_are_fixed() {
    let mut w = table(3);
    let [source, a, b] = [(); 3].map(|()| creature(&mut w, P1));
    let mut ctx = context(P1, source);
    ctx.targets = vec![Some(Referent::Object(a)), None];
    ctx.bindings.insert(
        "$two".into(),
        vec![Referent::Object(a), Referent::Object(b)],
    );
    w.permanents
        .attach(source, AttachTarget::Permanent(b))
        .expect("attach");
    let same = |mut reference: Value| {
        reference["pred"] = json!("SAME_AS");
        reference
    };
    let not = |p: Value| json!({"op":"NOT","condition":p});
    with_choices(w, |w, c| {
        let target = rule(w, c, &ctx, same(json!({"ref":"TARGET","slot":0})));
        let others = rule(w, c, &ctx, not(same(json!({"ref":"TARGET","slot":0}))));
        let none = rule(w, c, &ctx, same(json!({"ref":"TARGET","slot":1})));
        let all = rule(w, c, &ctx, not(same(json!({"ref":"TARGET","slot":1}))));
        let two = rule(w, c, &ctx, same(json!({"ref":"BOUND","var":"$two"})));
        let host = rule(w, c, &ctx, same(json!({"ref":"EQUIPPED"})));
        let own = rule(w, c, &ctx, not(same(json!({"ref":"SELF"}))));
        assert_eq!(covered(w, &target), [a]);
        assert_eq!(covered(w, &others), [source, b]);
        assert_eq!(covered(w, &none), []);
        assert_eq!(covered(w, &all), [source, a, b]);
        assert_eq!(covered(w, &two), [a, b]);
        assert_eq!(covered(w, &host), [b]);
        assert_eq!(covered(w, &own), [a, b]);
        // The attachment moves, the target leaves and comes back, and another creature enters.
        w.permanents
            .attach(source, AttachTarget::Permanent(a))
            .expect("attach");
        assert_eq!(covered(w, &host), [b]);
        let card = leave(w, a, ZoneKind::Exile);
        let back = leave(w, card, ZoneKind::Battlefield);
        let new = creature(w, P2);
        assert_eq!(covered(w, &target), []);
        assert_eq!(covered(w, &two), [b]);
        assert_eq!(covered(w, &others), [source, b, back, new]);
        assert_eq!(covered(w, &all), [source, b, back, new]);
    });
}

/// REQ-DSL-010; CR 608.2h, 611.2c: references to players are fixed, a group stays open, and the
/// filter covers the later objects of the fixed player.
#[test]
fn req_dsl_010_filter_player_references_are_fixed() {
    let mut w = table(3);
    let source = creature(&mut w, P1);
    let theirs = creature(&mut w, P2);
    let third = creature(&mut w, P3);
    let mut ctx = context(P1, source);
    ctx.targets = vec![Some(Referent::Player(P2)), None];
    ctx.that_player = Some(P3);
    let by = |player: Value| json!({"pred":"CONTROLLED_BY","player":player});
    with_choices(w, |w, c| {
        let target = rule(w, c, &ctx, by(json!({"ref":"TARGET","slot":0})));
        let owned = json!({"pred":"OWNED_BY","player":{"ref":"TARGET","slot":0}});
        let owned = rule(w, c, &ctx, owned);
        let nobody = rule(w, c, &ctx, by(json!({"ref":"TARGET","slot":1})));
        let that = rule(w, c, &ctx, by(json!({"ref":"THAT_PLAYER"})));
        let active = rule(w, c, &ctx, by(json!({"ref":"ACTIVE_PLAYER"})));
        let mine = rule(w, c, &ctx, by(json!({"ref":"CONTROLLER"})));
        let opponents = rule(w, c, &ctx, by(json!({"ref":"EACH_OPPONENT"})));
        let everyone = rule(w, c, &ctx, by(json!({"players":"ALL_PLAYERS"})));
        let controls = json!({"pred":"CONTROLS","player":{"ref":"TARGET","slot":0},
            "selector":{"pred":"CONTROLLED_BY","player":{"ref":"TARGET","slot":0}}});
        let controls = rule(w, c, &ctx, controls);
        assert_eq!(covered(w, &controls), [source, theirs, third]);
        w.game.set_active_player(Some(P3)).expect("active");
        let later = creature(w, P2);
        assert_eq!(covered(w, &target), [theirs, later]);
        assert_eq!(covered(w, &owned), [theirs, later]);
        assert_eq!(covered(w, &nobody), []);
        assert_eq!(covered(w, &that), [third]);
        assert_eq!(covered(w, &active), [theirs, later]);
        assert_eq!(covered(w, &mine), [source]);
        assert_eq!(covered(w, &opponents), [theirs, third, later]);
        assert_eq!(covered(w, &everyone), [source, theirs, third, later]);
    });
}

/// REQ-DSL-010, REQ-DSL-003; CR 608.2h: numbers read through a reference or X are fixed, also
/// inside MATH and COMPARE; a count of a filter stays live.
#[test]
fn req_dsl_010_filter_numbers_are_fixed() {
    let mut w = table(2);
    let source = creature(&mut w, P1);
    let big = grown(&mut w, P1);
    let mut ctx = context(P1, source);
    ctx.targets = vec![Some(Referent::Object(big)), Some(Referent::Player(P2))];
    ctx.x = Some(2);
    let target = || power(json!({"ref":"TARGET","slot":0}));
    let has = |cmp: &str, value: Value| json!({"pred":"POWER","cmp":cmp,"value":value});
    with_choices(w, |w, c| {
        let same = rule(w, c, &ctx, has("GE", target()));
        let x = rule(w, c, &ctx, has("EQ", json!("X")));
        let sum = json!({"MATH":{"op":"SUB","lhs":target(),"rhs":"X"}});
        let less = rule(w, c, &ctx, has("LT", sum));
        let lives = json!({"PLAYER_ATTR":{"ref":"TARGET","slot":1,"attr":"LIFE"}});
        let compare = json!({"pred":"COMPARE","cmp":"EQ","lhs":lives,"rhs":{"LITERAL":20}});
        let compare = rule(w, c, &ctx, compare);
        let empty = rule(
            w,
            c,
            &ctx,
            has("LE", power(json!({"ref":"TARGET","slot":7}))),
        );
        let live = rule(
            w,
            c,
            &ctx,
            has("GE", json!({"COUNT":{"pred":"IS_CREATURE"}})),
        );
        assert_eq!(covered(w, &same), [big]);
        assert_eq!(covered(w, &x), [source]);
        assert_eq!(covered(w, &less), [source]);
        assert_eq!(covered(w, &compare), [source, big]);
        assert_eq!(covered(w, &empty), []);
        assert_eq!(covered(w, &live), [source, big]);
        w.game.player_mut(P2).expect("player").set_life(3);
        leave(w, big, ZoneKind::Hand);
        let next = grown(w, P2);
        assert_eq!(covered(w, &same), [next]);
        assert_eq!(covered(w, &x), [source]);
        assert_eq!(covered(w, &less), [source]);
        assert_eq!(covered(w, &compare), [source, next]);
        creature(w, P2);
        assert_eq!(covered(w, &live), [next]);
    });
}

/// REQ-DSL-010, REQ-DSL-003; CR 608.2h: every place of a filter that can hold a reference or a
/// number read through one is fixed; what reads neither, and open groups, stay as written.
#[test]
fn req_dsl_010_every_nested_place_is_fixed() {
    let mut w = table(2);
    let source = grown(&mut w, P1);
    let mut ctx = context(P1, source);
    ctx.targets = vec![Some(Referent::Object(source)), Some(Referent::Player(P2))];
    let target = json!({"ref":"TARGET","slot":0});
    let player = json!({"ref":"TARGET","slot":1});
    let group = json!({"ref":"EACH_OPPONENT"});
    let number = |n: i64| json!({ "LITERAL": n });
    let count = |s: &Value| json!({ "COUNT": s });
    let link = |n: usize| json!({"ref":"LINKED","linkId":format!("fixed:{n}")});
    let compare = |v: Value| json!({"pred":"COMPARE","cmp":"EQ","lhs":v,"rhs":{"LITERAL":1}});
    let life = |r: &Value| json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":r}}});
    let cast = |r: &Value| json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":r}}});
    let died = |p: Value| json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":p}}});
    let controlled = |r: &Value| json!({"pred":"CONTROLLED_BY","player":r});
    let distinct = |s: &Value| json!({"DISTINCT":{"attr":"COLOR","selector":s}});
    let cases = [
        (compare(count(&target)), compare(number(1)), 0),
        (compare(distinct(&target)), compare(number(1)), 0),
        (compare(life(&player)), compare(number(0)), 0),
        (compare(cast(&player)), compare(number(0)), 0),
        (compare(life(&group)), compare(life(&group)), 0),
        // CR 107.2. Nothing defines this X.
        (compare(json!("X")), compare(number(0)), 0),
        (
            compare(count(&controlled(&player))),
            compare(count(&controlled(&link(0)))),
            1,
        ),
        (
            compare(distinct(&controlled(&player))),
            compare(distinct(&controlled(&link(0)))),
            1,
        ),
        (
            compare(died(controlled(&player))),
            compare(died(controlled(&link(0)))),
            1,
        ),
        (
            json!({"pred":"HAS_COUNTER","kind":"+1/+1","cmp":"EQ","value":count(&target)}),
            json!({"pred":"HAS_COUNTER","kind":"+1/+1","cmp":"EQ","value":number(1)}),
            0,
        ),
        (
            json!({"pred":"MANA_VALUE","cmp":"EQ","value":power(target.clone())}),
            json!({"pred":"MANA_VALUE","cmp":"EQ","value":number(5)}),
            0,
        ),
        (
            json!({"op":"OR","conditions":[
                {"pred":"PLAYER_HAS_MAX_SPEED","player":player},
                {"pred":"CONTROLS","selector":target},
                {"pred":"IS_LAND"}]}),
            json!({"op":"OR","conditions":[
                {"pred":"PLAYER_HAS_MAX_SPEED","player":link(0)},
                {"pred":"CONTROLS","selector":link(1)},
                {"pred":"IS_LAND"}]}),
            2,
        ),
        (
            json!({"zones":["BATTLEFIELD"],"count":power(target.clone())}),
            json!({"zones":["BATTLEFIELD"],"count":number(5)}),
            0,
        ),
    ];
    for (written, fixed, links) in cases {
        let mut rule = fineprint_dsl::ability::RuleModification::new(RuleKind::Prohibition);
        rule.params.insert("objects".into(), written.clone());
        w.fix_references(&ctx, &mut rule);
        let read = |v: &Value| decode::<fineprint_dsl::expr::ObjectSelectorAST>(v.clone());
        assert_eq!(read(&rule.params["objects"]), read(&fixed), "{written}");
        let lists = rule.params.get("fixed:references");
        let stored = lists.and_then(Value::as_array).map_or(0, Vec::len);
        assert_eq!(stored, links, "{written}");
    }
}

/// REQ-DSL-010, REQ-CORE-011; CR 611.2: the fixed values are the engine's own. A card that
/// supplies them, in a resolved effect or in a static ability, names nothing with them.
#[test]
fn req_dsl_010_card_data_cannot_forge_fixed_values() {
    let mut w = table(2);
    let source = creature(&mut w, P1);
    let other = creature(&mut w, P2);
    let forged = json!({"type":"RULE","kind":"PROHIBITION","action":"TRANSFORM",
        "objects":{"pred":"SAME_AS","ref":"LINKED","linkId":"fixed:0"},
        "bound:objects":[other.get()],
        "fixed:references":[[{"object":other.get()}]]});
    create(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        &["Artifact"],
        json!([{"kind":"STATIC","abilityId":"s","effects":[forged]}]),
    );
    with_choices(w, |w, c| {
        let i = decode(json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[forged]}));
        w.instruction(c, &context(P1, source), &i).expect("apply");
        let rules = w.live_rules().expect("rules");
        let entries = rules.entries(RuleKind::Prohibition);
        assert_eq!(entries.len(), 2);
        for entry in entries {
            assert_eq!(covered(w, entry), []);
        }
    });
}
