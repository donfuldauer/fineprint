// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the counter instructions of `fineprint_core::effects`
//! (PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS, PROLIFERATE), the counter-backed rules of
//! shield, stun and finality counters and rad counters (REQ-DSL-010, REQ-SUB-002, supporting
//! REQ-DSL-011, REQ-EVENT-001, REQ-CORE-006), written from the work-item brief only (scenarios
//! C1-C9, T10 counter half, T11). Synthetic cards only (R5). No `.pzl` scenarios: the reference
//! scenario host cannot resolve stack objects, so every test drives the entry points directly
//! through the real replacement bus in a synthetic host.

mod spec_effects_tokens_support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use spec_effects_tokens_support::*;

const COUNTER: Family = Family::Counter;

fn put(objects: ObjectSelectorAST, kind: &str, n: i64) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects,
        kind: kind.to_string(),
        count: lit(n),
    }
}

fn remove(objects: ObjectSelectorAST, kind: &str, n: i64) -> Instruction {
    Instruction::RemoveCounters {
        objects,
        kind: kind.to_string(),
        count: lit(n),
    }
}

fn mv(kind: &str, n: i64) -> Instruction {
    Instruction::MoveCounters {
        from: sel("f"),
        to: sel("t"),
        kind: kind.to_string(),
        count: lit(n),
    }
}

fn proliferate(choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Proliferate { choice }
}

fn on(objects: &[ObjectId]) -> EvalContext {
    bind(ctx(P1), "x", ro(objects))
}

fn mv_ctx(from: &[ObjectId], to: &[ObjectId]) -> EvalContext {
    bind(bind(ctx(P1), "f", ro(from)), "t", ro(to))
}

/// Puts `n` counters of `kind` on `object` through PUT_COUNTERS (so its rules register).
fn put_on(h: Host, object: ObjectId, kind: &str, n: i64) -> Host {
    run(h, COUNTER, &on(&[object]), &put(sel("x"), kind, n))
        .ok()
        .after
}

fn destroy_instr() -> Instruction {
    Instruction::Destroy {
        objects: sel("x"),
        no_regeneration: None,
    }
}

fn zone_change(object: ObjectId, to: ZoneKind, cause: ZoneChangeCause) -> GameEvent {
    GameEvent::ZoneChange {
        object,
        request: MoveRequest::new(to),
        cause,
    }
}

fn all_events(r: &Run) -> Vec<GameEvent> {
    r.emitted_events().into_iter().flatten().collect()
}

fn no_events(r: &Run) {
    assert!(
        all_events(r).is_empty(),
        "no event emitted: {:?}",
        r.emitted_events()
    );
}

fn map(items: &[(&str, i64)]) -> BTreeMap<String, i64> {
    items.iter().map(|(k, n)| ((*k).to_string(), *n)).collect()
}

const DESTRUCTION: &str = "shield counter: destruction";
const DAMAGE_DESC: &str = "shield counter: damage";

// =============================================================================================
// C1 PUT_COUNTERS
// =============================================================================================

/// REQ-DSL-010, REQ-SUB-002 (CR 122.1, CR 122.6, CR 101.4): one batch of AddCounters, players in
/// APNAP order first, then objects in ascending id order, whatever the selector's order.
#[test]
fn req_dsl_010_cr_122_6_put_counters_one_batch_players_apnap_then_objects() {
    let mut h = Host::three(P2);
    let a = h.creature(P1);
    let b = h.creature(P3);
    assert!(a < b);
    let c = bind(
        ctx(P1),
        "x",
        vec![
            Referent::Object(b),
            Referent::Player(P1),
            Referent::Object(a),
            Referent::Player(P3),
        ],
    );
    let r = run(h, COUNTER, &c, &put(sel("x"), "test.kind", 2)).ok();
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1, "one batch: {batches:?}");
    let k = "test.kind".to_string();
    assert_eq!(
        adds(&batches[0]),
        vec![
            (pt(P3), k.clone(), 2),
            (pt(P1), k.clone(), 2),
            (ot(a), k.clone(), 2),
            (ot(b), k, 2),
        ],
        "APNAP from P2: P3 then P1; then objects ascending"
    );
    assert_eq!(r.after.counter(a, "test.kind"), 2);
    assert_eq!(r.after.counter(b, "test.kind"), 2);
    assert_eq!(r.after.pcounter(P1, "test.kind"), 2);
    assert_eq!(r.after.pcounter(P3, "test.kind"), 2);
    assert_eq!(r.after.pcounter(P2, "test.kind"), 0);
}

/// REQ-DSL-010, REQ-SUB-002 (CR 122.1, CR 122.6): a selector that names players
/// (`EACH_OPPONENT`, `CONTROLLER`) puts the counters on those players.
#[test]
fn req_sub_002_cr_122_6_put_counters_on_players_named_by_reference() {
    let h = Host::three(P1);
    let opp = ObjectSelectorAST::Ref(ReferenceAST::EachOpponent);
    let r = run(h, COUNTER, &ctx(P1), &put(opp, "poison", 1)).ok();
    assert_eq!(r.after.pcounter(P1, "poison"), 0);
    assert_eq!(r.after.pcounter(P2, "poison"), 1);
    assert_eq!(r.after.pcounter(P3, "poison"), 1);

    let me = ObjectSelectorAST::Ref(ReferenceAST::Controller);
    let r = run(r.after, COUNTER, &ctx(P1), &put(me, "energy", 3)).ok();
    assert_eq!(r.after.pcounter(P1, "energy"), 3);
    assert_eq!(r.after.pcounter(P2, "energy"), 0);
}

