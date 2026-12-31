// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the damage, life and removal family of effect instructions (REQ-DSL-010,
// REQ-DSL-011, REQ-EVENT-001, REQ-CORE-006): DEAL_DAMAGE, FIGHT, BITE, GAIN_LIFE, LOSE_LIFE,
// SET_LIFE, PREVENT, DESTROY, SACRIFICE, REGENERATE, COUNTER_SPELL. The host is the shared test
// host of zones_tests.rs (real components, real replacement bus). Synthetic cards only.

use fineprint_base::ids::ObjectId;
use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, Zone,
};

use super::damage::REGENERATION_SHIELD;
use super::zones_tests::*;
use super::*;
use crate::choice::{ChoiceResponse, ChoiceTarget, ChoiceType};
use crate::events::{DamageTarget, GameEvent, ZoneChangeCause};
use crate::interp::ObjectView;
use crate::replacement::{
    Action, AmountOp, BusEventKind, EventMatcher, Modification, ReplacementEffect, Shield,
};
use crate::zones::{ZoneId, ZoneKind};

fn drun(
    host: &Host,
    ctx: &crate::interp::EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) -> Run {
    run_with(damage_exec, host, ctx, ins, answers)
}

fn dmg(source: ObjectId, controller: u64, target: DamageTarget, amount: i64) -> GameEvent {
    GameEvent::Damage {
        source: Some(source),
        source_controller: Some(p(controller)),
        target,
        amount,
        combat: false,
    }
}

fn deal(recipients: EventSubject, amount: i64, divided: Option<bool>) -> Instruction {
    Instruction::DealDamage {
        unpreventable: None,
        source: self_ref(),
        recipients,
        amount: lit(amount),
        excess_to: None,
        divided,
        choice: None,
    }
}

fn to_objs() -> EventSubject {
    EventSubject::Object(objs())
}

fn to_opponents() -> EventSubject {
    EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::EachOpponent))
}

fn sourced(
    controller: u64,
    source: ObjectId,
    objs: &[ObjectId],
    other: &[ObjectId],
) -> crate::interp::EvalContext {
    let mut c = ctx_with(controller, objs, other);
    c.source = Some(source);
    c
}

fn damage_marked(h: &Host, id: ObjectId) -> i64 {
    h.events.markers().damage(id)
}

// ---------------------------------------------------------------------------------------------
// DEAL_DAMAGE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, CR 120.2b, CR 120.3a, CR 608.2f: DEAL_DAMAGE from the source to a player and a
/// creature in one batch (players first), non-combat.
#[test]
fn deal_damage_happy_path() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let bear = h.creature(2, 2, 2);
    let ctx = sourced(1, src, &[bear], &[]);
    let mut ins = deal(to_opponents(), 3, None);
    let out = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(out.life(2), 17);
    assert_eq!(
        out.submitted_events(),
        vec![dmg(src, 1, DamageTarget::Player(p(2)), 3)]
    );
    ins = deal(to_objs(), 2, None);
    let out = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(damage_marked(&out, bear), 2);
}

/// REQ-DSL-010, CR 120.1a, CR 101.3: damage to a non-creature permanent is ignored; the rest is
/// dealt.
#[test]
fn deal_damage_to_non_creature_is_ignored() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let rock = h.create_full(2, 2, ZoneKind::Battlefield, &["Artifact"], None);
    let bear = h.creature(2, 2, 2);
    let ctx = sourced(1, src, &[rock, bear], &[]);
    let out = drun(&h, &ctx, &deal(to_objs(), 1, None), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(src, 1, DamageTarget::Object(bear), 1)]
    );
    assert_eq!(damage_marked(&out, rock), 0);
}

/// REQ-DSL-010, CR 120.8: 0 or less damage emits no event.
#[test]
fn deal_zero_damage_emits_nothing() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let ctx = sourced(1, src, &[], &[]);
    for n in [0, -3] {
        let out = drun(&h, &ctx, &deal(to_opponents(), n, None), &[]).done();
        assert!(out.submitted.is_empty());
    }
}

/// REQ-DSL-010, CR 608.2h, CR 113.7a: a source that left the battlefield still deals the
/// damage, through its last known information (its controller).
#[test]
fn deal_damage_from_source_that_left_uses_lki() {
    let mut h = Host::new();
    let src = h.creature(2, 1, 1);
    h.setup(GameEvent::ZoneChange {
        object: src,
        request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Other,
    });
    assert!(h.zones.object(src).is_none());
    let ctx = sourced(1, src, &[], &[]);
    let out = drun(&h, &ctx, &deal(to_opponents(), 2, None), &[]).done();
    // The source's LKI controller (player 2) is the source controller.
    assert_eq!(
        out.submitted_events(),
        vec![dmg(src, 2, DamageTarget::Player(p(2)), 2)]
    );
}

/// REQ-DSL-010, REQ-DSL-011, CR 601.2d, CR 608.2d: divided damage asks the controller a
/// DIVISION; every recipient receives at least 1 and the shares sum to the amount.
#[test]
fn deal_divided_damage() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let a = h.creature(2, 4, 4);
    let b = h.creature(2, 4, 4);
    let ctx = sourced(1, src, &[a, b], &[]);
    let ins = deal(to_objs(), 5, Some(true));
    let req = drun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::DivideValue);
    assert_eq!(req.chooser, p(1));
    let answer = ChoiceResponse::SubmitDivision {
        assignments: vec![(ChoiceTarget::Object(a), 1), (ChoiceTarget::Object(b), 4)],
    };
    let out = drun(&h, &ctx, &ins, std::slice::from_ref(&answer)).done();
    assert_eq!(damage_marked(&out, a), 1);
    assert_eq!(damage_marked(&out, b), 4);
    assert_eq!(out.submitted.len(), 1);
    assert_resume_matches(damage_exec, &h, &ctx, &ins, &[answer]);
}

