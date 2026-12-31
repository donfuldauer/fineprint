// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the damage, life and removal instructions D1-D10 of
//! `fineprint_core::effects` (REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001, REQ-CORE-006), written
//! from the work-item brief only. Synthetic cards only (R5). No `.pzl` scenarios: the
//! reference scenario host cannot resolve stack objects, so every test drives the instruction
//! directly through the real replacement bus in a synthetic host.

mod spec_effects_support;

use std::collections::BTreeSet;

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_core::choice::ChoiceTarget;
use fineprint_core::events::{DamageTarget, GameEvent, ZoneChangeCause};
use fineprint_core::interp::EvalContext;
use fineprint_core::replacement::{Action, AmountOp, BusEventKind, EventMatcher, Modification};
use fineprint_core::zones::{ZoneId, ZoneKind};
use spec_effects_support::*;

const DAMAGE: Family = Family::Damage;
const ZONE: Family = Family::Zone;

fn deal(amount: i64, divided: Option<bool>, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::DealDamage {
        unpreventable: None,
        source: self_sel(),
        recipients: EventSubject::Object(sel("r")),
        amount: lit(amount),
        excess_to: None,
        divided,
        choice,
    }
}

/// `(source, source controller, target, amount, combat)` of a Damage event.
type Dmg = (Option<ObjectId>, Option<PlayerId>, DamageTarget, i64, bool);

fn damages(events: &[GameEvent]) -> Vec<Dmg> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::Damage {
                source,
                source_controller,
                target,
                amount,
                combat,
            } => Some((*source, *source_controller, *target, *amount, *combat)),
            _ => None,
        })
        .collect()
}

fn life_changes(events: &[GameEvent]) -> Vec<(PlayerId, i64)> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::LifeChange { player, delta } => Some((*player, *delta)),
            _ => None,
        })
        .collect()
}

fn pobj(o: ObjectId) -> DamageTarget {
    DamageTarget::Object(o)
}

fn pplayer(p: PlayerId) -> DamageTarget {
    DamageTarget::Player(p)
}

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

fn set_life(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::SetLife {
        player,
        amount: lit(n),
    }
}

fn destroy(var: &str, no_regeneration: Option<bool>) -> Instruction {
    Instruction::Destroy {
        objects: sel(var),
        no_regeneration,
    }
}

fn regenerate(var: &str) -> Instruction {
    Instruction::Regenerate {
        objects: sel(var),
        then: None,
    }
}

fn creatures() -> ObjectSelectorAST {
    filter(None, Some(PredicateAST::IsCreature))
}

fn sacrifice(player: PlayerSelectorAST, n: i64, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Sacrifice {
        player,
        selector: creatures(),
        count: lit(n),
        choice,
    }
}

fn counter(var: &str, unless: Option<Vec<CostAST>>) -> Instruction {
    Instruction::CounterSpell {
        abilities: None,
        destination: None,
        generic_unless: None,
        objects: sel(var),
        unless,
        remember_sources: None,
    }
}