/// REQ-DSL-010 (CR 122.1): a count of 0 or less emits no event and changes nothing.
#[test]
fn req_dsl_010_cr_122_1_put_counters_nonpositive_count_emits_nothing() {
    for n in [0, -1, -5, i64::MIN] {
        let mut h = Host::new();
        let a = h.creature(P1);
        let c = bind(on(&[a]), "p", rp(&[P2]));
        let r = run(h.clone(), COUNTER, &c, &put(sel("x"), "+1/+1", n)).ok();
        no_events(&r);
        r.assert_world_unchanged();
        let r = run(h, COUNTER, &c, &put(sel("p"), "poison", n)).ok();
        no_events(&r);
        r.assert_world_unchanged();
    }
}

/// REQ-DSL-010 (CR 608.2h): the count is evaluated once; every recipient gets the same amount
/// even when the count reads counters the instruction itself changes.
#[test]
fn req_dsl_010_cr_608_2h_put_counters_count_read_once() {
    let mut h = Host::new();
    h.give_player(P1, "test.kind", 2);
    let c = bind(ctx(P1), "x", rp(&[P1, P2]));
    let count = ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Controller,
        attr: PlayerAttr::Counters("test.kind".to_string()),
    };
    let instr = Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: sel("x"),
        kind: "test.kind".to_string(),
        count,
    };
    let r = run(h, COUNTER, &c, &instr).ok();
    let k = "test.kind".to_string();
    assert_eq!(
        adds(&all_events(&r)),
        vec![(pt(P1), k.clone(), 2), (pt(P2), k, 2)]
    );
    assert_eq!(r.after.pcounter(P1, "test.kind"), 4);
    assert_eq!(r.after.pcounter(P2, "test.kind"), 2);
}

/// REQ-SUB-002 (CR 122.1, CR 107.14, CR 107.17, CR 122.1f): counter kinds are open strings;
/// player kinds (energy, experience, ticket, poison, an invented kind) and an invented object
/// kind all work.
#[test]
fn req_sub_002_cr_122_1_open_counter_kinds() {
    for kind in [
        "test.kind",
        "energy",
        "experience",
        "ticket",
        "poison",
        "rad",
    ] {
        let mut h = Host::new();
        let a = h.creature(P1);
        let c = bind(on(&[a]), "p", rp(&[P1]));
        let r = run(h, COUNTER, &c, &put(sel("p"), kind, 2)).ok();
        assert_eq!(r.after.pcounter(P1, kind), 2, "{kind} on a player");
        let r = run(r.after, COUNTER, &c, &put(sel("x"), kind, 3)).ok();
        assert_eq!(r.after.counter(a, kind), 3, "{kind} on an object");
    }
}

/// REQ-DSL-010 (CR 101.3, CR 122.2): putting counters on a gone object ignores it and does the
/// rest.
#[test]
fn req_dsl_010_cr_101_3_put_counters_gone_object_ignored() {
    let mut h = Host::new();
    let gone = h.creature(P1);
    let live = h.creature(P1);
    let moved = h.setup_move(gone, ZoneKind::Graveyard);
    let r = run(
        h,
        COUNTER,
        &on(&[gone, live]),
        &put(sel("x"), "test.kind", 2),
    )
    .ok();
    assert_eq!(r.after.counter(live, "test.kind"), 2);
    assert_eq!(
        r.after.counter(moved, "test.kind"),
        0,
        "the new object is not the old one"
    );
    assert!(
        adds(&all_events(&r)).iter().all(|(t, _, _)| *t != ot(gone)),
        "no event for the gone object"
    );
    r.after.assert_zones_consistent();
}

/// REQ-SUB-002 (CR 122.1b): a keyword counter can be put on a battlefield creature and on a card
/// in a graveyard.
#[test]
fn req_sub_002_cr_122_1b_keyword_counter_on_battlefield_and_graveyard() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let g = h.add(ZoneKind::Graveyard, P1, Card::Creature(1, 1));
    let r = run(h, COUNTER, &on(&[a, g]), &put(sel("x"), "flying", 1)).ok();
    assert_eq!(r.after.counter(a, "flying"), 1);
    assert_eq!(r.after.counter(g, "flying"), 1);
    assert_eq!(r.after.zone_kind_of(g), Some(ZoneKind::Graveyard));
}

/// REQ-SUB-002 (CR 122.1): the host's prohibitions are not consulted for counters.
#[test]
fn req_sub_002_cr_122_1_put_counters_ignores_prohibitions() {
    let mut h = Host::new();
    let a = h.creature(P1);
    for b in [
        Ban::Destroy(a),
        Ban::Sacrifice(a),
        Ban::Regenerate(a),
        Ban::Counter(a),
        Ban::GainLife(P1),
        Ban::LoseLife(P1),
        Ban::Draw(P1),
    ] {
        h.ban(b);
    }
    let r = run(h, COUNTER, &on(&[a]), &put(sel("x"), "+1/+1", 2)).ok();
    assert_eq!(r.after.counter(a, "+1/+1"), 2);
}

/// REQ-SUB-002 (CR 122.3, CR 704.5q): +1/+1 and -1/-1 counters on one permanent both stay; the
/// annihilation is a state-based action, not part of the instruction.
#[test]
fn req_sub_002_cr_704_5q_plus_and_minus_counters_both_stay() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "+1/+1", 2);
    let r = run(h, COUNTER, &on(&[a]), &put(sel("x"), "-1/-1", 1)).ok();
    assert_eq!(r.after.counters(a), map(&[("+1/+1", 2), ("-1/-1", 1)]));
    assert!(removes(&all_events(&r)).is_empty(), "no removal");
}

// =============================================================================================
// C2 shield counters
// =============================================================================================

/// REQ-SUB-002 (CR 122.1c): a shield counter registers exactly one destruction effect and one
/// damage effect sourced at the permanent; a second PUT_COUNTERS or `ensure_counter_rules` adds
/// none.
#[test]
fn req_sub_002_cr_122_1c_shield_registers_one_effect_pair() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    assert_eq!(h.effects_described(DESTRUCTION).len(), 1);
    assert_eq!(h.effects_described(DAMAGE_DESC).len(), 1);
    assert_eq!(h.effects_for(DESTRUCTION, a), 1);
    assert_eq!(h.effects_for(DAMAGE_DESC, a), 1);
    let len = h.registry.len();
    let mut h = put_on(h, a, "shield", 2);
    assert_eq!(h.counter(a, "shield"), 3);
    assert_eq!(h.registry.len(), len, "a second shield adds no effect");
    let r = ensure_counter_rules(&mut h, a, "shield");
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(h.registry.len(), len, "ensure again adds no effect");
    assert_eq!(h.effects_for(DESTRUCTION, a), 1);
    assert_eq!(h.effects_for(DAMAGE_DESC, a), 1);
}