/// REQ-DSL-010, CR 601.2d: divided damage smaller than the number of recipients goes to the
/// first `amount` recipients (players first), each at least 1; one recipient needs no answer.
#[test]
fn deal_divided_damage_fewer_than_recipients() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let a = h.creature(2, 4, 4);
    let b = h.creature(2, 4, 4);
    let ctx = sourced(1, src, &[a, b], &[]);
    let out = drun(&h, &ctx, &deal(to_objs(), 1, Some(true)), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(src, 1, DamageTarget::Object(a), 1)]
    );
}

/// REQ-DSL-011, REQ-CORE-006, CR 601.2d: a random division asks nothing, uses only the host's
/// PRNG, gives every recipient at least 1, sums to the amount and repeats for a seed.
#[test]
fn deal_divided_damage_random() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let a = h.creature(2, 9, 9);
    let b = h.creature(2, 9, 9);
    let c = h.creature(2, 9, 9);
    let ctx = sourced(1, src, &[a, b, c], &[]);
    let ins = Instruction::DealDamage {
        unpreventable: None,
        source: self_ref(),
        recipients: to_objs(),
        amount: lit(7),
        excess_to: None,
        divided: Some(true),
        choice: Some(random_spec(ChoiceKind::Division)),
    };
    let x = drun(&h, &ctx, &ins, &[]).done();
    let y = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(x.submitted, y.submitted);
    assert!(!x.random_calls.is_empty());
    let shares: Vec<i64> = [a, b, c].iter().map(|o| damage_marked(&x, *o)).collect();
    assert!(shares.iter().all(|s| *s >= 1));
    assert_eq!(shares.iter().sum::<i64>(), 7);
}

/// REQ-EVENT-001, CR 615, CR 614.1: a prevention effect sees the damage event.
#[test]
fn deal_damage_prevented() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    h.add(ReplacementEffect::new(
        e(1),
        EventMatcher::new(BusEventKind::Damage),
        Action::Prevent { then: vec![] },
    ));
    let out = drun(
        &h,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(out.life(2), 20);
    assert_eq!(out.submitted.len(), 1);
}