fn prevent(amount: Option<i64>, combat_only: Option<bool>) -> Instruction {
    Instruction::Prevent {
        duration: eot(),
        source: None,
        recipients: None,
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

fn no_events(r: &Run) {
    assert!(
        r.emitted_events().iter().all(Vec::is_empty),
        "no event emitted: {:?}",
        r.emitted_events()
    );
    assert!(r.executed_events().is_empty());
}

/// The effect ids the run added to the registry.
fn new_effects(r: &Run) -> Vec<EffectId> {
    let before: BTreeSet<EffectId> = r.before.registry.ids().into_iter().collect();
    r.after
        .registry
        .ids()
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect()
}

/// Whether a huge-amount run succeeded. Success or an error are both sane outcomes; a panic
/// fails the test by itself, and a success must not have wrapped around.
fn succeeded(r: &Run) -> bool {
    r.out.is_ok()
}

// =============================================================================================
// D1 DEAL_DAMAGE
// =============================================================================================

/// REQ-DSL-010, REQ-EVENT-001: one batch of non-combat Damage from the source (with its
/// controller) to each legal recipient: players, creatures, luminaries, battles; a
/// non-creature permanent is ignored.
#[test]
fn d1_deal_damage_one_batch_to_legal_recipients() {
    // CR 120.2b: damage dealt as an effect; the spell or ability specifies the source.
    // CR 120.1a: damage can't be dealt to an object that's not a battle, a creature or a
    // luminary.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 5));
    let pw = h.add(ZoneKind::Battlefield, P2, Card::Luminary);
    let bt = h.add(ZoneKind::Battlefield, P2, Card::Battle);
    let land = h.add(ZoneKind::Battlefield, P2, Card::Land);
    let mut recips = rp(&[P2]);
    recips.extend(ro(&[c, pw, bt, land]));
    let cx = bind(ctx_src(P1, s), "r", recips);
    let r = run(h, DAMAGE, &cx, &deal(3, None, None)).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1, "one batch");
    let got: BTreeSet<_> = damages(&batches[0]).into_iter().collect();
    let want: BTreeSet<_> = [pplayer(P2), pobj(c), pobj(pw), pobj(bt)]
        .into_iter()
        .map(|t| (Some(s), Some(P1), t, 3, false))
        .collect();
    assert_eq!(got, want);
    assert_eq!(batches[0].len(), 4, "the land is not dealt damage");
    assert_eq!(r.after.life(P2), STARTING_LIFE - 3);
    assert_eq!(r.after.damage(c), 3);
    assert_eq!(r.after.damage(land), 0);
}

/// REQ-DSL-010: 0 or negative damage emits no event at all.
#[test]
fn d1_deal_damage_zero_and_negative_emit_nothing() {
    // CR 120.8: a source that would deal 0 damage does not deal damage at all.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let mut recips = rp(&[P2]);
    recips.extend(ro(&[c]));
    let cx = bind(ctx_src(P1, s), "r", recips);
    for n in [0, -1, i64::MIN] {
        let r = run(h.clone(), DAMAGE, &cx, &deal(n, None, None)).ok();
        no_events(&r);
        r.assert_world_unchanged();
        let r = run(h.clone(), DAMAGE, &cx, &deal(n, Some(true), None)).ok();
        no_events(&r);
    }
}

/// REQ-DSL-010: a source that left the battlefield still deals the damage, read from its last
/// known information.
#[test]
fn d1_deal_damage_source_gone_uses_lki() {
    // CR 113.7a: the source can still perform the action even though it no longer exists.
    // CR 608.2h: an object that left its zone is read from last known information.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let _ = h.setup_move(s, ZoneKind::Graveyard);
    assert!(h.zones.object(s).is_none());
    let cx = bind(ctx_src(P1, s), "r", rp(&[P2]));
    let r = run(h, DAMAGE, &cx, &deal(2, None, None)).ok();
    let d = damages(&r.executed_events());
    assert_eq!(d, vec![(Some(s), Some(P1), pplayer(P2), 2, false)]);
    assert_eq!(r.after.life(P2), STARTING_LIFE - 2);
}

/// REQ-DSL-010, REQ-DSL-011: divided damage asks the controller a DIVISION: each recipient at
/// least 1, summing to the total; the damage follows the answer.
#[test]
fn d1_deal_damage_divided_division_choice() {
    // CR 601.2d: each target must receive at least one of whatever is being divided.
    // CR 608.2d: untargeted division, each chosen player or object receives at least one.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 5));
    let mut recips = rp(&[P2]);
    recips.extend(ro(&[c]));
    let cx = bind(ctx_src(P1, s), "r", recips);
    let answer = divide(&[(ChoiceTarget::Player(P2), 1), (ChoiceTarget::Object(c), 2)]);
    let r = run_with(
        h.clone(),
        DAMAGE,
        &cx,
        &deal(3, Some(true), None),
        &[answer],
    )
    .ok();
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    let (total, recipients) = division(q);
    assert_eq!(total, 3);
    let targets: BTreeSet<ChoiceTarget> = recipients.iter().map(|(t, _)| *t).collect();
    assert_eq!(
        targets,
        [ChoiceTarget::Player(P2), ChoiceTarget::Object(c)].into()
    );
    assert!(recipients.iter().all(|(_, min)| *min == 1));
    let got: BTreeSet<_> = damages(&r.emitted_events().concat()).into_iter().collect();
    assert_eq!(
        got,
        [
            (Some(s), Some(P1), pplayer(P2), 1, false),
            (Some(s), Some(P1), pobj(c), 2, false)
        ]
        .into()
    );
    assert_eq!(r.after.life(P2), STARTING_LIFE - 1);
    assert_eq!(r.after.damage(c), 2);

    // A spec chooser divides instead.
    let s2 = spec(psel("ch"), ChoiceKind::Division);
    let cx2 = bind(cx, "ch", rp(&[P2]));
    let q = first_request(h, DAMAGE, &cx2, &deal(3, Some(true), Some(s2)));
    assert_eq!(q.chooser, P2);
}

/// REQ-DSL-011: divided DEAL_DAMAGE through `ChoiceSession`: a division giving a recipient 0
/// is rejected; resume equals replay.
#[test]
fn d1_deal_damage_divided_choice_protocol() {
    // CR 601.2d.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 5));
    let mut recips = rp(&[P2]);
    recips.extend(ro(&[c]));
    let cx = bind(ctx_src(P1, s), "r", recips);
    let good = divide(&[(ChoiceTarget::Player(P2), 2), (ChoiceTarget::Object(c), 2)]);
    let bad = divide(&[(ChoiceTarget::Player(P2), 0), (ChoiceTarget::Object(c), 4)]);
    let (q, after) = protocol_check(h, DAMAGE, &cx, &deal(4, Some(true), None), &[good], &bad);
    assert_eq!(q.chooser, P1);
    assert_eq!(after.life(P2), STARTING_LIFE - 2);
    assert_eq!(after.damage(c), 2);
}

/// REQ-DSL-010, REQ-EVENT-001: prevention and `Instead` replacement effects see the damage.
#[test]
fn d1_deal_damage_prevention_and_instead_apply() {
    // CR 614.6: a replaced event never happens; a modified event occurs instead.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let cx = bind(ctx_src(P1, s), "r", rp(&[P2]));
    let mut hp = h.clone();
    hp.register(fx(
        1,
        EventMatcher {
            affected_player: Some(P2),
            ..m(BusEventKind::Damage)
        },
        Action::Prevent { then: vec![] },
    ));
    let r = run(hp, DAMAGE, &cx, &deal(3, None, None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.life(P2), STARTING_LIFE);

    h.register(fx(
        2,
        m(BusEventKind::Damage),
        Action::Instead(vec![GameEvent::LifeChange {
            player: P1,
            delta: 3,
        }]),
    ));
    let r = run(h, DAMAGE, &cx, &deal(3, None, None)).ok();
    assert_eq!(r.applications(), vec![eid(2)]);
    assert_eq!(r.after.life(P2), STARTING_LIFE);
    assert_eq!(r.after.life(P1), STARTING_LIFE + 3);
}

/// REQ-DSL-010: `i64::MAX` damage neither panics nor wraps: success with a non-positive-wrap
/// outcome, or an error.
#[test]
fn d1_deal_damage_huge_amount_is_sane() {
    // CR 120.2b; R3 integer arithmetic must not overflow.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let cx = bind(ctx_src(P1, s), "r", rp(&[P2]));
    let r = run(h.clone(), DAMAGE, &cx, &deal(i64::MAX, None, None));
    if succeeded(&r) {
        assert!(
            r.after.life(P2) < STARTING_LIFE,
            "life did not wrap upwards"
        );
    }
    let cx = bind(ctx_src(P1, s), "r", ro(&[c]));
    let r = run(h, DAMAGE, &cx, &deal(i64::MAX, None, None));
    if succeeded(&r) {
        assert!(r.after.damage(c) > 0, "marked damage did not wrap");
    }
}

/// REQ-DSL-010: a recipient that is gone is ignored; the others are still dealt damage.
#[test]
fn d1_deal_damage_gone_recipient_ignored() {
    // CR 101.3.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let gone = h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 1));
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(3, 3));
    let _ = h.setup_move(gone, ZoneKind::Graveyard);
    let cx = bind(ctx_src(P1, s), "r", ro(&[gone, c]));
    let r = run(h, DAMAGE, &cx, &deal(2, None, None)).ok();
    assert_eq!(
        damages(&r.executed_events()),
        vec![(Some(s), Some(P1), pobj(c), 2, false)]
    );
}

// =============================================================================================
// D2 FIGHT
// =============================================================================================

fn fight() -> Instruction {
    Instruction::Fight {
        first: sel("a"),
        second: sel("b"),
    }
}

fn fight_ctx(a: ObjectId, b: ObjectId) -> EvalContext {
    bind(bind(ctx(P1), "a", ro(&[a])), "b", ro(&[b]))
}

/// REQ-DSL-010: two creatures fight: one batch of two non-combat Damage events, each equal to
/// the other's power.
#[test]
fn d2_fight_each_deals_damage_equal_to_its_power() {
    // CR 701.14a: each creature deals damage equal to its power to the other. CR 701.14d: the
    // damage dealt when a creature fights isn't combat damage.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 3));
    let b = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 4));
    let r = run(h, DAMAGE, &fight_ctx(a, b), &fight()).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1);
    let got: BTreeSet<_> = damages(&batches[0])
        .into_iter()
        .map(|(s, _, t, n, combat)| (s, t, n, combat))
        .collect();
    assert_eq!(
        got,
        [(Some(a), pobj(b), 3, false), (Some(b), pobj(a), 2, false)].into()
    );
    assert_eq!(r.after.damage(a), 2);
    assert_eq!(r.after.damage(b), 3);
}