/// REQ-SUB-002 (CR 122.1c): DESTROY by an effect removes one shield counter instead
/// and the permanent stays; after the last counter is gone it is destroyed normally.
#[test]
fn req_sub_002_cr_122_1c_shield_destroy() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    let r = run(h, Family::Damage, &on(&[a]), &destroy_instr()).ok();
    assert_eq!(r.after.zone_kind_of(a), Some(ZoneKind::Battlefield));
    assert_eq!(r.after.now(a), Some(a), "same object, it never left");
    assert_eq!(r.after.counter(a, "shield"), 0);
    // The last counter is gone: the next destruction is not replaced.
    let r = run(r.after, Family::Damage, &on(&[a]), &destroy_instr()).ok();
    assert_eq!(r.after.zone_kind_of(a), Some(ZoneKind::Graveyard));
}

/// REQ-SUB-002 (CR 122.1c): damage to a shielded permanent is prevented and one shield
/// counter removed; two separate damage events remove one counter each; then damage is dealt.
#[test]
fn req_sub_002_cr_122_1c_shield_damage() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 2);
    let (h, _) = bus(h, vec![dmg(a, 3)]);
    assert_eq!(h.damage(a), 0, "prevented");
    assert_eq!(h.counter(a, "shield"), 1);
    let (h, _) = bus(h, vec![dmg(a, 1)]);
    assert_eq!(h.damage(a), 0, "prevented");
    assert_eq!(h.counter(a, "shield"), 0);
    let (h, _) = bus(h, vec![dmg(a, 1)]);
    assert_eq!(h.damage(a), 1, "no counter: damage dealt");
}

/// REQ-SUB-002 (CR 122.1c): a state-based destruction is not "destroyed as the result of an
/// effect" and is not replaced.
#[test]
fn req_sub_002_cr_122_1c_shield_does_not_replace_state_based_destruction() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    let (h, _) = bus(
        h,
        vec![zone_change(
            a,
            ZoneKind::Graveyard,
            ZoneChangeCause::StateBasedDestroy,
        )],
    );
    assert_eq!(h.zone_kind_of(a), Some(ZoneKind::Graveyard));
}

/// REQ-SUB-002 (CR 122.1c): another creature's shield effects do not protect a creature
/// without the counter.
#[test]
fn req_sub_002_cr_122_1c_shield_only_protects_its_permanent() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    let (h, _) = bus(h, vec![dmg(b, 1)]);
    assert_eq!(h.damage(b), 1);
    assert_eq!(h.counter(a, "shield"), 1);
    let r = run(h, Family::Damage, &on(&[b]), &destroy_instr()).ok();
    assert_eq!(r.after.zone_kind_of(b), Some(ZoneKind::Graveyard));
    assert_eq!(r.after.zone_kind_of(a), Some(ZoneKind::Battlefield));
    assert_eq!(r.after.counter(a, "shield"), 1);
}

// =============================================================================================
// C3 stun counters
// =============================================================================================

/// REQ-SUB-002 (CR 122.1d): an untap of a stunned tapped permanent removes one stun counter
/// instead; two counters need two untaps; then it untaps.
#[test]
fn req_sub_002_cr_122_1d_stun_untap() {
    let mut h = Host::new();
    let a = h.creature(P1);
    h.tap(a);
    let h = put_on(h, a, "stun", 2);
    let (h, _) = bus(h, vec![GameEvent::Untap { object: a }]);
    assert!(h.tapped(a));
    assert_eq!(h.counter(a, "stun"), 1);
    let (h, _) = bus(h, vec![GameEvent::Untap { object: a }]);
    assert!(h.tapped(a));
    assert_eq!(h.counter(a, "stun"), 0);
    let (h, _) = bus(h, vec![GameEvent::Untap { object: a }]);
    assert!(!h.tapped(a), "no counter left: it untaps");
}

/// REQ-SUB-002 (CR 122.1d): an untap of an untapped permanent changes nothing and keeps the
/// counter.
#[test]
fn req_sub_002_cr_122_1d_stun_untapped_permanent_keeps_counter() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "stun", 1);
    let (h, _) = bus(h, vec![GameEvent::Untap { object: a }]);
    assert!(!h.tapped(a));
    assert_eq!(h.counter(a, "stun"), 1);
}

// =============================================================================================
// C4 finality counters
// =============================================================================================

/// REQ-SUB-002 (CR 122.1h): a permanent with a finality counter put into a graveyard from the
/// battlefield is exiled instead, whatever the cause; to hand it is unaffected; without the
/// counter it goes to the graveyard.
#[test]
fn req_sub_002_cr_122_1h_finality() {
    for cause in [
        ZoneChangeCause::Destroy,
        ZoneChangeCause::Sacrifice,
        ZoneChangeCause::Other,
    ] {
        let mut h = Host::new();
        let a = h.creature(P1);
        let b = h.creature(P1);
        let h = put_on(h, a, "finality", 1);
        let (h, _) = bus(
            h,
            vec![
                zone_change(a, ZoneKind::Graveyard, cause),
                zone_change(b, ZoneKind::Graveyard, cause),
            ],
        );
        assert_eq!(h.zone_kind_of(a), Some(ZoneKind::Exile), "{cause:?}");
        assert_eq!(h.zone_kind_of(b), Some(ZoneKind::Graveyard), "{cause:?}");
    }
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "finality", 1);
    let (h, _) = bus(
        h,
        vec![zone_change(a, ZoneKind::Hand, ZoneChangeCause::Other)],
    );
    assert_eq!(h.zone_kind_of(a), Some(ZoneKind::Hand));
}

