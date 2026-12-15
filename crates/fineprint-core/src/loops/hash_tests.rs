// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit and property tests of the rules-relevant hash and its incremental form (REQ-LOOP-001
//! item 1, REQ-NFR-006, REQ-CORE-001, REQ-CORE-006). Synthetic values only; deterministic
//! SplitMix64 harness with literal seeds.

use std::collections::BTreeSet;

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{ComponentPath, Digest, Label, diff_first_divergence};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::Layer;

use super::*;
use crate::layers::{
    Affected, ContinuousEffect, CounterHolder, EffectOrigin, LayerModification, StampReason,
};
use crate::state::{DesignationValue, GameState};

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// A two-player game with seed 7 and 20 life.
fn game() -> GameState {
    GameState::new(7, 2, 20).unwrap()
}

/// No host components.
fn none() -> LoopComponents {
    LoopComponents::new()
}

/// One host component `name` holding `value`.
fn comp(name: &str, value: u64) -> LoopComponents {
    let mut c = LoopComponents::new();
    c.insert(name.to_owned(), encode_to_vec(&value));
    c
}

fn h(g: &GameState, c: &LoopComponents) -> Digest {
    rules_relevant_hash(g, c).unwrap()
}

/// A resolved +N/+N effect at `ts` on object 1 (layer 7c).
fn pump(ts: Timestamp, power: i64) -> ContinuousEffect {
    ContinuousEffect {
        source: None,
        controller: p(1),
        timestamp: ts,
        layer: Layer::L7c,
        is_cda: false,
        origin: EffectOrigin::Resolved,
        affected: Affected::Objects(BTreeSet::from([o(1)])),
        modification: LayerModification::ModifyPt {
            power,
            toughness: power,
        },
    }
}

/// A static effect on object 2 granted at `granted` (layer 7c), with its own timestamp `ts`.
fn granted(ts: Timestamp, granted: Timestamp) -> ContinuousEffect {
    ContinuousEffect {
        source: None,
        controller: p(2),
        timestamp: ts,
        layer: Layer::L7c,
        is_cda: false,
        origin: EffectOrigin::Static {
            granted_at: Some(granted),
        },
        affected: Affected::Objects(BTreeSet::from([o(2)])),
        modification: LayerModification::ModifyPt {
            power: 0,
            toughness: 1,
        },
    }
}

/// The stamping and effect sequence used by the shift tests: objects 1 and 2 stamped, a player
/// counter stamped, a sticker on object 1, a resolved effect and a granted static effect.
fn populate(g: &mut GameState) {
    g.stamp_object(o(1), StampReason::EntersZone).unwrap();
    g.stamp_object(o(2), StampReason::EntersZone).unwrap();
    g.stamp_counters(CounterHolder::Player(p(1)), "poison")
        .unwrap();
    g.stamp_sticker(o(1), 3).unwrap();
    let ts = g.stamp_resolved_effect().unwrap();
    g.register_effect(pump(ts, 1), None).unwrap();
    let ts2 = g.stamp_resolved_effect().unwrap();
    let id = EffectId::new(g.ids().effect.last_issued() + 5);
    g.effects_mut().register(id, granted(ts2, ts)).unwrap();
}

/// The id of the first registered effect.
fn first_effect(g: &GameState) -> EffectId {
    g.effects().iter().map(|(id, _)| id).next().unwrap()
}

/// REQ-LOOP-001 item 1, REQ-NFR-006, SRS 12.1 item 1: issuing ids or timestamps (monotonic
/// bookkeeping) never changes the loop hash, though it changes `state_hash` (invariant a).
#[test]
fn req_loop_001_issuing_ids_never_changes_the_loop_hash() {
    let mut g = game();
    populate(&mut g);
    let c = comp("zone.battlefield", 3);
    let before = h(&g, &c);
    let issuers: [fn(&mut GameState); 6] = [
        |g| {
            g.issue_card_id().unwrap();
        },
        |g| {
            g.issue_object_id().unwrap();
        },
        |g| {
            g.issue_ability_instance_id().unwrap();
        },
        |g| {
            g.issue_effect_id().unwrap();
        },
        |g| {
            g.issue_timestamp().unwrap();
        },
        |g| {
            g.issue_link_id().unwrap();
        },
    ];
    for issue in issuers {
        let full_before = g.state_hash();
        issue(&mut g);
        assert_ne!(g.state_hash(), full_before, "state_hash includes /ids");
        assert_eq!(h(&g, &c), before, "the loop hash excludes /ids");
    }
}