/// REQ-DSL-010: if one creature is gone or is no longer a creature, neither deals damage.
#[test]
fn d2_fight_with_gone_or_noncreature_does_nothing() {
    // CR 701.14b: if one or both creatures are no longer on the battlefield or no longer
    // creatures, neither of them fights or deals damage.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 3));
    let b = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 4));
    let mut gone = h.clone();
    let _ = gone.setup_move(b, ZoneKind::Graveyard);
    let r = run(gone, DAMAGE, &fight_ctx(a, b), &fight()).ok();
    no_events(&r);

    let mut changed = h;
    changed.redefine(b, Card::Artifact);
    let r = run(changed, DAMAGE, &fight_ctx(a, b), &fight()).ok();
    no_events(&r);
    r.assert_world_unchanged();
}

/// REQ-DSL-010: a creature fighting itself deals twice its power to itself, as one event.
#[test]
fn d2_fight_itself_deals_twice_its_power() {
    // CR 701.14c: a creature that fights itself deals damage to itself equal to twice its
    // power.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 9));
    let r = run(h, DAMAGE, &fight_ctx(a, a), &fight()).ok();
    let d = damages(&r.emitted_events().concat());
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].0, d[0].2, d[0].3, d[0].4),
        (Some(a), pobj(a), 6, false)
    );
    assert_eq!(r.after.damage(a), 6);
}

/// REQ-DSL-010: a creature with power 0 or less deals no damage; the other still does.
#[test]
fn d2_fight_zero_power_creature_emits_no_event() {
    // CR 120.8: 0 damage is not dealt.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(0, 3));
    let b = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let r = run(h, DAMAGE, &fight_ctx(a, b), &fight()).ok();
    let d = damages(&r.emitted_events().concat());
    assert_eq!(d.len(), 1);
    assert_eq!((d[0].0, d[0].2, d[0].3), (Some(b), pobj(a), 2));
}

/// REQ-DSL-010, REQ-EVENT-001: a prevention effect sees the fight damage.
#[test]
fn d2_fight_prevention_applies() {
    // CR 614.6, CR 701.14a.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 3));
    let b = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 4));
    h.register(fx(
        1,
        EventMatcher {
            affected_object: Some(a),
            ..m(BusEventKind::Damage)
        },
        Action::Prevent { then: vec![] },
    ));
    let r = run(h, DAMAGE, &fight_ctx(a, b), &fight()).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.damage(a), 0);
    assert_eq!(r.after.damage(b), 3);
}

// =============================================================================================
// D3 BITE
// =============================================================================================

fn bite(source: ObjectSelectorAST) -> Instruction {
    Instruction::Bite {
        source,
        target: sel("t"),
    }
}

/// REQ-DSL-010: BITE: one Damage from the source to the target equal to the source's power;
/// the target deals nothing back.
#[test]
fn d3_bite_one_sided_damage_equal_to_power() {
    // CR 120.2b: the spell or ability specifies which object deals the damage.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(4, 4));
    let t = h.add(ZoneKind::Battlefield, P2, Card::Creature(5, 2));
    let cx = bind(bind(ctx(P1), "s", ro(&[s])), "t", ro(&[t]));
    let r = run(h, DAMAGE, &cx, &bite(sel("s"))).ok();
    let d = damages(&r.emitted_events().concat());
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].0, d[0].2, d[0].3, d[0].4),
        (Some(s), pobj(t), 4, false)
    );
    assert_eq!(r.after.damage(t), 4);
    assert_eq!(r.after.damage(s), 0);
}

/// REQ-DSL-010: a source that left the battlefield bites with its last known power.
#[test]
fn d3_bite_source_gone_uses_lki_power() {
    // CR 113.7a, CR 608.2h.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(4, 4));
    let t = h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 9));
    let _ = h.setup_move(s, ZoneKind::Graveyard);
    let cx = bind(ctx_src(P1, s), "t", ro(&[t]));
    let r = run(h, DAMAGE, &cx, &bite(self_sel())).ok();
    let d = damages(&r.executed_events());
    assert_eq!(d.len(), 1);
    assert_eq!((d[0].0, d[0].2, d[0].3), (Some(s), pobj(t), 4));
    assert_eq!(r.after.damage(t), 4);
}

/// REQ-DSL-010: power 0 or less, or an illegal target, deals nothing.
#[test]
fn d3_bite_zero_power_or_illegal_target_does_nothing() {
    // CR 120.8; CR 120.1a.
    let mut h = Host::new();
    let weak = h.add(ZoneKind::Battlefield, P1, Card::Creature(0, 4));
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 3));
    let t = h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 1));
    let land = h.add(ZoneKind::Battlefield, P2, Card::Land);
    let cx = bind(bind(ctx(P1), "s", ro(&[weak])), "t", ro(&[t]));
    let r = run(h.clone(), DAMAGE, &cx, &bite(sel("s"))).ok();
    no_events(&r);
    let cx = bind(bind(ctx(P1), "s", ro(&[s])), "t", ro(&[land]));
    let r = run(h, DAMAGE, &cx, &bite(sel("s"))).ok();
    no_events(&r);
    r.assert_world_unchanged();
}

/// REQ-DSL-010, REQ-EVENT-001: a damage-modifying replacement sees the bite.
#[test]
fn d3_bite_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let t = h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 9));
    h.register(fx(
        1,
        m(BusEventKind::Damage),
        Action::Modify(Modification::Amount(AmountOp::Add(1))),
    ));
    let cx = bind(bind(ctx(P1), "s", ro(&[s])), "t", ro(&[t]));
    let r = run(h, DAMAGE, &cx, &bite(sel("s"))).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.damage(t), 3);
}

// =============================================================================================
// D4 GAIN_LIFE / LOSE_LIFE and D5 SET_LIFE
// =============================================================================================