// =============================================================================================
// C5 ensure_counter_rules
// =============================================================================================

/// REQ-SUB-002 (CR 122.1c, CR 122.1d, CR 122.1h): `ensure_counter_rules` registers two effects
/// for shield, one for stun, one for finality, none for any other kind; it is idempotent and
/// per object.
#[test]
fn req_sub_002_cr_122_1_ensure_counter_rules_per_kind() {
    for (kind, n) in [
        ("shield", 2usize),
        ("stun", 1),
        ("finality", 1),
        ("flying", 0),
        ("test.kind", 0),
        ("poison", 0),
        ("rad", 0),
        ("energy", 0),
        ("+1/+1", 0),
    ] {
        let mut h = Host::new();
        let a = h.creature(P1);
        let b = h.creature(P1);
        let r = ensure_counter_rules(&mut h, a, kind);
        assert!(r.is_ok(), "{kind}: {r:?}");
        assert_eq!(h.registry.len(), n, "{kind}");
        let r = ensure_counter_rules(&mut h, a, kind);
        assert!(r.is_ok(), "{kind}: {r:?}");
        assert_eq!(h.registry.len(), n, "{kind} twice");
        let r = ensure_counter_rules(&mut h, b, kind);
        assert!(r.is_ok(), "{kind}: {r:?}");
        assert_eq!(h.registry.len(), 2 * n, "{kind} on a second object");
        for id in h.registry.ids() {
            let e = h.registry.get(id).expect("listed");
            assert!(
                e.source == Some(a) || e.source == Some(b),
                "{kind}: sourced at its object"
            );
        }
    }
}

/// REQ-SUB-002 (CR 122.1d, CR 122.1h): stun and finality effects carry their descriptions and
/// sources.
#[test]
fn req_sub_002_cr_122_1d_stun_and_finality_effects_sourced() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "stun", 1);
    let h = put_on(h, a, "finality", 1);
    assert_eq!(h.registry.len(), 2);
    for id in h.registry.ids() {
        assert_eq!(h.registry.get(id).expect("listed").source, Some(a));
    }
}

// =============================================================================================
// C6 REMOVE_COUNTERS
// =============================================================================================

/// REQ-DSL-010, REQ-SUB-002 (CR 122.1): one batch of RemoveCounters for each target holding the
/// kind; more than held removes what is held; a target without the kind gets no event.
#[test]
fn req_dsl_010_cr_122_1_remove_counters() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    let c = h.creature(P1);
    h.give(a, "test.kind", 3);
    h.give(b, "test.other", 2);
    h.give(c, "test.kind", 1);
    h.give_player(P2, "test.kind", 5);
    let cx = bind(
        ctx(P1),
        "x",
        vec![
            Referent::Object(c),
            Referent::Object(b),
            Referent::Object(a),
            Referent::Player(P2),
        ],
    );
    let r = run(h, COUNTER, &cx, &remove(sel("x"), "test.kind", 2)).ok();
    let batches = r.emitted_events();
    let with_removes: Vec<_> = batches.iter().filter(|b| !removes(b).is_empty()).collect();
    assert_eq!(with_removes.len(), 1, "one batch: {batches:?}");
    let targets: BTreeSet<CounterTarget> = removes(with_removes[0])
        .iter()
        .map(|(t, k, _)| {
            assert_eq!(k, "test.kind");
            *t
        })
        .collect();
    assert_eq!(
        targets,
        [ot(a), ot(c), pt(P2)].into_iter().collect(),
        "only holders of the kind"
    );
    assert_eq!(r.after.counters(a), map(&[("test.kind", 1)]));
    assert_eq!(r.after.counters(b), map(&[("test.other", 2)]));
    assert_eq!(r.after.counters(c), BTreeMap::new());
    assert_eq!(r.after.pcounter(P2, "test.kind"), 3);
}

/// REQ-DSL-010 (CR 122.1): a count of 0 or less removes nothing and emits nothing.
#[test]
fn req_dsl_010_cr_122_1_remove_counters_nonpositive_count() {
    for n in [0, -2] {
        let mut h = Host::new();
        let a = h.creature(P1);
        h.give(a, "test.kind", 3);
        let r = run(h, COUNTER, &on(&[a]), &remove(sel("x"), "test.kind", n)).ok();
        no_events(&r);
        r.assert_world_unchanged();
    }
}

/// REQ-SUB-002 (CR 122.1c): after REMOVE_COUNTERS takes the last shield counter, the shield
/// effects are dormant: a later damage event is dealt normally.
#[test]
fn req_sub_002_cr_122_1c_remove_last_shield_effects_dormant() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    let r = run(h, COUNTER, &on(&[a]), &remove(sel("x"), "shield", 1)).ok();
    assert_eq!(r.after.counter(a, "shield"), 0);
    let (h, _) = bus(r.after, vec![dmg(a, 2)]);
    assert_eq!(h.damage(a), 2);
}

// =============================================================================================
// C7 MOVE_COUNTERS
// =============================================================================================

/// REQ-DSL-010 (CR 122.5): moves min(count, held) from the first `from` object to the first `to`
/// object.
#[test]
fn req_dsl_010_cr_122_5_move_counters() {
    for (held, n, moved) in [(3, 2, 2), (2, 5, 2), (1, 1, 1)] {
        let mut h = Host::new();
        let a = h.creature(P1);
        let b = h.creature(P2);
        h.give(a, "test.kind", held);
        h.give(b, "test.kind", 1);
        let r = run(h, COUNTER, &mv_ctx(&[a], &[b]), &mv("test.kind", n)).ok();
        assert_eq!(r.after.counter(a, "test.kind"), held - moved);
        assert_eq!(r.after.counter(b, "test.kind"), 1 + moved);
    }
}