/// REQ-DSL-010, CR 101.4: player recipients are in APNAP order, then objects ascending.
#[test]
fn deal_damage_recipient_order() {
    let mut h = Host::with(3, 2, 7);
    let src = h.creature(1, 1, 1);
    let bear = h.creature(3, 2, 2);
    let ctx = sourced(1, src, &[bear], &[]);
    let all = EventSubject::Players(PlayerGroup::AllPlayers);
    let out = drun(&h, &ctx, &deal(all, 1, None), &[]).done();
    let targets: Vec<DamageTarget> = out
        .submitted_events()
        .into_iter()
        .map(|ev| match ev {
            GameEvent::Damage { target, .. } => target,
            _ => panic!(),
        })
        .collect();
    assert_eq!(
        targets,
        vec![
            DamageTarget::Player(p(2)),
            DamageTarget::Player(p(3)),
            DamageTarget::Player(p(1))
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// FIGHT, BITE
// ---------------------------------------------------------------------------------------------

fn fight() -> Instruction {
    Instruction::Fight {
        first: objs(),
        second: other(),
    }
}

/// REQ-DSL-010, CR 701.14a, CR 701.14d: two creatures fight: each deals its power to the
/// other, in one batch, non-combat.
#[test]
fn fight_happy_path() {
    let mut h = Host::new();
    let a = h.creature(1, 3, 5);
    let b = h.creature(2, 2, 6);
    let out = drun(&h, &ctx_with(1, &[a], &[b]), &fight(), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![
            dmg(a, 1, DamageTarget::Object(b), 3),
            dmg(b, 2, DamageTarget::Object(a), 2)
        ]
    );
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(damage_marked(&out, a), 2);
    assert_eq!(damage_marked(&out, b), 3);
}

/// REQ-DSL-010, CR 701.14b: if one creature is gone or not a creature, neither deals damage.
#[test]
fn fight_with_one_gone_does_nothing() {
    let mut h = Host::new();
    let a = h.creature(1, 3, 3);
    let gone = ObjectId::new(9999);
    let out = drun(&h, &ctx_with(1, &[a], &[gone]), &fight(), &[]).done();
    assert!(out.submitted.is_empty());
    let rock = h.create_full(2, 2, ZoneKind::Battlefield, &["Artifact"], None);
    let out = drun(&h, &ctx_with(1, &[a], &[rock]), &fight(), &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, CR 701.14c: a creature fighting itself deals twice its power to itself, once.
#[test]
fn fight_itself_deals_twice_power() {
    let mut h = Host::new();
    let a = h.creature(1, 2, 9);
    let out = drun(&h, &ctx_with(1, &[a], &[a]), &fight(), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(a, 1, DamageTarget::Object(a), 4)]
    );
}

/// REQ-DSL-010, CR 120.8: a 0-power fighter deals no damage.
#[test]
fn fight_zero_power_deals_nothing() {
    let mut h = Host::new();
    let a = h.creature(1, 0, 3);
    let b = h.creature(2, 2, 3);
    let out = drun(&h, &ctx_with(1, &[a], &[b]), &fight(), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(b, 2, DamageTarget::Object(a), 2)]
    );
}

fn bite() -> Instruction {
    Instruction::Bite {
        source: objs(),
        target: other(),
    }
}

/// REQ-DSL-010, CR 120.2b: BITE is one-sided: the source deals its power to the target only.
#[test]
fn bite_is_one_sided() {
    let mut h = Host::new();
    let a = h.creature(1, 3, 3);
    let b = h.creature(2, 5, 5);
    let out = drun(&h, &ctx_with(1, &[a], &[b]), &bite(), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(a, 1, DamageTarget::Object(b), 3)]
    );
    assert_eq!(damage_marked(&out, a), 0);
}

/// REQ-DSL-010, CR 608.2h, CR 120.8, CR 120.1a: BITE from a source that left uses its last
/// known power; 0 power or an illegal target deals nothing.
#[test]
fn bite_lki_zero_power_and_illegal_target() {
    let mut h = Host::new();
    let a = h.creature(1, 4, 4);
    let b = h.creature(2, 5, 5);
    h.setup(GameEvent::ZoneChange {
        object: a,
        request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Other,
    });
    let ins = Instruction::Bite {
        source: self_ref(),
        target: other(),
    };
    let out = drun(&h, &sourced(1, a, &[], &[b]), &ins, &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![dmg(a, 1, DamageTarget::Object(b), 4)]
    );

    let z = h.creature(1, 0, 4);
    let out = drun(&h, &ctx_with(1, &[z], &[b]), &bite(), &[]).done();
    assert!(out.submitted.is_empty());
    let c = h.creature(1, 2, 2);
    let rock = h.create_full(2, 2, ZoneKind::Battlefield, &["Artifact"], None);
    let out = drun(&h, &ctx_with(1, &[c], &[rock]), &bite(), &[]).done();
    assert!(out.submitted.is_empty());
}

// ---------------------------------------------------------------------------------------------
// GAIN_LIFE, LOSE_LIFE, SET_LIFE
// ---------------------------------------------------------------------------------------------

fn gain(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::GainLife {
        player,
        amount: lit(n),
    }
}

fn lose(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::LoseLife {
        player,
        amount: lit(n),
    }
}

fn set(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::SetLife {
        player,
        amount: lit(n),
    }
}

/// REQ-DSL-010, CR 119.3: GAIN_LIFE emits one LifeChange batch; 0 gains nothing (CR 119.9).
#[test]
fn gain_life_happy_path_and_zero() {
    let h = Host::new();
    let out = drun(&h, &ctx1(), &gain(controller(), 3), &[]).done();
    assert_eq!(out.life(1), 23);
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::LifeChange {
            player: p(1),
            delta: 3
        }]
    );
    let out = drun(&h, &ctx1(), &gain(controller(), 0), &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, CR 119.3: LOSE_LIFE; several players in one batch in APNAP order.
#[test]
fn lose_life_happy_path_apnap() {
    let h = Host::with(3, 3, 7);
    let out = drun(&h, &ctx1(), &lose(all_players(), 2), &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(
        out.submitted_events(),
        vec![
            GameEvent::LifeChange {
                player: p(3),
                delta: -2
            },
            GameEvent::LifeChange {
                player: p(1),
                delta: -2
            },
            GameEvent::LifeChange {
                player: p(2),
                delta: -2
            },
        ]
    );
    assert_eq!(out.life(2), 18);
}

/// REQ-EVENT-001, CR 614.1: a life gain is seen (and doubled) by a replacement effect.
#[test]
fn gain_life_replaced() {
    let mut h = Host::new();
    h.add(ReplacementEffect::new(
        e(1),
        EventMatcher::new(BusEventKind::LifeChange),
        Action::Modify(Modification::Amount(AmountOp::Mul(2))),
    ));
    let out = drun(&h, &ctx1(), &gain(controller(), 3), &[]).done();
    assert_eq!(out.life(1), 26);
}

/// REQ-DSL-010, REQ-EVENT-001. CR 119.7–8, 701.12a,c. Both changes
/// are checked before either is made. Replacements see one batch.
#[test]
fn req_dsl_010_exchange_life_is_atomic() {
    let mut h = Host::new();
    let one = Instruction::ExchangeLife {
        first: controller(),
        second: opponents(),
    };
    assert!(drun(&h, &ctx1(), &one, &[]).done().submitted.is_empty());
    h.setup(GameEvent::LifeChange {
        player: p(1),
        delta: -7,
    });
    let mut ctx = ctx1();
    let slot = PlayerSelectorAST::Ref(ReferenceAST::Target { slot: 0 });
    let two = Instruction::ExchangeLife {
        first: slot.clone(),
        second: slot,
    };
    ctx.add_target(0, crate::interp::Referent::Player(p(2)));
    assert!(drun(&h, &ctx, &two, &[]).done().submitted.is_empty());
    ctx.add_target(0, crate::interp::Referent::Player(p(1)));
    for i in [one, two] {
        let out = drun(&h, &ctx, &i, &[]).done();
        assert_eq!(out.submitted.len(), 1);
        assert_eq!((out.life(1), out.life(2)), (20, 13));
        for rule in [Prohibited::GainLife(p(1)), Prohibited::LoseLife(p(2))] {
            let mut guard = h.clone();
            guard.prohibited.insert(rule);
            let stopped = drun(&guard, &ctx, &i, &[]).done();
            assert_eq!((stopped.life(1), stopped.life(2)), (13, 20));
            assert!(stopped.submitted.is_empty());
        }
        let mut replaced = h.clone();
        replaced.add(ReplacementEffect::new(
            e(1),
            EventMatcher::new(BusEventKind::LifeChange),
            Action::Modify(Modification::Amount(AmountOp::Mul(2))),
        ));
        let changed = drun(&replaced, &ctx, &i, &[]).done();
        assert_eq!((changed.life(1), changed.life(2)), (27, 6));
    }
}

/// REQ-DSL-010, CR 119.5: SET_LIFE 10 at 15 is a LifeChange of -5; the same total emits nothing.
#[test]
fn set_life_difference_and_same_total() {
    let mut h = Host::new();
    h.setup(GameEvent::LifeChange {
        player: p(1),
        delta: -5,
    });
    let out = drun(&h, &ctx1(), &set(controller(), 10), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::LifeChange {
            player: p(1),
            delta: -5
        }]
    );
    assert_eq!(out.life(1), 10);
    let out = drun(&h, &ctx1(), &set(controller(), 15), &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, CR 119.7, CR 119.8, CR 101.2: "can't gain life" blocks a gain and a set-life
/// gain; "can't lose life" blocks a loss and a set-life loss.
#[test]
fn life_prohibitions() {
    let mut h = Host::new();
    h.prohibited.insert(Prohibited::GainLife(p(1)));
    h.prohibited.insert(Prohibited::LoseLife(p(2)));
    assert!(
        drun(&h, &ctx1(), &gain(controller(), 3), &[])
            .done()
            .submitted
            .is_empty()
    );
    assert!(
        drun(&h, &ctx1(), &set(controller(), 25), &[])
            .done()
            .submitted
            .is_empty()
    );
    // Player 1 may still lose life.
    assert_eq!(
        drun(&h, &ctx1(), &set(controller(), 5), &[]).done().life(1),
        5
    );
    assert!(
        drun(&h, &ctx1(), &lose(opponents(), 3), &[])
            .done()
            .submitted
            .is_empty()
    );
    assert!(
        drun(&h, &ctx1(), &set(opponents(), 1), &[])
            .done()
            .submitted
            .is_empty()
    );
    assert_eq!(
        drun(&h, &ctx1(), &gain(opponents(), 2), &[]).done().life(2),
        22
    );
}

// ---------------------------------------------------------------------------------------------
// PREVENT
// ---------------------------------------------------------------------------------------------

fn prevent(
    recipients: Option<EventSubject>,
    amount: Option<i64>,
    combat_only: Option<bool>,
) -> Instruction {
    Instruction::Prevent {
        duration: DurationAST::UntilEndOfTurn,
        source: None,
        recipients,
        amount: amount.map(lit),
        combat_only,
        choose_source: None,
        next_time: None,
        live_groups: None,
        include_controller: None,
        gain_prevented_life: None,
        divided: None,
    }
}

/// REQ-DSL-010, CR 615, CR 614.1: PREVENT registers a prevention effect (no event) with an
/// expiry; damage to the recipient is then prevented.
#[test]
fn prevent_happy_path() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let ins = prevent(Some(to_opponents()), None, None);
    let out = drun(&h, &sourced(1, src, &[], &[]), &ins, &[]).done();
    assert!(out.submitted.is_empty());
    assert_eq!(out.registry.len(), 1);
    let id = out.registry.ids()[0];
    let effect = out.registry.get(id).unwrap();
    assert_eq!(effect.matcher.affected_player, Some(p(2)));
    assert_eq!(effect.matcher.kind, Some(BusEventKind::Damage));
    assert_eq!(effect.source, Some(src));
    assert_eq!(out.expiries, vec![(id, DurationAST::UntilEndOfTurn)]);
    let after = drun(
        &out,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(after.life(2), 20);
}

/// REQ-DSL-010, CR 615: a PREVENT amount is a pool: 2 of 3 damage are prevented.
#[test]
fn prevent_pool() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let out = drun(
        &h,
        &ctx1(),
        &prevent(Some(to_opponents()), Some(2), None),
        &[],
    )
    .done();
    let effect = out.registry.get(out.registry.ids()[0]).unwrap();
    assert_eq!(effect.shield, Some(Shield::Pool(2)));
    let after = drun(
        &out,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(after.life(2), 19);
    // A 0 amount registers nothing.
    let out = drun(&h, &ctx1(), &prevent(None, Some(0), None), &[]).done();
    assert!(out.registry.is_empty());
}

/// REQ-DSL-010, CR 615: a combat-only prevention does not prevent non-combat damage; without
/// recipients it matches all damage; per-player recipients get one effect each.
#[test]
fn prevent_combat_only_and_recipients() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let out = drun(&h, &ctx1(), &prevent(None, None, Some(true)), &[]).done();
    let effect = out.registry.get(out.registry.ids()[0]).unwrap();
    assert_eq!(effect.matcher.combat, Some(true));
    assert_eq!(effect.matcher.affected_player, None);
    let after = drun(
        &out,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(after.life(2), 17);
    let all = EventSubject::Players(PlayerGroup::AllPlayers);
    let out = drun(&h, &ctx1(), &prevent(Some(all), None, None), &[]).done();
    assert_eq!(out.registry.len(), 2);
}

/// REQ-DSL-010. CR 615.2. Only the selected source is shielded.
#[test]
fn prevent_source_pins_identity() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let other = h.creature(1, 1, 1);
    let ins = Instruction::Prevent {
        duration: DurationAST::UntilEndOfTurn,
        source: Some(self_ref()),
        recipients: None,
        amount: None,
        combat_only: None,
        choose_source: None,
        next_time: None,
        live_groups: None,
        include_controller: None,
        gain_prevented_life: None,
        divided: None,
    };
    let h = drun(&h, &sourced(1, src, &[], &[]), &ins, &[]).done();
    let h = drun(
        &h,
        &sourced(1, other, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(h.life(2), 17);
    let h = drun(
        &h,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 5, None),
        &[],
    )
    .done();
    assert_eq!(h.life(2), 17);
}

// ---------------------------------------------------------------------------------------------
// DESTROY, REGENERATE, SACRIFICE
// ---------------------------------------------------------------------------------------------

fn destroy(no_regeneration: Option<bool>) -> Instruction {
    Instruction::Destroy {
        objects: objs(),
        no_regeneration,
    }
}

fn regenerate() -> Instruction {
    Instruction::Regenerate {
        objects: objs(),
        then: None,
    }
}

/// REQ-DSL-010, CR 701.8a: DESTROY moves permanents to their owners' graveyards in one batch,
/// cause Destroy; objects off the battlefield are ignored.
#[test]
fn destroy_happy_path() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    let b = h.create_full(2, 1, ZoneKind::Battlefield, &["Artifact"], None);
    let in_hand = h.card(1, ZoneKind::Hand);
    let out = drun(&h, &ctx_with(1, &[a, b, in_hand], &[]), &destroy(None), &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(out.submitted_events().len(), 2);
    assert!(out.submitted_events().iter().all(|ev| matches!(
        ev,
        GameEvent::ZoneChange {
            cause: ZoneChangeCause::Destroy,
            ..
        }
    )));
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 1);
    // CR 400.3: the owner's graveyard.
    assert_eq!(out.zone(ZoneId::Graveyard(p(2))).len(), 1);
    assert_eq!(out.zone(ZoneId::Hand(p(1))), vec![in_hand]);
}

/// REQ-DSL-010, CR 702.12b: an indestructible permanent is not destroyed.
#[test]
fn destroy_indestructible() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    h.prohibited.insert(Prohibited::Destroy(a));
    let out = drun(&h, &ctx_with(1, &[a], &[]), &destroy(None), &[]).done();
    assert_eq!(out.zone(ZoneId::Battlefield), vec![a]);
    assert!(out.submitted.is_empty());
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the destruction.
#[test]
fn destroy_replaced() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::Destroy),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let out = drun(&h, &ctx_with(1, &[a], &[]), &destroy(None), &[]).done();
    assert_eq!(out.zone(ZoneId::Exile).len(), 1);
}

/// REQ-DSL-010, CR 701.19a, CR 614.8: REGENERATE registers one shield (until end of turn, one
/// use); the next destruction taps the permanent instead, calls the clean-up once, and the
/// shield is used up: a second destruction destroys it.
#[test]
fn regenerate_shield_applies_once() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let a = h.creature(1, 2, 2);
    let ctx = sourced(1, src, &[a], &[]);
    let out = drun(&h, &ctx, &regenerate(), &[]).done();
    assert!(out.submitted.is_empty());
    let id = out.registry.ids()[0];
    let shield = out.registry.get(id).unwrap();
    assert_eq!(shield.description, REGENERATION_SHIELD);
    assert_eq!(shield.shield, Some(Shield::Uses(1)));
    assert_eq!(shield.source, Some(src));
    assert_eq!(out.expiries, vec![(id, DurationAST::UntilEndOfTurn)]);

    let after = drun(&out, &ctx, &destroy(None), &[]).done();
    assert_eq!(after.zone(ZoneId::Battlefield), vec![src, a]);
    assert!(after.permanents.get(a).unwrap().status().tapped);
    assert_eq!(after.cleaned, vec![a]);
    assert!(after.registry.is_empty());

    let again = drun(&after, &ctx, &destroy(None), &[]).done();
    assert_eq!(again.zone(ZoneId::Battlefield), vec![src]);
    assert_eq!(again.cleaned, vec![a]);
}