/// REQ-DSL-010, REQ-CORE-006: GAIN_LIFE and LOSE_LIFE emit one batch of LifeChanges in APNAP
/// order (active player not in the first seat).
#[test]
fn d4_gain_and_lose_life_one_batch_apnap() {
    // CR 119.3: a player gains or loses life. CR 608.2f: APNAP order.
    let h = Host::three(P2);
    let r = run(h.clone(), DAMAGE, &ctx(P1), &gain(all_players(), 3)).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1);
    assert_eq!(life_changes(&batches[0]), vec![(P2, 3), (P3, 3), (P1, 3)]);
    for p in [P1, P2, P3] {
        assert_eq!(r.after.life(p), STARTING_LIFE + 3);
    }
    let r = run(h, DAMAGE, &ctx(P1), &lose(all_players(), 4)).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        life_changes(&batches[0]),
        vec![(P2, -4), (P3, -4), (P1, -4)]
    );
    assert_eq!(r.after.life(P3), STARTING_LIFE - 4);
}

/// REQ-DSL-010: 0 or negative amounts emit nothing.
#[test]
fn d4_gain_and_lose_zero_and_negative_emit_nothing() {
    // CR 119.9: if a player gains 0 life, no life gain event has occurred.
    let h = Host::new();
    for n in [0, -1, i64::MIN] {
        for instr in [gain(you(), n), lose(you(), n)] {
            let r = run(h.clone(), DAMAGE, &ctx(P1), &instr).ok();
            no_events(&r);
            r.assert_world_unchanged();
        }
    }
}

/// REQ-DSL-010: a player who can't gain (or lose) life is skipped; the others are not.
#[test]
fn d4_prohibited_players_are_skipped() {
    // CR 101.3, CR 609.3.
    let mut h = Host::three(P1);
    h.ban(Ban::GainLife(P3));
    h.ban(Ban::LoseLife(P2));
    let r = run(h.clone(), DAMAGE, &ctx(P1), &gain(all_players(), 2)).ok();
    assert_eq!(
        life_changes(&r.emitted_events().concat()),
        vec![(P1, 2), (P2, 2)]
    );
    assert_eq!(r.after.life(P3), STARTING_LIFE);
    let r = run(h, DAMAGE, &ctx(P1), &lose(all_players(), 2)).ok();
    assert_eq!(
        life_changes(&r.emitted_events().concat()),
        vec![(P1, -2), (P3, -2)]
    );
}

/// REQ-DSL-010, REQ-EVENT-001: life-change replacements see gain, loss and set.
#[test]
fn d4_d5_life_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    h.register(fx(
        1,
        EventMatcher {
            affected_player: Some(P1),
            ..m(BusEventKind::LifeChange)
        },
        Action::Modify(Modification::Amount(AmountOp::Mul(2))),
    ));
    let r = run(h.clone(), DAMAGE, &ctx(P1), &gain(you(), 3)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.life(P1), STARTING_LIFE + 6);
    let r = run(h.clone(), DAMAGE, &ctx(P1), &lose(you(), 3)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.life(P1), STARTING_LIFE - 6);
    let r = run(h, DAMAGE, &ctx(P1), &set_life(you(), 25)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.life(P1), STARTING_LIFE + 10);
}

/// REQ-DSL-010: `i64::MAX` life gain neither panics nor wraps; huge loss neither.
#[test]
fn d4_huge_life_amounts_are_sane() {
    // CR 119.3; R3 integer arithmetic must not overflow.
    let h = Host::new();
    let r = run(h.clone(), DAMAGE, &ctx(P1), &gain(you(), i64::MAX));
    if succeeded(&r) {
        assert!(r.after.life(P1) >= STARTING_LIFE, "no wrap-around");
    }
    let r = run(h, DAMAGE, &ctx(P1), &lose(you(), i64::MAX));
    if succeeded(&r) {
        assert!(r.after.life(P1) < STARTING_LIFE, "no wrap-around");
    }
}

/// REQ-DSL-010: SET_LIFE emits the difference; the same total emits nothing; a gain blocked by
/// GainLife and a loss blocked by LoseLife do not happen.
#[test]
fn d5_set_life_difference_and_prohibitions() {
    // CR 119.5: the player gains or loses the necessary amount of life. CR 119.7 / 119.8: a
    // player who can't gain (lose) life can't end up higher (lower).
    let h = Host::new();
    let r = run(h.clone(), DAMAGE, &ctx(P1), &set_life(you(), 15)).ok();
    assert_eq!(life_changes(&r.emitted_events().concat()), vec![(P1, -5)]);
    assert_eq!(r.after.life(P1), 15);
    let r = run(h.clone(), DAMAGE, &ctx(P1), &set_life(you(), 27)).ok();
    assert_eq!(life_changes(&r.emitted_events().concat()), vec![(P1, 7)]);

    let r = run(h.clone(), DAMAGE, &ctx(P1), &set_life(you(), STARTING_LIFE)).ok();
    no_events(&r);

    let mut no_gain = h.clone();
    no_gain.ban(Ban::GainLife(P1));
    let r = run(no_gain.clone(), DAMAGE, &ctx(P1), &set_life(you(), 25)).ok();
    no_events(&r);
    assert_eq!(r.after.life(P1), STARTING_LIFE);
    let r = run(no_gain, DAMAGE, &ctx(P1), &set_life(you(), 10)).ok();
    assert_eq!(r.after.life(P1), 10, "a loss is still possible");

    let mut no_loss = h;
    no_loss.ban(Ban::LoseLife(P1));
    let r = run(no_loss.clone(), DAMAGE, &ctx(P1), &set_life(you(), 10)).ok();
    no_events(&r);
    assert_eq!(r.after.life(P1), STARTING_LIFE);
    let r = run(no_loss, DAMAGE, &ctx(P1), &set_life(you(), 30)).ok();
    assert_eq!(r.after.life(P1), 30, "a gain is still possible");
}

// =============================================================================================
// D6 PREVENT
// =============================================================================================

/// REQ-DSL-010, REQ-EVENT-001: PREVENT with an amount registers one prevention effect (a pool
/// of that size), expires it with the duration, emits nothing; damage through the real bus is
/// reduced and the pool is used up.
#[test]
fn d6_prevent_amount_is_a_pool() {
    // CR 614.6 (a prevention effect applies to the damage event); CR 611.2a (duration).
    let h = Host::new();
    let r = run(h, DAMAGE, &ctx(P1), &prevent(Some(3), None)).ok();
    no_events(&r);
    assert!(r.emitted().is_empty());
    let added = new_effects(&r);
    assert_eq!(added.len(), 1, "one prevention effect");
    assert_eq!(r.after.expired(), vec![(added[0], eot())]);
    let (h, rep) = bus(r.after, vec![dmg(None, None, pplayer(P2), 5)]);
    assert!(rep.applications.contains(&added[0]));
    assert_eq!(h.life(P2), STARTING_LIFE - 2);
    let (h, _) = bus(h, vec![dmg(None, None, pplayer(P2), 5)]);
    assert_eq!(h.life(P2), STARTING_LIFE - 7, "the pool is used up");
}