/// REQ-LOOP-001 item 1, SRS 12.1 item 1: shifting every timestamp (and every effect id) by a
/// constant leaves the hash unchanged: relative order only (invariant b).
#[test]
fn req_loop_001_timestamp_shift_is_invisible() {
    let mut a = game();
    populate(&mut a);
    let mut b = game();
    for _ in 0..5 {
        b.issue_timestamp().unwrap();
    }
    for _ in 0..3 {
        b.issue_effect_id().unwrap();
    }
    populate(&mut b);
    assert_ne!(a.timestamps(), b.timestamps());
    assert_ne!(a.state_hash(), b.state_hash());
    assert_eq!(h(&a, &none()), h(&b, &none()));
}

/// REQ-LOOP-001 item 1, SRS 12.1 item 1: swapping the relative order of two timestamps changes
/// the hash (invariant c), for two objects, an effect against an object and a counter against
/// a sticker.
#[test]
fn req_loop_001_relative_timestamp_order_is_hashed() {
    let mut a = game();
    a.stamp_object(o(1), StampReason::EntersZone).unwrap();
    a.stamp_object(o(2), StampReason::EntersZone).unwrap();
    let mut b = game();
    b.stamp_object(o(2), StampReason::EntersZone).unwrap();
    b.stamp_object(o(1), StampReason::EntersZone).unwrap();
    assert_ne!(h(&a, &none()), h(&b, &none()));

    let mut c = game();
    let ts = c.stamp_resolved_effect().unwrap();
    c.register_effect(pump(ts, 1), None).unwrap();
    c.stamp_object(o(1), StampReason::EntersZone).unwrap();
    let mut d = game();
    d.stamp_object(o(1), StampReason::EntersZone).unwrap();
    let ts = d.stamp_resolved_effect().unwrap();
    d.register_effect(pump(ts, 1), None).unwrap();
    assert_ne!(h(&c, &none()), h(&d, &none()));

    let mut e = game();
    e.stamp_counters(CounterHolder::Object(o(1)), "charge")
        .unwrap();
    e.stamp_sticker(o(1), 1).unwrap();
    let mut f = game();
    f.stamp_sticker(o(1), 1).unwrap();
    f.stamp_counters(CounterHolder::Object(o(1)), "charge")
        .unwrap();
    assert_ne!(h(&e, &none()), h(&f, &none()));
}