/// REQ-DSL-010, CR 701.19c: "can't be regenerated" destroys the permanent although it has a
/// shield; the shield is not applied and no clean-up runs.
#[test]
fn destroy_no_regeneration_skips_shield() {
    let mut h = Host::new();
    let a = h.creature(1, 2, 2);
    let ctx = ctx_with(1, &[a], &[]);
    let shielded = drun(&h, &ctx, &regenerate(), &[]).done();
    let out = drun(&shielded, &ctx, &destroy(Some(true)), &[]).done();
    assert!(out.zone(ZoneId::Battlefield).is_empty());
    assert!(out.cleaned.is_empty());
    let applied = out.submitted[0].events()[0].applied_effects();
    assert_eq!(applied.len(), 1);
}

/// REQ-DSL-010, CR 701.19c: a permanent that can't be regenerated gets no shield.
#[test]
fn regenerate_prohibited() {
    let mut h = Host::new();
    let a = h.creature(1, 2, 2);
    h.prohibited.insert(Prohibited::Regenerate(a));
    let out = drun(&h, &ctx_with(1, &[a], &[]), &regenerate(), &[]).done();
    assert!(out.registry.is_empty());
}

fn sacrifice(player: PlayerSelectorAST, n: i64, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Sacrifice {
        player,
        selector: filter(&[Zone::Battlefield], Some(PredicateAST::IsCreature)),
        count: lit(n),
        choice,
    }
}