/// REQ-DSL-010: PREVENT without an amount prevents all damage, again and again.
#[test]
fn d6_prevent_all_damage() {
    // CR 614.6.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let r = run(h, DAMAGE, &ctx(P1), &prevent(None, None)).ok();
    assert_eq!(new_effects(&r).len(), 1);
    assert_eq!(r.after.expired().len(), 1);
    let (h, _) = bus(r.after, vec![dmg(None, None, pplayer(P2), 5)]);
    let (h, _) = bus(h, vec![dmg(None, None, pobj(c), 4)]);
    assert_eq!(h.life(P2), STARTING_LIFE);
    assert_eq!(h.damage(c), 0);
}

/// REQ-DSL-010: `combatOnly` prevents combat damage only.
#[test]
fn d6_prevent_combat_only() {
    // CR 614.6.
    let h = Host::new();
    let r = run(h, DAMAGE, &ctx(P1), &prevent(None, Some(true))).ok();
    let (h, _) = bus(r.after, vec![dmg(None, None, pplayer(P2), 4)]);
    assert_eq!(h.life(P2), STARTING_LIFE - 4, "non-combat damage is dealt");
    let combat = GameEvent::Damage {
        source: None,
        source_controller: None,
        target: pplayer(P2),
        amount: 4,
        combat: true,
    };
    let (h, _) = bus(h, vec![combat]);
    assert_eq!(h.life(P2), STARTING_LIFE - 4, "combat damage is prevented");
}

/// REQ-DSL-010, CR 615.2. Mixed simultaneous damage keeps its source identities.
#[test]
fn d6_prevent_with_source_only_blocks_named_object() {
    let mut h = Host::new();
    let s = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let cx = ctx_src(P1, s);
    let instr = Instruction::Prevent {
        duration: eot(),
        source: Some(self_sel()),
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
    let other = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let r = run(h, DAMAGE, &cx, &instr).ok();
    let (h, report) = bus(
        r.after,
        vec![
            dmg(Some(s), Some(P2), pplayer(P1), 5),
            dmg(Some(other), Some(P2), pplayer(P1), 3),
        ],
    );
    assert_eq!(report.prevented, 5);
    assert_eq!(h.life(P1), STARTING_LIFE - 3);
}

// =============================================================================================
// D7 DESTROY and D9 REGENERATE
// =============================================================================================

/// REQ-DSL-010: DESTROY moves battlefield objects to their owners' graveyards in one batch,
/// cause Destroy; objects elsewhere are ignored.
#[test]
fn d7_destroy_battlefield_objects_to_owners_graveyards() {
    // CR 701.8a: to destroy a permanent, move it from the battlefield to its owner's
    // graveyard.
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let c2 = h.add_controlled(ZoneKind::Battlefield, P2, Some(P1), Card::Artifact);
    let g = h.add(ZoneKind::Graveyard, P1, Card::Creature(1, 1));
    let cx = bind(ctx(P1), "o", ro(&[c1, c2, g]));
    let r = run(h, DAMAGE, &cx, &destroy("o", None)).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1);
    let zc = zone_changes(&batches[0]);
    assert_eq!(
        zc.iter().map(|z| z.0).collect::<BTreeSet<_>>(),
        [c1, c2].into()
    );
    for (_, req, cause) in &zc {
        assert_eq!(req.to, ZoneKind::Graveyard);
        assert_eq!(*cause, ZoneChangeCause::Destroy);
    }
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Graveyard(P1)));
    assert_eq!(r.after.zone_of_card(c2), Some(ZoneId::Graveyard(P2)));
    assert_eq!(
        r.after.zones.object(g).expect("unmoved").zone,
        ZoneId::Graveyard(P1)
    );
}

/// REQ-DSL-010: a permanent that can't be destroyed is skipped; a gone one is ignored; the
/// others are destroyed.
#[test]
fn d7_destroy_prohibited_and_gone_are_skipped() {
    // CR 101.3; CR 702.12b (a permanent that can't be destroyed).
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let c2 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let gone = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let _ = h.setup_move(gone, ZoneKind::Exile);
    h.ban(Ban::Destroy(c1));
    let cx = bind(ctx(P1), "o", ro(&[gone, c1, c2]));
    let r = run(h, DAMAGE, &cx, &destroy("o", None)).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.iter().map(|z| z.0).collect::<Vec<_>>(), vec![c2]);
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Battlefield));
    assert_eq!(r.after.zone_of_card(gone), Some(ZoneId::Exile));
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the destroy zone change applies.
#[test]
fn d7_destroy_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Destroy),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let cx = bind(ctx(P1), "o", ro(&[c]));
    let r = run(h, DAMAGE, &cx, &destroy("o", None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(c), Some(ZoneId::Exile));
}

/// REQ-DSL-010, REQ-EVENT-001: REGENERATE adds one shield per permanent, expiring at end of
/// turn, with no event; the next DESTROY is replaced (not moved, tapped, damage cleared and
/// removed from combat once); the shield is spent; the next DESTROY destroys.
#[test]
fn d7_d9_regeneration_shield_replaces_destroy_once() {
    // CR 701.19a: the next time it would be destroyed this turn, instead remove all damage
    // marked on it and its controller taps it; remove it from combat.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let cx = bind(ctx(P1), "o", ro(&[c]));
    let r = run(h, DAMAGE, &cx, &regenerate("o")).ok();
    assert!(r.emitted().is_empty(), "no game event");
    let shields = new_effects(&r);
    assert_eq!(shields.len(), 1, "exactly one shield");
    assert_eq!(
        r.after.expired(),
        vec![(shields[0], DurationAST::UntilEndOfTurn)]
    );
    assert!(!r.after.tapped(c));

    let r = run(r.after, DAMAGE, &cx, &destroy("o", None)).ok();
    assert_eq!(
        r.after.zones.object(c).expect("still there").zone,
        ZoneId::Battlefield
    );
    assert!(r.after.tapped(c), "regenerated permanent is tapped");
    assert_eq!(
        r.calls()
            .iter()
            .filter(|x| **x == HostCall::ClearDamage(c))
            .count(),
        1
    );
    assert!(r.applications().contains(&shields[0]));
    assert!(
        r.after.registry.get(shields[0]).is_none(),
        "the shield is spent"
    );

    let r = run(r.after, DAMAGE, &cx, &destroy("o", None)).ok();
    assert_eq!(r.after.zone_of_card(c), Some(ZoneId::Graveyard(P1)));
    assert!(!r.calls().contains(&HostCall::ClearDamage(c)));
}