fn assert_move_nothing(r: &Run) {
    let ev = r.executed_events();
    assert!(adds(&ev).is_empty(), "no AddCounters: {ev:?}");
    assert!(removes(&ev).is_empty(), "no RemoveCounters: {ev:?}");
    r.assert_world_unchanged();
}

/// REQ-DSL-010 (CR 122.5): nothing happens when from == to, when `from` lacks the kind, when
/// `to` is gone, or when either selector is empty.
#[test]
fn req_dsl_010_cr_122_5_move_counters_impossible_does_nothing() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    let gone = h.creature(P1);
    h.give(a, "test.kind", 2);
    h.give(gone, "test.kind", 1);
    let _ = h.setup_move(gone, ZoneKind::Graveyard);
    let cases: Vec<(&str, Vec<ObjectId>, Vec<ObjectId>)> = vec![
        ("same object", vec![a], vec![a]),
        ("from lacks the kind", vec![b], vec![a]),
        ("to is gone", vec![a], vec![gone]),
        ("from is gone", vec![gone], vec![b]),
        ("empty from", vec![], vec![b]),
        ("empty to", vec![a], vec![]),
    ];
    for (what, from, to) in cases {
        let r = run(h.clone(), COUNTER, &mv_ctx(&from, &to), &mv("test.kind", 1));
        assert!(r.out.is_ok(), "{what}: {:?}", r.out);
        assert_move_nothing(&r);
        assert_eq!(r.after.counter(a, "test.kind"), 2, "{what}");
    }
}

/// REQ-SUB-002 (CR 122.5, CR 122.1c): moving shield counters registers the shield effects for
/// the destination.
#[test]
fn req_sub_002_cr_122_5_move_shield_registers_destination_effects() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    let h = put_on(h, a, "shield", 2);
    let r = run(h, COUNTER, &mv_ctx(&[a], &[b]), &mv("shield", 1)).ok();
    assert_eq!(r.after.counter(b, "shield"), 1);
    assert_eq!(r.after.effects_for(DESTRUCTION, b), 1);
    assert_eq!(r.after.effects_for(DAMAGE_DESC, b), 1);
    let (h, _) = bus(r.after, vec![dmg(b, 2)]);
    assert_eq!(h.damage(b), 0, "b is protected");
    assert_eq!(h.counter(b, "shield"), 0);
}

/// REQ-DSL-010, REQ-EVENT-001 (CR 122.5): a replacement effect that makes the removal not happen
/// means nothing is put on the destination.
#[test]
fn req_dsl_010_cr_122_5_move_counters_removal_replaced_puts_nothing() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    h.give(a, "test.kind", 2);
    h.register(fx(1, m(BusEventKind::RemoveCounters), Action::Skip));
    let r = run(h, COUNTER, &mv_ctx(&[a], &[b]), &mv("test.kind", 1));
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert_eq!(r.after.counter(a, "test.kind"), 2);
    assert_eq!(r.after.counter(b, "test.kind"), 0);
    assert!(adds(&r.executed_events()).is_empty());
}

/// REQ-DSL-010 (CR 122.5), property: MOVE_COUNTERS conserves the total count of the kind and
/// moves exactly min(count, held).
#[test]
fn req_dsl_010_cr_122_5_property_move_conserves_counts() {
    let mut rng = Lcg::new(0x0058_0007);
    for _ in 0..60 {
        let mut h = Host::new();
        let a = h.creature(P1);
        let b = h.creature(P2);
        let held_a = rng.range(0, 5);
        let held_b = rng.range(0, 5);
        if held_a > 0 {
            h.give(a, "test.kind", held_a);
        }
        if held_b > 0 {
            h.give(b, "test.kind", held_b);
        }
        let n = rng.range(-2, 7);
        let (from, to) = if rng.coin() { (a, b) } else { (b, a) };
        let held_from = if from == a { held_a } else { held_b };
        let r = run(h, COUNTER, &mv_ctx(&[from], &[to]), &mv("test.kind", n));
        assert!(r.out.is_ok(), "{:?}", r.out);
        let after_a = r.after.counter(a, "test.kind");
        let after_b = r.after.counter(b, "test.kind");
        assert_eq!(after_a + after_b, held_a + held_b, "conserved");
        let moved = n.clamp(0, held_from);
        assert_eq!(
            r.after.counter(from, "test.kind"),
            held_from - moved,
            "held {held_from}, count {n}"
        );
    }
}

// =============================================================================================
// C8 PROLIFERATE
// =============================================================================================

/// Answers a proliferate run: the OBJECTS question with `objects`, each YES_NO in turn with the
/// next entry of `players`.
fn prolif_answers(objects: Option<&[ObjectId]>, players: &[bool]) -> Vec<ChoiceResponse> {
    let mut out = Vec::new();
    if let Some(o) = objects {
        out.push(pick(o));
    }
    for y in players {
        out.push(if *y {
            ChoiceResponse::Yes
        } else {
            ChoiceResponse::No
        });
    }
    out
}