/// REQ-DSL-010, REQ-DSL-011, CR 701.21a, CR 608.2d: each player sacrifices a creature they
/// control: a player with a choice is asked (all asks first), a player with one candidate is
/// not; one batch, cause Sacrifice.
#[test]
fn sacrifice_happy_path() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    let b = h.creature(1, 2, 2);
    let c = h.creature(2, 3, 3);
    let ins = sacrifice(all_players(), 1, None);
    let req = drun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (1, 1));
    let out = drun(&h, &ctx1(), &ins, &[select(&[b])]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(
        out.submitted_events(),
        vec![
            GameEvent::ZoneChange {
                object: b,
                request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Sacrifice
            },
            GameEvent::ZoneChange {
                object: c,
                request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Sacrifice
            },
        ]
    );
    assert_eq!(out.zone(ZoneId::Battlefield), vec![a]);
    assert_resume_matches(damage_exec, &h, &ctx1(), &ins, &[select(&[b])]);
}

/// REQ-DSL-010, CR 701.21a: sacrifice is not destruction: a regeneration shield does not apply;
/// a permanent that can't be sacrificed is not a candidate (CR 101.2).
#[test]
fn sacrifice_ignores_regeneration_and_prohibition() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    let shielded = drun(&h, &ctx_with(1, &[a], &[]), &regenerate(), &[]).done();
    let out = drun(&shielded, &ctx1(), &sacrifice(controller(), 1, None), &[]).done();
    assert!(out.zone(ZoneId::Battlefield).is_empty());
    assert!(out.cleaned.is_empty());
    assert_eq!(out.registry.len(), 1);

    h.prohibited.insert(Prohibited::Sacrifice(a));
    let out = drun(&h, &ctx1(), &sacrifice(controller(), 1, None), &[]).done();
    assert_eq!(out.zone(ZoneId::Battlefield), vec![a]);
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the sacrifice.
#[test]
fn sacrifice_replaced() {
    let mut h = Host::new();
    h.creature(1, 1, 1);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::Sacrifice),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let out = drun(&h, &ctx1(), &sacrifice(controller(), 1, None), &[]).done();
    assert_eq!(out.zone(ZoneId::Exile).len(), 1);
}