/// REQ-DSL-010: "can't be regenerated" ignores the shield: the permanent dies.
#[test]
fn d7_destroy_no_regeneration_ignores_shield() {
    // CR 701.19c: a "can't be regenerated" effect causes regeneration shields to not apply.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let cx = bind(ctx(P1), "o", ro(&[c]));
    let r = run(h, DAMAGE, &cx, &regenerate("o")).ok();
    let r = run(r.after, DAMAGE, &cx, &destroy("o", Some(true))).ok();
    assert_eq!(r.after.zone_of_card(c), Some(ZoneId::Graveyard(P1)));
    assert!(!r.calls().contains(&HostCall::ClearDamage(c)));
}

/// REQ-DSL-010: REGENERATE gives exactly one shield to each battlefield permanent that may be
/// regenerated, and none elsewhere.
#[test]
fn d9_regenerate_one_shield_per_permanent() {
    // CR 701.19a; CR 101.3.
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let c2 = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let banned = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let g = h.add(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
    h.ban(Ban::Regenerate(banned));
    let cx = bind(ctx(P1), "o", ro(&[c1, c2, banned, g]));
    let r = run(h, DAMAGE, &cx, &regenerate("o")).ok();
    let shields = new_effects(&r);
    assert_eq!(shields.len(), 2);
    let expired: BTreeSet<EffectId> = r.after.expired().into_iter().map(|(id, _)| id).collect();
    assert_eq!(expired, shields.iter().copied().collect());
    assert!(
        r.after
            .expired()
            .iter()
            .all(|(_, d)| *d == DurationAST::UntilEndOfTurn)
    );
    assert!(r.emitted().is_empty());
    // The banned permanent is destroyed; the shielded ones are not.
    let cx = bind(ctx(P1), "o", ro(&[c1, c2, banned]));
    let r = run(r.after, DAMAGE, &cx, &destroy("o", None)).ok();
    assert_eq!(r.after.zone_of_card(banned), Some(ZoneId::Graveyard(P1)));
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Battlefield));
    assert_eq!(r.after.zone_of_card(c2), Some(ZoneId::Battlefield));
}

/// REQ-DSL-010: a regeneration shield applies only to destruction: a sacrifice is not saved.
#[test]
fn d8_d9_sacrifice_ignores_regeneration_shield() {
    // CR 701.21a: sacrificing doesn't destroy it, so regeneration can't affect it.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let cx = bind(ctx(P1), "o", ro(&[c]));
    let r = run(h, DAMAGE, &cx, &regenerate("o")).ok();
    let shields = new_effects(&r);
    let r = run(r.after, DAMAGE, &ctx(P1), &sacrifice(you(), 1, None)).ok();
    assert_eq!(r.after.zone_of_card(c), Some(ZoneId::Graveyard(P1)));
    assert!(!r.applications().contains(&shields[0]));
    assert!(!r.calls().contains(&HostCall::ClearDamage(c)));
}

// =============================================================================================
// D8 SACRIFICE
// =============================================================================================

/// REQ-DSL-010, REQ-DSL-011: the sacrificing player chooses among the matching permanents
/// they control (min = max = n); cause Sacrifice; to the owner's graveyard.
#[test]
fn d8_sacrifice_player_chooses_among_controlled_matching() {
    // CR 701.21a: its controller moves it from the battlefield directly to its owner's
    // graveyard; a player can't sacrifice a permanent they don't control.
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c2 = h.add_controlled(ZoneKind::Battlefield, P2, Some(P1), Card::Creature(2, 2));
    let _land = h.add(ZoneKind::Battlefield, P1, Card::Land);
    let _theirs = h.add(ZoneKind::Battlefield, P2, Card::Creature(3, 3));
    let r = run_with(
        h,
        DAMAGE,
        &ctx(P1),
        &sacrifice(you(), 1, None),
        &[pick(&[c2])],
    )
    .ok();
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (1, 1));
    assert_eq!(candidates(q), vec![c1, c2]);
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 1);
    assert_eq!(zc[0].0, c2);
    assert_eq!(zc[0].1.to, ZoneKind::Graveyard);
    assert_eq!(zc[0].2, ZoneChangeCause::Sacrifice);
    assert_eq!(r.after.zone_of_card(c2), Some(ZoneId::Graveyard(P2)));
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Battlefield));
}

/// REQ-DSL-010: only graveyard ordering when every candidate must be sacrificed; a permanent that can't
/// be sacrificed is not a candidate.
#[test]
fn d8_sacrifice_no_question_when_forced_and_prohibited_excluded() {
    // CR 609.3, CR 701.21a.
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c2 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let r = drive(
        h.clone(),
        DAMAGE,
        &ctx(P1),
        &sacrifice(you(), 5, None),
        |_, q| {
            assert_eq!(q.chooser, P1);
            assert_eq!(order_cards(q), vec![c1, c2]);
            order_answer(q, &[c2, c1])
        },
    )
    .ok();
    assert_eq!(r.requests.len(), 1);
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Graveyard(P1)));
    assert_eq!(r.after.zone_of_card(c2), Some(ZoneId::Graveyard(P1)));

    h.ban(Ban::Sacrifice(c1));
    let r = run(h, DAMAGE, &ctx(P1), &sacrifice(you(), 1, None)).ok();
    assert_eq!(r.after.zone_of_card(c1), Some(ZoneId::Battlefield));
    assert_eq!(r.after.zone_of_card(c2), Some(ZoneId::Graveyard(P1)));
}

/// REQ-DSL-011: a spec chooser chooses; a random spec asks only for graveyard order and is deterministic.
#[test]
fn d8_sacrifice_spec_chooser_and_random() {
    // CR 701.21a.
    let mut h = Host::new();
    for _ in 0..4 {
        h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 1));
    }
    let cx = bind(bind(ctx(P1), "v", rp(&[P2])), "ch", rp(&[P1]));
    let q = first_request(
        h.clone(),
        DAMAGE,
        &cx,
        &sacrifice(psel("v"), 2, Some(spec(psel("ch"), ChoiceKind::Objects))),
    );
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (2, 2));

    let mut s = spec(psel("v"), ChoiceKind::Objects);
    s.random = Some(true);
    let instr = sacrifice(psel("v"), 2, Some(s));
    let r1 = drive(h.clone(), DAMAGE, &cx, &instr, |_, q| {
        assert_eq!(q.chooser, P2);
        let cards = order_cards(q);
        assert_eq!(cards.len(), 2);
        order_answer(q, &cards)
    })
    .ok();
    assert_eq!(r1.requests.len(), 1);
    let r2 = run_with(h, DAMAGE, &cx, &instr, &r1.answers).ok();
    assert!(!r1.after.random_calls.is_empty());
    assert_eq!(r1.after.contents(ZoneId::Graveyard(P2)).len(), 2);
    assert_eq!(r1.hash, r2.hash);
}

