// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-002, REQ-CAST-001. Whether the mana for a cost can be made is found without trying every
//! combination of the colors of many sources (CR 118.3, 601.2h), and the answer stays exact.

use fineprint_base::ids::ObjectId;
use fineprint_core::casting::ManaComponent;
use fineprint_core::mana::{
    ManaOutput, ManaPool, ManaSource, ManaType, SpendPurpose, plan_payment, preview_auto_tap,
};
use std::time::Instant;

/// Ten sources with one ability for each of three colors, and one of {G}{G}. The costs lack one
/// mana of two colors. One search tried up to 200000 combinations and took about a second.
#[test]
fn costs_just_out_of_reach_are_refused_quickly() {
    use ManaType::{Black, Blue, Green, Red, White};
    let mut sources = Vec::new();
    for n in 0..10 {
        for made in [[White, Blue, Black], [Black, Red, Green]][n % 2] {
            let id = ObjectId::new(n as u64 + 1);
            let output = vec![ManaOutput::new(&[made])];
            sources.push(ManaSource::new(id, &format!("{made:?}"), output).taps());
        }
    }
    let two = vec![ManaOutput::new(&[Green, Green])];
    sources.push(ManaSource::new(ObjectId::new(11), "two", two).taps());
    let search = |generic, white, blue| {
        let cost = ManaComponent {
            generic,
            white,
            blue,
            ..ManaComponent::default()
        };
        let purpose = SpendPurpose::default();
        preview_auto_tap(&ManaPool::default(), &sources, &cost, &purpose, 1).len()
    };
    assert_eq!(search(0, 3, 2), 1, "all five sources of white or blue");
    let start = Instant::now();
    for _ in 0..100 {
        for (generic, white, blue) in [(5, 3, 3), (5, 2, 4), (5, 5, 1), (6, 3, 3), (11, 2, 0)] {
            assert_eq!(search(generic, white, blue), 0);
        }
    }
    // Minutes before, and far below one second now: a generous bound for a slow machine.
    let took = start.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}

/// Whether some choice of at most one output per entry, and one entry per source, pays `cost`.
fn payable(
    sources: &[ManaSource],
    used: &[ObjectId],
    pool: &ManaPool,
    cost: &ManaComponent,
) -> bool {
    let Some((first, rest)) = sources.split_first() else {
        return plan_payment(pool, cost, &SpendPurpose::default()).is_some();
    };
    if payable(rest, used, pool, cost) {
        return true;
    }
    if used.contains(&first.source) {
        return false;
    }
    let used = [used, &[first.source]].concat();
    first.outputs.iter().any(|output| {
        let mut pool = pool.clone();
        for &mana_type in &output.types {
            pool.add(fineprint_core::mana::ManaUnit {
                mana_type,
                source: first.source,
                source_is_snow: first.source_is_snow,
                restrictions: vec![],
                riders: vec![],
            });
        }
        payable(rest, &used, &pool, cost)
    })
}

#[test]
fn the_answer_is_the_one_of_a_full_search() {
    let mut state = 7u64;
    let mut roll = move |n: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % n
    };
    let types = [ManaType::White, ManaType::Blue, ManaType::Colorless];
    let mut seen = [0; 2];
    for _ in 0..3000 {
        // Two entries can share a source.
        let sources: Vec<_> = (0..roll(5) + 1)
            .map(|n| {
                let outputs = (0..roll(3) + 1)
                    .map(|_| {
                        let made: Vec<_> =
                            (0..roll(2) + 1).map(|_| types[roll(3) as usize]).collect();
                        ManaOutput::new(&made)
                    })
                    .collect();
                let source = ManaSource::new(
                    ObjectId::new(1 + n - roll(2).min(n)),
                    &format!("a{n}"),
                    outputs,
                );
                let source = source.taps();
                if roll(3) == 0 { source.snow() } else { source }
            })
            .collect();
        let cost = ManaComponent {
            white: roll(3),
            blue: roll(3),
            colorless: roll(2),
            snow: roll(2),
            generic: roll(3),
            ..ManaComponent::default()
        };
        let pool = ManaPool::default();
        let found =
            !preview_auto_tap(&pool, &sources, &cost, &SpendPurpose::default(), 1).is_empty();
        assert_eq!(
            found,
            payable(&sources, &[], &pool, &cost),
            "{sources:?} {cost:?}"
        );
        seen[usize::from(found)] += 1;
    }
    assert!(seen.iter().all(|n| *n > 300), "{seen:?}");
}