/// REQ-DSL-011, CR 608.2d: a sacrifice spec chooser other than the sacrificing player decides.
#[test]
fn sacrifice_other_chooser() {
    let mut h = Host::new();
    h.creature(1, 1, 1);
    h.creature(1, 1, 1);
    let ins = sacrifice(
        controller(),
        1,
        Some(ChoiceSpec::new(opponents(), ChoiceKind::Objects)),
    );
    assert_eq!(drun(&h, &ctx1(), &ins, &[]).pending().chooser, p(2));
}

// ---------------------------------------------------------------------------------------------
// COUNTER_SPELL
// ---------------------------------------------------------------------------------------------

fn counter(unless: Option<Vec<CostAST>>) -> Instruction {
    Instruction::CounterSpell {
        abilities: None,
        destination: None,
        generic_unless: None,
        objects: objs(),
        unless,
        remember_sources: None,
    }
}

fn some_cost() -> Vec<CostAST> {
    vec![CostAST::PayLife { amount: lit(2) }]
}

/// REQ-DSL-010, CR 701.6a, CR 400.3: a countered spell goes to its OWNER's graveyard, cause
/// CounterSpell.
#[test]
fn counter_spell_happy_path() {
    let mut h = Host::new();
    let spell = h.create_full(2, 1, ZoneKind::Stack, &["Sorcery"], None);
    let card = h.card_of(spell);
    let out = drun(&h, &ctx_with(2, &[spell], &[]), &counter(None), &[]).done();
    assert_eq!(out.where_is(card), Some(ZoneId::Graveyard(p(2))));
    let GameEvent::ZoneChange { cause, .. } = &out.submitted_events()[0] else {
        panic!()
    };
    assert_eq!(*cause, ZoneChangeCause::CounterSpell);
}

/// REQ-DSL-010, CR 118.12a: with `unless`, the spell's controller is asked; paying keeps the
/// spell, declining counters it.
#[test]
fn counter_spell_unless() {
    let mut h = Host::new();
    let spell = h.create_full(1, 2, ZoneKind::Stack, &["Sorcery"], None);
    let ctx = ctx_with(1, &[spell], &[]);
    let ins = counter(Some(some_cost()));
    let req = drun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.chooser, p(2));
    let paid = drun(&h, &ctx, &ins, &[ChoiceResponse::Yes]).done();
    assert_eq!(paid.zone(ZoneId::Stack), vec![spell]);
    assert!(paid.submitted.is_empty());
    let not_paid = drun(&h, &ctx, &ins, &[ChoiceResponse::No]).done();
    assert!(not_paid.zone(ZoneId::Stack).is_empty());
    assert_eq!(not_paid.zone(ZoneId::Graveyard(p(1))).len(), 1);
    assert_resume_matches(damage_exec, &h, &ctx, &ins, &[ChoiceResponse::No]);
}