/// A board: `a` holds +1/+1 x2 and test.kind x1, `b` holds nothing, `c` holds test.kind x1; P1
/// holds poison x1, P2 holds nothing.
fn prolif_board() -> (Host, ObjectId, ObjectId, ObjectId) {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    let c = h.creature(P2);
    h.give(a, "+1/+1", 2);
    h.give(a, "test.kind", 1);
    h.give(c, "test.kind", 1);
    h.give_player(P1, "poison", 1);
    (h, a, b, c)
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.34a): one OBJECTS question over the permanents with counters
/// (min 0, max their number, the controller chooses), then one YES_NO per player with counters;
/// each chosen holder gains one counter of each kind it already has.
#[test]
fn req_dsl_010_cr_701_34a_proliferate_questions_and_result() {
    let (h, a, b, c) = prolif_board();
    let r = run_with(
        h,
        COUNTER,
        &ctx(P1),
        &proliferate(None),
        &prolif_answers(Some(&[a]), &[true]),
    )
    .ok();
    let q = &r.requests[0];
    assert!(is_objects(q), "{q:?}");
    assert_eq!(candidates(q), vec![a, c], "b has no counter");
    assert_eq!((q.min, q.max), (0, 2));
    assert_eq!(q.chooser, P1);
    assert!(!is_objects(&r.requests[1]));
    assert_eq!(r.requests[1].chooser, P1);
    assert_eq!(r.after.counters(a), map(&[("+1/+1", 3), ("test.kind", 2)]));
    assert_eq!(r.after.counters(b), BTreeMap::new());
    assert_eq!(r.after.counters(c), map(&[("test.kind", 1)]));
    assert_eq!(r.after.pcounters(P1), map(&[("poison", 2)]));
    assert_eq!(r.after.pcounters(P2), BTreeMap::new());
    let ev = r.executed_events();
    let a_adds: Vec<_> = adds(&ev).into_iter().filter(|x| x.0 == ot(a)).collect();
    assert_eq!(a_adds.len(), 2, "one event per held kind: {a_adds:?}");
    assert!(a_adds.iter().all(|x| x.2 == 1));
}

/// REQ-DSL-010 (CR 701.34a): choosing nothing is legal and changes nothing.
#[test]
fn req_dsl_010_cr_701_34a_proliferate_choose_nothing() {
    let (h, _, _, _) = prolif_board();
    let r = run_with(
        h,
        COUNTER,
        &ctx(P1),
        &proliferate(None),
        &prolif_answers(Some(&[]), &[false]),
    )
    .ok();
    r.assert_world_unchanged();
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.34a): a permanent without counters is not a candidate; if
/// it is answered anyway, it never gains counters.
#[test]
fn req_dsl_010_cr_701_34a_proliferate_rejects_counterless_permanent() {
    let (h, a, b, _) = prolif_board();
    let proc_ = procedure(COUNTER, ctx(P1), proliferate(None));
    let mut s = ChoiceSession::start(h, proc_).expect("starts");
    let q = s.pending().cloned().expect("asks");
    assert!(!candidates(&q).contains(&b));
    let accepted = s.submit(q.request_id, pick(&[a, b])).is_ok();
    if !accepted {
        s.submit(q.request_id, pick(&[a])).expect("valid answer");
    }
    while let Some(q) = s.pending().cloned() {
        s.submit(q.request_id, ChoiceResponse::No).expect("answer");
    }
    match s.status() {
        Status::Done { state, .. } => {
            assert_eq!(state.counters(b), BTreeMap::new(), "b gains nothing");
        }
        Status::Pending(_) => unreachable!(),
    }
}

/// REQ-DSL-010 (CR 701.34a, CR 101.4): no permanent candidate: no OBJECTS question; one YES_NO
/// per player with counters in APNAP order, asked to the controller.
#[test]
fn req_dsl_010_cr_701_34a_proliferate_players_apnap_no_objects_question() {
    let mut h = Host::three(P2);
    let _plain = h.creature(P1);
    h.give_player(P1, "poison", 1);
    h.give_player(P3, "energy", 2);
    // APNAP from P2: P3 is asked about first, then P1. Answer No for P3, Yes for P1.
    let r = run_with(
        h,
        COUNTER,
        &ctx(P2),
        &proliferate(None),
        &prolif_answers(None, &[false, true]),
    )
    .ok();
    assert!(r.requests.iter().all(|q| !is_objects(q)));
    assert!(r.requests.iter().all(|q| q.chooser == P2));
    assert_eq!(r.after.pcounters(P1), map(&[("poison", 2)]));
    assert_eq!(r.after.pcounters(P3), map(&[("energy", 2)]));
}

/// REQ-DSL-011 (CR 701.34a): a ChoiceSpec that names another player makes that player the
/// chooser.
#[test]
fn req_dsl_011_cr_701_34a_proliferate_chooser_from_spec() {
    let (h, a, _, _) = prolif_board();
    let c = bind(ctx(P1), "who", rp(&[P2]));
    let s = spec(psel("who"), ChoiceKind::Objects);
    let r = run_with(
        h,
        COUNTER,
        &c,
        &proliferate(Some(s)),
        &prolif_answers(Some(&[a]), &[false]),
    )
    .ok();
    assert!(r.requests.iter().all(|q| q.chooser == P2));
    assert_eq!(r.after.counter(a, "+1/+1"), 3);
}

/// REQ-DSL-010 (CR 701.34a): no counters anywhere: no question and nothing happens.
#[test]
fn req_dsl_010_cr_701_34a_proliferate_no_counters_anywhere() {
    let mut h = Host::new();
    let _a = h.creature(P1);
    let r = run(h, COUNTER, &ctx(P1), &proliferate(None)).ok();
    no_events(&r);
    r.assert_world_unchanged();
}

/// REQ-SUB-002 (CR 701.34a, CR 122.1c): shield counters gained by proliferating keep exactly one
/// set of shield effects.
#[test]
fn req_sub_002_cr_122_1c_proliferate_shield_keeps_one_effect_set() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let h = put_on(h, a, "shield", 1);
    let r = run_with(
        h,
        COUNTER,
        &ctx(P1),
        &proliferate(None),
        &prolif_answers(Some(&[a]), &[]),
    )
    .ok();
    assert_eq!(r.after.counter(a, "shield"), 2);
    assert_eq!(r.after.effects_for(DESTRUCTION, a), 1);
    assert_eq!(r.after.effects_for(DAMAGE_DESC, a), 1);
    assert_eq!(r.after.registry.len(), 2);
}