/// REQ-LOOP-001 item 1, SRS 12.1 item 1: equal timestamps keep equal ranks (an effect sharing
/// its object's timestamp differs from one stamped later).
#[test]
fn req_loop_001_equal_timestamps_stay_equal() {
    let mut a = game();
    let t1 = a.stamp_object(o(1), StampReason::EntersZone).unwrap();
    let mut b = a.clone();
    a.register_effect(pump(t1, 1), None).unwrap();
    let t2 = b.stamp_resolved_effect().unwrap();
    b.register_effect(pump(t2, 1), None).unwrap();
    assert_ne!(h(&a, &none()), h(&b, &none()));
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: every rules-relevant game component and every host
/// component changes the hash (invariant d).
#[test]
fn req_loop_001_each_rules_relevant_component_changes_the_hash() {
    type Mutation = Box<dyn Fn(&mut GameState)>;
    let base = game();
    let c = comp("stack", 1);
    let h0 = h(&base, &c);
    let mutations: Vec<(&str, Mutation)> = vec![
        (
            "life",
            Box::new(|g| g.player_mut(p(1)).unwrap().set_life(19)),
        ),
        (
            "counter",
            Box::new(|g| g.player_mut(p(2)).unwrap().set_counter("poison", 1)),
        ),
        (
            "designation",
            Box::new(|g| {
                g.player_mut(p(1))
                    .unwrap()
                    .set_designation("monarch", DesignationValue::Flag);
            }),
        ),
        (
            "prng",
            Box::new(|g| {
                g.prng_mut().next_u64();
            }),
        ),
        ("turn number", Box::new(|g| g.set_turn_number(4))),
        (
            "active player",
            Box::new(|g| g.set_active_player(Some(p(2))).unwrap()),
        ),
        (
            "priority player",
            Box::new(|g| g.set_priority_player(Some(p(1))).unwrap()),
        ),
        (
            "turn order",
            Box::new(|g| g.set_turn_order(vec![p(2), p(1)]).unwrap()),
        ),
        (
            "effect",
            Box::new(|g| {
                let ts = g.stamp_resolved_effect().unwrap();
                g.register_effect(pump(ts, 1), None).unwrap();
            }),
        ),
        (
            "timestamp entry",
            Box::new(|g| {
                g.stamp_object(o(9), StampReason::EntersZone).unwrap();
            }),
        ),
    ];
    for (what, mutate) in mutations {
        let mut g = base.clone();
        mutate(&mut g);
        assert_ne!(h(&g, &c), h0, "{what} must change the hash");
    }
    assert_ne!(h(&base, &comp("stack", 2)), h0, "changed component");
    let mut more = c.clone();
    more.insert("triggers".to_owned(), vec![]);
    assert_ne!(h(&base, &more), h0, "added component (even empty)");
    assert_ne!(h(&base, &none()), h0, "removed component");
    assert_ne!(h(&base, &comp("stack2", 1)), h0, "renamed component");
}

/// REQ-LOOP-001 item 1, REQ-CORE-001: the hash is a pure function of values; equal states
/// built in different orders hash equal (invariant e).
#[test]
fn req_loop_001_hash_depends_only_on_values() {
    let mut a = game();
    a.player_mut(p(1)).unwrap().set_life(7);
    a.player_mut(p(2)).unwrap().set_counter("energy", 3);
    a.set_turn_number(2);
    let mut b = game();
    b.set_turn_number(2);
    b.player_mut(p(2)).unwrap().set_counter("energy", 3);
    b.player_mut(p(1)).unwrap().set_life(5);
    b.player_mut(p(1)).unwrap().set_life(7);
    assert_eq!(a, b);
    let mut ca = LoopComponents::new();
    ca.insert("a".to_owned(), vec![1]);
    ca.insert("b".to_owned(), vec![2]);
    let mut cb = LoopComponents::new();
    cb.insert("b".to_owned(), vec![2]);
    cb.insert("a".to_owned(), vec![1]);
    assert_eq!(h(&a, &ca), h(&b, &cb));
    assert_eq!(h(&a.clone(), &ca), h(&a, &ca));
}

/// REQ-LOOP-001 item 1, SRS 12.1 item 1: an effect-creating loop with the same relative
/// structure repeats its hash (effect ids and timestamps are ranked, not absolute).
#[test]
fn req_loop_001_effect_churn_repeats_the_hash() {
    let mut g = game();
    g.stamp_object(o(1), StampReason::EntersZone).unwrap();
    let ts = g.stamp_resolved_effect().unwrap();
    let id = g.register_effect(pump(ts, 1), None).unwrap();
    let first = h(&g, &none());
    for _ in 0..4 {
        assert!(g.remove_effect(first_effect(&g)));
        let ts = g.stamp_resolved_effect().unwrap();
        let next = g.register_effect(pump(ts, 1), None).unwrap();
        assert!(next > id);
        assert_eq!(h(&g, &none()), first);
    }
    // A different modification is a different state.
    let current = first_effect(&g);
    g.remove_effect(current);
    let ts = g.stamp_resolved_effect().unwrap();
    g.register_effect(pump(ts, 2), None).unwrap();
    assert_ne!(h(&g, &none()), first);
}

/// REQ-LOOP-001 item 1, R12: an empty name or a name containing `/` is an error, never a
/// panic, and the detector is left unchanged.
#[test]
fn req_loop_001_invalid_component_names_are_errors() {
    let g = game();
    for bad in ["", "a/b", "/", "zone/"] {
        let c = comp(bad, 1);
        let want = Err(LoopError::InvalidComponentName(bad.to_owned()));
        assert_eq!(rules_relevant_hash(&g, &c), want);
        assert!(rules_relevant_tree(&g, &c).is_err());
        let mut d = LoopDetector::default();
        assert_eq!(d.hash_of(&g, &c), want);
        assert_eq!(
            d.observe(&g, &c),
            Err(LoopError::InvalidComponentName(bad.to_owned()))
        );
        assert_eq!(d.steps(), 0);
        assert_eq!(d.visited_len(), 0);
    }
    assert!(rules_relevant_hash(&g, &comp("zone.hand:1 ~x", 1)).is_ok());
}

/// REQ-NFR-006: the tree supports locating the first differing component; it has no `/ids`
/// subtree and no history leaf.
#[test]
fn req_nfr_006_tree_locates_first_divergence() {
    let a = game();
    let mut b = a.clone();
    b.player_mut(p(2)).unwrap().set_life(3);
    let ta = rules_relevant_tree(&a, &none()).unwrap();
    let tb = rules_relevant_tree(&b, &none()).unwrap();
    let want = ComponentPath::new(vec![
        Label::name("game"),
        Label::name("players"),
        Label::index(2),
        Label::name("life"),
    ]);
    assert_eq!(diff_first_divergence(&ta, &tb), Some(want));
    let tc = rules_relevant_tree(&a, &comp("zone", 1)).unwrap();
    assert_eq!(
        diff_first_divergence(&ta, &tc),
        Some(ComponentPath::new(vec![Label::name("host")]))
    );
    assert_eq!(
        ta.child_labels(&ComponentPath::root()),
        Some(vec![Label::name("game")])
    );
    let names: Vec<String> = ta
        .child_labels(&ComponentPath::new(vec![Label::name("game")]))
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        names,
        [
            "effects",
            "generators",
            "players",
            "prng",
            "timestamp_order",
            "turn"
        ]
    );
}