/// REQ-DSL-010, CR 113.9, CR 113.6g: an ability on the stack is not countered by a spell
/// counter; a spell that can't be countered stays.
#[test]
fn counter_spell_skips_abilities_and_uncounterable() {
    let mut h = Host::new();
    let ability = ObjectId::new(5000);
    h.abilities.insert(
        ability,
        ObjectView::new(
            ability,
            Zone::Stack,
            p(1),
            Def {
                name: "test.ability".to_owned(),
                types: Vec::new(),
                power: None,
                toughness: None,
            }
            .characteristics(),
        ),
    );
    let out = drun(&h, &ctx_with(2, &[ability], &[]), &counter(None), &[]).done();
    assert!(out.submitted.is_empty());
    let spell = h.create_full(1, 1, ZoneKind::Stack, &["Sorcery"], None);
    h.prohibited.insert(Prohibited::Counter(spell));
    let out = drun(&h, &ctx_with(2, &[spell], &[]), &counter(None), &[]).done();
    assert_eq!(out.zone(ZoneId::Stack), vec![spell]);
    let ctx = ctx_with(2, &[spell], &[]);
    let ins = counter(Some(some_cost()));
    assert_eq!(drun(&h, &ctx, &ins, &[]).pending().chooser, p(1));
    for answer in [ChoiceResponse::Yes, ChoiceResponse::No] {
        let out = drun(&h, &ctx, &ins, &[answer]).done();
        assert_eq!(out.zone(ZoneId::Stack), vec![spell]);
        assert!(out.submitted.is_empty());
    }
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the countered spell's move.
#[test]
fn counter_spell_replaced() {
    let mut h = Host::new();
    let spell = h.create_full(1, 1, ZoneKind::Stack, &["Sorcery"], None);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::CounterSpell),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let out = drun(&h, &ctx_with(2, &[spell], &[]), &counter(None), &[]).done();
    assert_eq!(out.zone(ZoneId::Exile).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Family errors and determinism
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: the damage entry function refuses zone instructions and other ops with the
/// pinned error.
#[test]
fn damage_entry_rejects_other_families() {
    let h = Host::new();
    let draw = Instruction::Draw {
        player: controller(),
        count: lit(1),
    };
    assert!(
        err_text(direct(damage_exec, &h, &ctx1(), &draw).1)
            .starts_with("wrong instruction family: ")
    );
    assert!(
        err_text(direct(damage_exec, &h, &ctx1(), &Instruction::Populate).1)
            .starts_with("wrong instruction family: ")
    );
}

/// REQ-CORE-006: the same damage instruction on cloned hosts gives identical logs and hashes.
#[test]
fn damage_runs_are_deterministic() {
    let mut h = Host::with(3, 2, 9);
    let src = h.creature(1, 1, 1);
    let a = h.creature(2, 4, 4);
    let b = h.creature(3, 4, 4);
    let ctx = sourced(1, src, &[a, b], &[]);
    let ins = deal(to_objs(), 2, None);
    let x = drun(&h, &ctx, &ins, &[]);
    let y = drun(&h.clone(), &ctx, &ins, &[]);
    assert_eq!(x.hash(), y.hash());
    assert_eq!(x.done().events.log(), y.done().events.log());
}

/// REQ-DSL-010, CR 101.3: a DEAL_DAMAGE whose source selector names nothing deals nothing.
#[test]
fn deal_damage_without_source_does_nothing() {
    let h = Host::new();
    let ins = Instruction::DealDamage {
        unpreventable: None,
        source: objs(),
        recipients: to_opponents(),
        amount: lit(2),
        excess_to: None,
        divided: None,
        choice: None,
    };
    let out = drun(&h, &ctx1(), &ins, &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, CR 601.2d, CR 120.3a: divided damage between a player and a creature named by
/// one reference (players first).
#[test]
fn deal_divided_damage_player_and_creature() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let bear = h.creature(2, 3, 3);
    let mut ctx = sourced(1, src, &[], &[]);
    ctx.bindings.insert(
        "$objs".to_owned(),
        vec![
            crate::interp::Referent::Object(bear),
            crate::interp::Referent::Player(p(2)),
        ],
    );
    let ins = deal(to_objs(), 4, Some(true));
    let answer = ChoiceResponse::SubmitDivision {
        assignments: vec![
            (ChoiceTarget::Player(p(2)), 3),
            (ChoiceTarget::Object(bear), 1),
        ],
    };
    let out = drun(&h, &ctx, &ins, &[answer]).done();
    assert_eq!(
        out.submitted_events(),
        vec![
            dmg(src, 1, DamageTarget::Player(p(2)), 3),
            dmg(src, 1, DamageTarget::Object(bear), 1)
        ]
    );
    assert_eq!(out.life(2), 17);
}

/// REQ-DSL-010, CR 615: PREVENT damage to a creature named by a selector.
#[test]
fn prevent_to_object() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let bear = h.creature(2, 3, 3);
    let ctx = sourced(1, src, &[bear], &[]);
    let sel = EventSubject::Object(filter(&[Zone::Battlefield], Some(PredicateAST::IsCreature)));
    let out = drun(&h, &ctx, &prevent(Some(sel), None, None), &[]).done();
    assert_eq!(out.registry.len(), 2);
    let after = drun(&out, &ctx, &deal(to_objs(), 2, None), &[]).done();
    assert_eq!(damage_marked(&after, bear), 0);
}

/// REQ-EVENT-001. A group of creatures and players takes damage in the same batch.
#[test]
fn damage_to_players_and_creatures_is_simultaneous() {
    let mut h = Host::new();
    let src = h.creature(1, 3, 3);
    let other = h.creature(2, 1, 1);
    let rock = h.create_full(2, 2, ZoneKind::Battlefield, &["Artifact"], None);
    let ctx = sourced(1, src, &[], &[]);
    let group = serde_json::from_str(
        r#"{"op":"OR","conditions":[{"pred":"IS_CREATURE"},{"pred":"IS_PLAYER"}]}"#,
    )
    .unwrap();
    let out = drun(&h, &ctx, &deal(group, 2, None), &[]).done();
    assert_eq!((out.life(1), out.life(2)), (18, 18));
    assert_eq!(
        (
            damage_marked(&out, src),
            damage_marked(&out, other),
            damage_marked(&out, rock)
        ),
        (2, 2, 0)
    );
    assert_eq!(out.events.log().len(), 1);
    assert_eq!(out.submitted_events().len(), 4);
}

/// REQ-DSL-010, REQ-EVENT-001. CR 120.2b, 608.2h, 700.1. A damage
/// assignment to the same recipient is combined before replacement.
#[test]
fn deal_damage_group_simultaneous_and_overlapping() {
    let mut h = Host::new();
    let src = h.creature(1, 3, 5);
    let target = h.creature(2, 5, 6);
    let ctx = sourced(1, src, &[target], &[]);
    let ins = Instruction::DealDamageGroup {
        body: vec![
            deal(to_objs(), 2, None),
            deal(to_opponents(), 4, Some(false)),
            deal(to_objs(), 1, None),
            deal(to_opponents(), 0, None),
        ],
    };
    let out = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(
        out.submitted_events(),
        [
            dmg(src, 1, DamageTarget::Object(target), 3),
            dmg(src, 1, DamageTarget::Player(p(2)), 4),
        ]
    );
    assert_eq!(damage_marked(&out, target), 3);
    assert_eq!(out.life(2), 16);
    h.setup(GameEvent::ZoneChange {
        object: src,
        request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Other,
    });
    let departed = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(departed.submitted_events(), out.submitted_events());
}

/// REQ-DSL-010, CR 608.2h, 119.3, 120.2b. Each quantity has its own
/// referent. All numbers are read before replacements or life changes.
#[test]
fn req_dsl_010_recipient_amounts_share_one_damage_or_life_batch() {
    use fineprint_dsl::expr::{ObjectAttr, PlayerAttr};
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let first = h.creature(1, 2, 5);
    let second = h.creature(2, 4, 5);
    h.card(1, ZoneKind::Hand);
    h.card(2, ZoneKind::Hand);
    h.card(2, ZoneKind::Hand);
    let mut ctx = sourced(1, src, &[first, second], &[]);
    let binding = ReferenceAST::Bound {
        var: "$effectRecipient".to_owned(),
    };
    let size = ValueExpressionAST::PlayerAttr {
        reference: binding.clone(),
        attr: PlayerAttr::HandSize,
    };
    let mut ins = deal(EventSubject::Players(PlayerGroup::AllPlayers), 0, None);
    let Instruction::DealDamage { amount, .. } = &mut ins else {
        unreachable!()
    };
    *amount = size.clone();
    let out = drun(&h, &ctx, &ins, &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!((out.life(1), out.life(2)), (19, 18));
    let loss = Instruction::LoseLife {
        player: all_players(),
        amount: size,
    };
    let out = drun(&h, &ctx, &loss, &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!((out.life(1), out.life(2)), (19, 18));

    let mut by_power = deal(to_objs(), 0, None);
    let Instruction::DealDamage { amount, .. } = &mut by_power else {
        unreachable!()
    };
    *amount = ValueExpressionAST::Attr {
        reference: binding,
        attr: ObjectAttr::Power,
    };
    let out = drun(&h, &ctx, &by_power, &[]).done();
    assert_eq!(
        (damage_marked(&out, first), damage_marked(&out, second)),
        (2, 4)
    );
    assert!(!ctx.bindings.contains_key("$effectRecipient"));
    ctx.bindings.insert(
        "$effectRecipient".to_owned(),
        vec![crate::interp::Referent::Object(src)],
    );
    let together = Instruction::DealDamageGroup {
        body: vec![ins, by_power, deal(to_objs(), 1, None)],
    };
    let out = drun(&h, &ctx, &together, &[]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(
        (damage_marked(&out, first), damage_marked(&out, second)),
        (3, 5)
    );
    assert_eq!((out.life(1), out.life(2)), (19, 18));
}

/// REQ-DSL-010, CR 701.21a. Legal sacrifices are chosen before
/// execution. A prohibited object is never offered, even in a subset.
#[test]
fn req_dsl_010_sacrifice_an_optional_subset() {
    let mut h = Host::new();
    let a = h.creature(1, 1, 1);
    let b = h.creature(1, 2, 2);
    let protected = h.creature(1, 3, 3);
    h.creature(2, 4, 4);
    h.prohibited.insert(Prohibited::Sacrifice(protected));
    let mut choice = ChoiceSpec::new(controller(), fineprint_dsl::choice::ChoiceKind::Objects);
    choice.up_to = Some(true);
    choice.max = Some(lit(4));
    let ins = sacrifice(controller(), 4, Some(choice));
    let req = drun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!((req.min, req.max), (0, 2));
    assert!(
        drun(&h, &ctx1(), &ins, &[select(&[])])
            .done()
            .submitted_events()
            .is_empty()
    );
    let order = drun(&h, &ctx1(), &ins, &[select(&[a, b])]).pending();
    let answer = [select(&[a, b]), order.default_on_timeout];
    let out = drun(&h, &ctx1(), &ins, &answer).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 2);
    assert_resume_matches(damage_exec, &h, &ctx1(), &ins, &answer);
}

/// REQ-DSL-010, REQ-EVENT-001. CR 614.9. A finite redirection expires on
/// exhaustion, with any excess remaining with its original recipient.
#[test]
fn req_dsl_010_redirect_resolves_the_finite_amount_once() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let op = |n| Instruction::RedirectDamage {
        from: to_opponents(),
        to: EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller)),
        duration: DurationAST::UntilEndOfTurn,
        amount: Some(lit(n)),
        live_group: false,
        optional: false,
    };
    assert_eq!(drun(&h, &ctx1(), &op(0), &[]).done().registry.len(), 0);
    let out = drun(&h, &ctx1(), &op(2), &[]).done();
    let id = out.registry.ids()[0];
    assert_eq!(out.registry.get(id).unwrap().shield, Some(Shield::Pool(2)));
    assert_eq!(out.expiries, vec![(id, DurationAST::UntilEndOfTurn)]);
    let after = drun(
        &out,
        &sourced(1, src, &[], &[]),
        &deal(to_opponents(), 3, None),
        &[],
    )
    .done();
    assert_eq!(after.life(1), 18);
    assert_eq!(after.life(2), 19);
    assert!(after.registry.get(id).is_none());
}