/// REQ-DSL-011: SACRIFICE through `ChoiceSession`.
#[test]
fn d8_sacrifice_choice_protocol() {
    // CR 701.21a.
    let mut h = Host::new();
    let c1 = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c2 = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let c3 = h.add(ZoneKind::Battlefield, P1, Card::Creature(3, 3));
    let (q, after) = protocol_check(
        h,
        DAMAGE,
        &ctx(P1),
        &sacrifice(you(), 2, None),
        &[
            pick(&[c1, c3]),
            fineprint_core::choice::ChoiceResponse::SubmitOrdering {
                top: vec![],
                bottom: vec![],
                graveyard: vec![c3, c1],
            },
        ],
        &pick(&[c1, c2, c3]),
    );
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (2, 2));
    assert_eq!(after.zone_of_card(c2), Some(ZoneId::Battlefield));
    assert_eq!(after.contents(ZoneId::Graveyard(P1)).len(), 2);
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the sacrifice zone change applies.
#[test]
fn d8_sacrifice_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let c = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Sacrifice),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let r = run(h, DAMAGE, &ctx(P1), &sacrifice(you(), 1, None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(c), Some(ZoneId::Exile));
}

/// REQ-DSL-010: sacrifice 0 or less sacrifices nothing.
#[test]
fn d8_sacrifice_zero_and_negative_do_nothing() {
    // CR 101.3.
    let mut h = Host::new();
    h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    for n in [0, -1, i64::MIN] {
        let r = run(h.clone(), DAMAGE, &ctx(P1), &sacrifice(you(), n, None)).ok();
        assert!(r.executed_events().is_empty());
        r.assert_world_unchanged();
    }
}

// =============================================================================================
// D10 COUNTER_SPELL
// =============================================================================================

fn pay_life() -> Vec<CostAST> {
    vec![CostAST::PayLife { amount: lit(2) }]
}

/// REQ-DSL-010: COUNTER_SPELL moves a spell from the stack to its owner's graveyard, cause
/// CounterSpell; an object not on the stack is not countered.
#[test]
fn d10_counter_spell_to_owners_graveyard() {
    // CR 701.6a: a countered spell is put into its owner's graveyard.
    let mut h = Host::new();
    let s = h.add_controlled(ZoneKind::Stack, P2, Some(P1), Card::Instant);
    let bf = h.add(ZoneKind::Battlefield, P2, Card::Creature(1, 1));
    let cx = bind(ctx(P2), "o", ro(&[s, bf]));
    let r = run(h, DAMAGE, &cx, &counter("o", None)).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 1);
    assert_eq!(zc[0].0, s);
    assert_eq!(zc[0].1.to, ZoneKind::Graveyard);
    assert_eq!(zc[0].2, ZoneChangeCause::CounterSpell);
    assert_eq!(r.after.zone_of_card(s), Some(ZoneId::Graveyard(P2)));
    assert!(r.after.contents(ZoneId::Graveyard(P1)).is_empty());
    assert_eq!(r.after.zone_of_card(bf), Some(ZoneId::Battlefield));
    assert!(r.after.contents(ZoneId::Stack).is_empty());
}

/// REQ-DSL-010: a spell that can't be countered is skipped.
#[test]
fn d10_counter_spell_prohibited_is_skipped() {
    // CR 101.3.
    let mut h = Host::new();
    let s1 = h.add(ZoneKind::Stack, P1, Card::Instant);
    let s2 = h.add(ZoneKind::Stack, P2, Card::Instant);
    h.ban(Ban::Counter(s1));
    let cx = bind(ctx(P1), "o", ro(&[s1, s2]));
    let r = run(h, DAMAGE, &cx, &counter("o", None)).ok();
    assert_eq!(r.after.zone_of_card(s1), Some(ZoneId::Stack));
    assert_eq!(r.after.zone_of_card(s2), Some(ZoneId::Graveyard(P2)));
}

/// REQ-DSL-010: "unless": the spell's controller is asked to pay once per spell; paying
/// leaves the spell, not paying counters it.
#[test]
fn d10_counter_spell_unless_paid() {
    // CR 118.12a: "[Do something] unless [a player does something else]".
    let mut h = Host::new();
    let src = h.add(ZoneKind::Battlefield, P1, Card::Artifact);
    let s = h.add_controlled(ZoneKind::Stack, P2, Some(P2), Card::Instant);
    let cx = bind(ctx_src(P1, src), "o", ro(&[s]));
    let want_call = HostCall::PayUnless {
        payer: P2,
        cost: pay_life(),
        source: Some(src),
    };
    let mut pays = h.clone();
    pays.unless_pays = true;
    let r = run(pays, DAMAGE, &cx, &counter("o", Some(pay_life()))).ok();
    assert_eq!(r.calls(), vec![want_call.clone()]);
    assert_eq!(r.after.zone_of_card(s), Some(ZoneId::Stack));
    assert!(r.executed_events().is_empty());

    let r = run(h.clone(), DAMAGE, &cx, &counter("o", Some(pay_life()))).ok();
    assert_eq!(r.calls(), vec![want_call]);
    assert_eq!(r.after.zone_of_card(s), Some(ZoneId::Graveyard(P2)));

    // Two spells: one payment question each.
    let mut two = h;
    let s2 = two.add_controlled(ZoneKind::Stack, P1, Some(P1), Card::Instant);
    let cx = bind(ctx_src(P1, src), "o", ro(&[s, s2]));
    let r = run(two, DAMAGE, &cx, &counter("o", Some(pay_life()))).ok();
    let payers: BTreeSet<PlayerId> = r
        .calls()
        .iter()
        .filter_map(|c| match c {
            HostCall::PayUnless { payer, .. } => Some(*payer),
            _ => None,
        })
        .collect();
    assert_eq!(r.calls().len(), 2);
    assert_eq!(payers, [P1, P2].into());
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the counter zone change applies.
#[test]
fn d10_counter_spell_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let s = h.add(ZoneKind::Stack, P2, Card::Instant);
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::CounterSpell),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let cx = bind(ctx(P1), "o", ro(&[s]));
    let r = run(h, DAMAGE, &cx, &counter("o", None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(s), Some(ZoneId::Exile));
}

// =============================================================================================
// wrong family, determinism, property
// =============================================================================================