/// REQ-CORE-006, REQ-LOOP-001 item 1: the same inputs give identical digests across 10 runs,
/// full and incremental.
#[test]
fn req_core_006_identical_digests_across_runs() {
    let run = || {
        let mut g = game();
        populate(&mut g);
        g.player_mut(p(1)).unwrap().set_life(11);
        let c = comp("zone.library", 42);
        let mut d = LoopDetector::default();
        (h(&g, &c), d.hash_of(&g, &c).unwrap())
    };
    let first = run();
    assert_eq!(first.0, first.1);
    for _ in 0..9 {
        assert_eq!(run(), first);
    }
}

/// A value below `n` from the harness generator.
fn below(rng: &mut SplitMix64, n: u64) -> u64 {
    rng.next_u64() % n
}

/// One random mutation of the game or the host components (the property harness).
fn mutate(rng: &mut SplitMix64, g: &mut GameState, c: &mut LoopComponents) {
    const NAMES: [&str; 6] = ["zone.a", "zone.b", "stack", "triggers", "obj.1", "obj.2"];
    let name = |rng: &mut SplitMix64| NAMES[usize::try_from(below(rng, 6)).unwrap()];
    match below(rng, 12) {
        0..=2 => {
            let n = name(rng);
            let len = below(rng, 4);
            let bytes: Vec<u8> = (0..len)
                .map(|_| u8::try_from(below(rng, 4)).unwrap())
                .collect();
            c.insert(n.to_owned(), bytes);
        }
        3 | 4 => {
            let n = name(rng);
            c.remove(n);
        }
        5 => {
            let life = i64::try_from(below(rng, 5)).unwrap();
            let who = p(1 + below(rng, 2));
            g.player_mut(who).unwrap().set_life(life);
        }
        6 => {
            let obj = o(1 + below(rng, 3));
            g.stamp_object(obj, StampReason::EntersZone).unwrap();
        }
        7 => {
            let ts = g.stamp_resolved_effect().unwrap();
            let power = i64::try_from(below(rng, 2)).unwrap();
            g.register_effect(pump(ts, power), None).unwrap();
        }
        8 => {
            if !g.effects().is_empty() {
                g.remove_effect(first_effect(g));
            }
        }
        9 => {
            g.issue_object_id().unwrap();
        }
        10 => {
            if below(rng, 2) == 0 {
                c.clear();
            } else {
                g.forget_object_stamps(o(1 + below(rng, 3)));
            }
        }
        _ => {
            let who = p(1 + below(rng, 2));
            let amount = i64::try_from(below(rng, 3)).unwrap();
            g.player_mut(who).unwrap().set_counter("charge", amount);
        }
    }
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: the incremental hash equals the full recompute over a
/// seeded pseudo-random sequence of 600 component additions, changes and removals and game
/// mutations, for three seeds.
#[test]
fn req_loop_001_incremental_equals_full_recompute_property() {
    for seed in [1_u64, 77, 0xF00D] {
        let mut rng = SplitMix64::new(seed);
        let mut g = game();
        let mut c = LoopComponents::new();
        let mut d = LoopDetector::default();
        for step in 0..600 {
            mutate(&mut rng, &mut g, &mut c);
            let full = h(&g, &c);
            assert_eq!(d.hash_of(&g, &c).unwrap(), full, "seed {seed} step {step}");
            assert_eq!(d.hash_of(&g, &c).unwrap(), full, "idempotent");
        }
    }
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: removing the last host component removes the `/host`
/// subtree and a player that is gone loses its subtree, matching a from-scratch build.
#[test]
fn req_loop_001_incremental_prunes_emptied_subtrees() {
    let g2 = game();
    let g3 = GameState::new(7, 3, 20).unwrap();
    let mut d = LoopDetector::default();
    d.hash_of(&g3, &comp("only", 1)).unwrap();
    assert_eq!(d.hash_of(&g2, &none()).unwrap(), h(&g2, &none()));
    assert_eq!(
        d.hash_of(&g3, &comp("x", 2)).unwrap(),
        h(&g3, &comp("x", 2))
    );
}

/// REQ-LOOP-001 item 1: only the changed leaves are rehashed by the incremental tree.
#[test]
fn req_loop_001_incremental_rehashes_only_changed_leaves() {
    let mut g = game();
    populate(&mut g);
    let mut d = LoopDetector::default();
    d.hash_of(&g, &comp("zone", 1)).unwrap();
    let ops_before = d.tree_hash_operations();
    d.hash_of(&g, &comp("zone", 2)).unwrap();
    // The leaf, /host and the root.
    assert_eq!(d.tree_hash_operations() - ops_before, 3);
    let ops_before = d.tree_hash_operations();
    d.hash_of(&g, &comp("zone", 2)).unwrap();
    assert_eq!(d.tree_hash_operations(), ops_before, "nothing changed");
}

/// REQ-NFR-006: the layer tags of the effects leaf are the `crate::layers` table, one distinct
/// tag per layer in `Layer::ALL` order.
#[test]
fn req_nfr_006_layer_tags_follow_the_layers_table() {
    let tags: Vec<u8> = Layer::ALL
        .iter()
        .map(|&l| super::hash::layer_tag(l))
        .collect();
    assert_eq!(tags, (0..=10).collect::<Vec<u8>>());
}

// REQ-LOOP-001, CR 733.4. A fresh object receives a fresh timestamp and
// a new effect but occupies the same position relative to the rest of play.
#[test]
fn req_loop_001_heartbeat_object_ranks() {
    let position = |id| {
        let mut g = game();
        g.stamp_object(id, StampReason::EntersZone).unwrap();
        g.stamp_counters(CounterHolder::Object(id), "charge")
            .unwrap();
        let mut effect = pump(g.stamp_resolved_effect().unwrap(), 1);
        effect.source = Some(id);
        effect.affected = Affected::Objects(BTreeSet::from([id]));
        g.register_effect(effect, None).unwrap();
        g
    };
    let mut detector = LoopDetector::default();
    detector.set_objects(vec![o(1)]);
    assert_eq!(
        detector.observe(&position(o(1)), &none()).unwrap(),
        LoopVerdict::Continue
    );
    detector.set_objects(vec![o(301)]);
    assert!(matches!(
        detector.observe(&position(o(301)), &none()).unwrap(),
        LoopVerdict::MandatoryLoop(_)
    ));
}