/// REQ-DSL-011, REQ-CORE-006 (CR 701.34a): a `random` ChoiceSpec asks nothing, draws from the
/// host PRNG and is reproducible for a seed.
#[test]
fn req_dsl_011_cr_701_34a_proliferate_random_spec() {
    let (h, _, _, _) = prolif_board();
    let mut s = spec(you(), ChoiceKind::Objects);
    s.random = Some(true);
    let instr = proliferate(Some(s));
    let r1 = run(h.clone(), COUNTER, &ctx(P1), &instr).ok();
    let r2 = run(h, COUNTER, &ctx(P1), &instr).ok();
    assert!(r1.requests.is_empty());
    assert!(!r1.after.random_calls.is_empty(), "the host PRNG is used");
    assert_eq!(r1.hash, r2.hash, "reproducible");
}

/// REQ-DSL-010, REQ-CORE-006 (CR 701.34a), property: for random counter sets and random chosen
/// subsets, each chosen holder gains exactly one counter of each kind it held, nothing else
/// changes, and the run replayed from its answers ends with the same hash.
#[test]
fn req_dsl_010_cr_701_34a_property_proliferate_adds_one_per_held_kind() {
    let kinds = ["+1/+1", "test.kind", "test.other"];
    let mut rng = Lcg::new(0x0058_0008);
    for _ in 0..40 {
        let mut h = Host::new();
        let objs: Vec<ObjectId> = (0..4)
            .map(|i| h.creature(if i % 2 == 0 { P1 } else { P2 }))
            .collect();
        for o in &objs {
            for k in kinds {
                let n = rng.range(0, 2);
                if n > 0 {
                    h.give(*o, k, n);
                }
            }
        }
        for p in [P1, P2] {
            for k in ["poison", "test.kind"] {
                let n = rng.range(0, 1);
                if n > 0 {
                    h.give_player(p, k, n);
                }
            }
        }
        let obj_before: BTreeMap<ObjectId, BTreeMap<String, i64>> =
            objs.iter().map(|o| (*o, h.counters(*o))).collect();
        let player_before: BTreeMap<PlayerId, BTreeMap<String, i64>> =
            [P1, P2].iter().map(|p| (*p, h.pcounters(*p))).collect();
        let obj_cands: Vec<ObjectId> = objs
            .iter()
            .copied()
            .filter(|o| !obj_before[o].is_empty())
            .collect();
        let player_cands: Vec<PlayerId> = [P1, P2]
            .into_iter()
            .filter(|p| !player_before[p].is_empty())
            .collect();
        let chosen_objs: Vec<ObjectId> = obj_cands.iter().copied().filter(|_| rng.coin()).collect();
        let chosen_players: Vec<bool> = player_cands.iter().map(|_| rng.coin()).collect();
        let answers = prolif_answers(
            (!obj_cands.is_empty()).then_some(chosen_objs.as_slice()),
            &chosen_players,
        );
        let r = replay_check(h, COUNTER, &ctx(P1), &proliferate(None), &answers);
        assert!(r.out.is_ok(), "{:?}", r.out);
        if let Some(q) = r.requests.first().filter(|q| is_objects(q)) {
            assert_eq!(candidates(q), obj_cands);
        }
        let bump = |m: &BTreeMap<String, i64>| -> BTreeMap<String, i64> {
            m.iter().map(|(k, n)| (k.clone(), n + 1)).collect()
        };
        for o in &objs {
            let want = if chosen_objs.contains(o) {
                bump(&obj_before[o])
            } else {
                obj_before[o].clone()
            };
            assert_eq!(r.after.counters(*o), want, "object {o:?}");
        }
        for (i, p) in player_cands.iter().enumerate() {
            let want = if chosen_players[i] {
                bump(&player_before[p])
            } else {
                player_before[p].clone()
            };
            assert_eq!(r.after.pcounters(*p), want, "player {p:?}");
        }
    }
}

// =============================================================================================
// C9 rad counters
// =============================================================================================

fn rad_board(n: i64, library: &[Card]) -> (Host, Vec<ObjectId>) {
    let mut h = Host::new();
    let lib = h.library(P1, library);
    let _other = h.library(P2, &[Card::Creature(1, 1), Card::Sorcery]);
    if n > 0 {
        h.give_player(P1, "rad", n);
    }
    h.give_player(P2, "rad", 1);
    (h, lib)
}

fn graveyard_cards(h: &Host, p: PlayerId) -> BTreeSet<fineprint_base::ids::CardId> {
    h.contents(ZoneId::Graveyard(p))
        .iter()
        .map(|o| h.card_of(*o))
        .collect()
}

fn rad_case(n: i64, library: &[Card], milled: usize, nonland: i64) {
    let (h, lib) = rad_board(n, library);
    let want: BTreeSet<_> = lib[..milled].iter().map(|o| h.card_of(*o)).collect();
    let r = run_defaults(h, Family::Rad(P1), &ctx(P1), &Instruction::Populate);
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert_eq!(graveyard_cards(&r.after, P1), want, "top {milled} milled");
    assert_eq!(r.after.life(P1), STARTING_LIFE - nonland);
    assert_eq!(r.after.pcounter(P1, "rad"), n - nonland);
    // The other player is unaffected.
    assert_eq!(r.after.life(P2), STARTING_LIFE);
    assert_eq!(r.after.pcounter(P2, "rad"), 1);
    assert!(r.after.contents(ZoneId::Graveyard(P2)).is_empty());
    r.after.assert_zones_consistent();
}

/// REQ-SUB-002 (CR 122.1i, CR 729.1): with N rad counters the top N cards are milled; for each
/// nonland card the player loses 1 life and removes one rad counter.
#[test]
fn req_sub_002_cr_729_1_rad_mills_and_loses_life() {
    use Card::{Creature as C, Land as L, Sorcery as S};
    rad_case(
        3,
        &[C(1, 1), L, S, L, C(2, 2)],
        3,
        2, // creature, sorcery
    );
    rad_case(2, &[S, C(1, 1), L], 2, 2);
    rad_case(4, &[L, L, L, L, S], 4, 0);
}

/// REQ-SUB-002 (CR 729.1): zero rad counters: nothing is milled, no life change.
#[test]
fn req_sub_002_cr_729_1_rad_zero() {
    rad_case(0, &[Card::Creature(1, 1), Card::Sorcery], 0, 0);
}