/// REQ-DSL-010: a zone-family or unrelated instruction given to the damage entry point is a
/// `wrong instruction family:` error and changes nothing.
#[test]
fn damage_entry_rejects_wrong_family() {
    // Brief: Procedure error starting `wrong instruction family:`.
    let h = Host::new();
    for instr in [
        Instruction::Shuffle { player: you() },
        Instruction::Populate,
    ] {
        let r = run(h.clone(), DAMAGE, &ctx(P1), &instr);
        assert!(
            r.procedure_error().starts_with("wrong instruction family:"),
            "{}",
            r.procedure_error()
        );
        r.assert_world_unchanged();
    }
    let r = run(h, ZONE, &ctx(P1), &gain(you(), 2));
    assert!(r.procedure_error().starts_with("wrong instruction family:"));
    r.assert_world_unchanged();
}

/// REQ-CORE-006: the same instruction on two clones gives identical event logs and hashes.
#[test]
fn damage_instructions_are_deterministic_on_clones() {
    // CR 608.2f, CR 701.21a.
    let mut h = Host::three(P3);
    let s = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let a = h.add(ZoneKind::Battlefield, P2, Card::Creature(3, 3));
    let b = h.add(ZoneKind::Battlefield, P3, Card::Creature(1, 4));
    let mut rs = rp(&[P1, P2, P3]);
    rs.extend(ro(&[a, b]));
    let cx = bind(
        bind(bind(ctx_src(P1, s), "r", rs), "a", ro(&[a])),
        "b",
        ro(&[b]),
    );
    let cx = bind(cx, "o", ro(&[a, b]));
    let mut rnd = spec(you(), ChoiceKind::Objects);
    rnd.random = Some(true);
    for instr in [
        deal(2, None, None),
        fight(),
        gain(all_players(), 2),
        lose(all_players(), 1),
        destroy("o", None),
        sacrifice(all_players(), 1, Some(rnd)),
    ] {
        let x = run(h.clone(), DAMAGE, &cx, &instr).ok();
        let y = run(h.clone(), DAMAGE, &cx, &instr).ok();
        assert_eq!(x.hash, y.hash, "{instr:?}");
        assert_eq!(x.after.emitted, y.after.emitted);
        assert_eq!(bytes(&x.after.events), bytes(&y.after.events));
    }
}

/// A random valid damage-family instruction for the property test.
fn random_damage_instruction(rng: &mut Lcg, h: &Host) -> (Instruction, EvalContext) {
    let players = [P1, P2, P3];
    let n = rng.range(-2, 7);
    let pl = if rng.below(2) == 0 {
        all_players()
    } else {
        you()
    };
    let controller = rng.pick(&players);
    let all = h.zones.all_object_ids();
    let bf = h.contents(ZoneId::Battlefield);
    let mut chosen = Vec::new();
    for o in &all {
        if rng.below(3) == 0 {
            chosen.push(*o);
        }
    }
    let mut recips = Vec::new();
    for p in players {
        if rng.below(2) == 0 {
            recips.push(p);
        }
    }
    let mut r = rp(&recips);
    r.extend(ro(&chosen));
    let pick_bf = |rng: &mut Lcg| -> Vec<ObjectId> {
        if bf.is_empty() {
            Vec::new()
        } else {
            vec![rng.pick(&bf)]
        }
    };
    let source = if bf.is_empty() {
        None
    } else {
        Some(rng.pick(&bf))
    };
    let mut cx = ctx(controller);
    cx.source = source;
    let a = pick_bf(rng);
    let b = pick_bf(rng);
    let cx = bind(
        bind(bind(bind(cx, "r", r), "o", ro(&chosen)), "a", ro(&a)),
        "b",
        ro(&b),
    );
    let cx = bind(bind(cx, "s", ro(&a)), "t", ro(&b));
    let instr = match rng.below(11) {
        0 => deal(n, None, None),
        1 => fight(),
        2 => Instruction::Bite {
            source: sel("s"),
            target: sel("t"),
        },
        3 => gain(pl, n),
        4 => lose(pl, n),
        5 => set_life(pl, n.abs() * 5),
        6 => destroy("o", Some(rng.below(2) == 0)),
        7 => sacrifice(pl, n, None),
        8 => regenerate("o"),
        9 => counter("o", None),
        _ => prevent(if n > 0 { Some(n) } else { None }, Some(rng.below(2) == 0)),
    };
    (instr, cx)
}

/// REQ-CORE-006, REQ-DSL-010: 200 seeded random valid damage-family instructions never panic,
/// always succeed, are reproducible, keep every object in exactly one zone, and leave each
/// life total equal to the starting life plus the executed LifeChange deltas minus the
/// executed damage to that player.
#[test]
fn damage_property_random_instructions_keep_state_consistent() {
    // CR 119.3, CR 120.3a (damage to a player causes life loss); CR 400.7.
    let kinds = [
        Card::Land,
        Card::Instant,
        Card::Artifact,
        Card::Creature(1, 1),
        Card::Creature(3, 2),
        Card::Creature(0, 4),
        Card::Luminary,
    ];
    for seed in 0..200_u64 {
        let mut rng = Lcg::new(seed ^ 0xD);
        let mut h = Host::with(3, rng.pick(&[P1, P2, P3]), seed);
        for p in [P1, P2, P3] {
            for _ in 0..rng.below(4) {
                h.add(ZoneKind::Battlefield, p, rng.pick(&kinds));
            }
            for _ in 0..rng.below(2) {
                h.add(ZoneKind::Stack, p, Card::Instant);
            }
            for _ in 0..rng.below(2) {
                h.add(ZoneKind::Graveyard, p, rng.pick(&kinds));
            }
        }
        let (instr, cx) = random_damage_instruction(&mut rng, &h);
        let count = h.zones.all_object_ids().len();
        let r = run_defaults(h.clone(), DAMAGE, &cx, &instr);
        assert!(r.out.is_ok(), "seed {seed}: {instr:?} -> {:?}", r.out);
        r.after.assert_zones_consistent();
        assert_eq!(r.after.zones.all_object_ids().len(), count, "seed {seed}");
        for p in [P1, P2, P3] {
            let mut expected = STARTING_LIFE;
            for batch in r.after.events.log().batches() {
                for e in &batch.events {
                    match e.instance.event() {
                        GameEvent::LifeChange { player, delta } if *player == p => {
                            expected += delta;
                        }
                        GameEvent::Damage {
                            target: DamageTarget::Player(q),
                            amount,
                            ..
                        } if *q == p => expected -= amount,
                        _ => {}
                    }
                }
            }
            assert_eq!(r.after.life(p), expected, "seed {seed}: life of {p:?}");
        }
        let again = run_defaults(h, DAMAGE, &cx, &instr);
        assert_eq!(again.hash, r.hash, "seed {seed}: reproducible");
    }
}