/// REQ-SUB-002 (CR 729.1): a library shorter than N: every card is milled; life and rad follow
/// the nonland count.
#[test]
fn req_sub_002_cr_729_1_rad_short_library() {
    rad_case(5, &[Card::Sorcery, Card::Land], 2, 1);
    rad_case(3, &[], 0, 0);
}

/// REQ-SUB-002 (CR 729.1): all lands: no life loss and no rad counter removed.
#[test]
fn req_sub_002_cr_729_1_rad_all_lands() {
    rad_case(2, &[Card::Land, Card::Land, Card::Sorcery], 2, 0);
}

/// REQ-SUB-002 (CR 729.1): when the player can't lose life, the life total is unchanged.
#[test]
fn req_sub_002_cr_729_1_rad_cant_lose_life() {
    let (mut h, lib) = rad_board(2, &[Card::Sorcery, Card::Creature(1, 1), Card::Land]);
    h.ban(Ban::LoseLife(P1));
    let want: BTreeSet<_> = lib[..2].iter().map(|o| h.card_of(*o)).collect();
    let r = run_defaults(h, Family::Rad(P1), &ctx(P1), &Instruction::Populate);
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert_eq!(graveyard_cards(&r.after, P1), want);
    assert_eq!(r.after.life(P1), STARTING_LIFE);
    assert_eq!(r.after.life(P2), STARTING_LIFE);
}

/// REQ-SUB-002 (CR 729.1, CR 701.17c, CR 614.6): a nonland card milled into another public zone
/// counts, one that went to a hidden zone does not.
#[test]
fn req_sub_002_cr_701_17c_rad_counts_cards_milled_to_any_public_zone() {
    use fineprint_core::replacement::Modification;
    for (zone, counted) in [(ZoneKind::Exile, 2), (ZoneKind::Hand, 0)] {
        let library = [
            Card::Sorcery,
            Card::Creature(1, 1),
            Card::Land,
            Card::Sorcery,
        ];
        let (mut h, _) = rad_board(3, &library);
        h.register(fx(
            1,
            m(BusEventKind::ZoneChange),
            Action::Modify(Modification::SetDestination(zone)),
        ));
        let r = run_defaults(h, Family::Rad(P1), &ctx(P1), &Instruction::Populate);
        assert!(r.out.is_ok(), "{:?}", r.out);
        assert!(graveyard_cards(&r.after, P1).is_empty());
        assert_eq!(r.after.life(P1), STARTING_LIFE - counted, "{zone:?}");
        assert_eq!(r.after.pcounter(P1, "rad"), 3 - counted, "{zone:?}");
    }
}

// =============================================================================================
// T10 (counter half) determinism and replay
// =============================================================================================

/// REQ-CORE-006 (CR 701.34a): PROLIFERATE resumed from recorded answers equals the run from
/// scratch, and nothing is emitted before the first question.
#[test]
fn req_core_006_cr_701_34a_proliferate_replay_equals_scratch() {
    let (h, a, _, c) = prolif_board();
    let answers = prolif_answers(Some(&[a, c]), &[true]);
    let r = replay_check(h, COUNTER, &ctx(P1), &proliferate(None), &answers);
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert_eq!(r.after.counter(c, "test.kind"), 2);
}

/// REQ-CORE-006 (CR 122.1, CR 122.5): every counter instruction run twice from the same cloned
/// base state ends with the same state hash.
#[test]
fn req_core_006_cr_122_1_counter_instructions_deterministic() {
    let (mut h, a, b, _) = prolif_board();
    h.tap(a);
    let c = bind(mv_ctx(&[a], &[b]), "x", ro(&[a, b]));
    let instrs = vec![
        put(sel("x"), "shield", 2),
        put(sel("x"), "stun", 1),
        remove(sel("x"), "+1/+1", 1),
        mv("+1/+1", 1),
    ];
    for i in instrs {
        let r1 = run(h.clone(), COUNTER, &c, &i).ok();
        let r2 = run(h.clone(), COUNTER, &c, &i).ok();
        assert_eq!(r1.hash, r2.hash, "{i:?}");
    }
    let answers = prolif_answers(Some(&[a]), &[true]);
    let r1 = run_with(h.clone(), COUNTER, &ctx(P1), &proliferate(None), &answers);
    let r2 = run_with(h.clone(), COUNTER, &ctx(P1), &proliferate(None), &answers);
    assert_eq!(r1.hash, r2.hash);
    let r1 = run_defaults(h.clone(), Family::Rad(P1), &ctx(P1), &Instruction::Populate);
    let r2 = run_defaults(h, Family::Rad(P1), &ctx(P1), &Instruction::Populate);
    assert_eq!(r1.hash, r2.hash);
}

// =============================================================================================
// T11 wrong family
// =============================================================================================

/// REQ-DSL-010: a token instruction or a DRAW given to the counter entry returns the pinned
/// Procedure message and changes nothing.
#[test]
fn req_dsl_010_counter_entry_rejects_other_families() {
    let cases = vec![
        (
            Instruction::CreatePredefinedToken {
                kind: "a".to_string(),
                count: None,
            },
            "CREATE_PREDEFINED_TOKEN",
        ),
        (Instruction::Populate, "POPULATE"),
        (
            Instruction::Amass {
                player: None,
                remember_as: None,
                n: lit(1),
                subtype: None,
            },
            "AMASS",
        ),
        (Instruction::Incubate { n: lit(1) }, "INCUBATE"),
        (
            Instruction::Draw {
                player: you(),
                count: lit(1),
            },
            "DRAW",
        ),
    ];
    for (i, op) in cases {
        let mut h = Host::new();
        let _ = h.creature(P1);
        let r = run(h, COUNTER, &ctx(P1), &i);
        assert_eq!(
            r.procedure_error(),
            format!("wrong instruction family: {op} is not a counter instruction")
        );
        r.assert_nothing_changed();
    }
}
