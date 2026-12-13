// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Combinatorial sampling without enumerating the answer space (REQ-TEST-001).

use fineprint_base::prng::Pcg64Dxsm;
use std::collections::BTreeSet;

pub(super) fn range(rng: &mut Pcg64Dxsm, lo: u64, hi: u64) -> Option<u64> {
    match hi.checked_sub(lo)? {
        u64::MAX => Some(rng.next_u64()),
        span => Some(lo + rng.next_bounded(span + 1)?),
    }
}

// Sample the number chosen in proportion to C(n,k), or C(n+k-1,k) with repetition.
// Start at the most numerous size. Accept a proposed k with the product of adjacent
// count ratios along the path from the peak to k. No binomial ever needs to fit a word.
pub(super) fn indices(
    rng: &mut Pcg64Dxsm,
    n: usize,
    min: u64,
    max: u64,
    repeats: bool,
) -> Option<Vec<usize>> {
    let repeats = repeats && n != 0;
    let n = n as u64;
    let max = if repeats { max } else { max.min(n) };
    // A malformed repeated-mode count must not create an unbounded allocation.
    if min > max || (repeats && max > 1_000_000) {
        return None;
    }
    if !repeats && min == 0 && max == n {
        return Some(
            (0..n as usize)
                .filter(|_| rng.next_u64() & 1 == 1)
                .collect(),
        );
    }
    let peak = if repeats {
        max
    } else {
        (n / 2).clamp(min, max)
    };
    'sample: loop {
        let k = range(rng, min, max)?;
        for j in (k + 1..=peak).rev() {
            let denominator = if repeats {
                n.checked_add(j - 1)?
            } else {
                n - j + 1
            };
            if rng.next_bounded(denominator)? >= j {
                continue 'sample;
            }
        }
        for j in peak..k {
            if rng.next_bounded(j + 1)? >= n - j {
                continue 'sample;
            }
        }
        // The i-th sorted element of a multiset becomes distinct by adding i.
        let pool = if repeats { (n - 1).checked_add(k)? } else { n };
        let mut result = rng.random_subset(usize::try_from(pool).ok()?, k as usize)?;
        if repeats {
            for (i, item) in result.iter_mut().enumerate() {
                *item -= i;
            }
        }
        return Some(result);
    }
}

pub(super) fn subset<T: Copy>(
    rng: &mut Pcg64Dxsm,
    items: &[T],
    min: u64,
    max: u64,
) -> Option<Vec<T>> {
    Some(
        indices(rng, items.len(), min, max, false)?
            .into_iter()
            .map(|i| items[i])
            .collect(),
    )
}

// Stars and bars. Floyd's algorithm chooses the bar positions without iterating through
// the total, which may be u64::MAX. A bar position can then require a 65th bit.
pub(super) fn divide(rng: &mut Pcg64Dxsm, total: u64, count: usize) -> Option<Vec<u64>> {
    if count == 0 {
        return (total == 0).then(Vec::new);
    }
    let mut bars = BTreeSet::new();
    let end = u128::from(total) + count as u128 - 1;
    for i in u128::from(total)..end {
        let pos = if let Ok(hi) = u64::try_from(i) {
            u128::from(range(rng, 0, hi)?)
        } else {
            loop {
                let x = (u128::from(rng.next_u64() & 1) << 64) | u128::from(rng.next_u64());
                if x <= i {
                    break x;
                }
            }
        };
        if !bars.insert(pos) {
            bars.insert(i);
        }
    }
    let mut start = 0;
    bars.into_iter()
        .chain([end])
        .map(|pos| {
            let amount = pos - start;
            start = pos + 1;
            u64::try_from(amount).ok()
        })
        .collect()
}

// Include each extra singleton outcome with the same probability as one member of
// the ordinary domain. For example, an ordered bottom of two from three cards gives
// six keep outcomes and one mulligan. A unique ordinary answer acts as a marker.
pub(super) fn with_extras<T>(
    rng: &mut Pcg64Dxsm,
    extras: Vec<T>,
    mut sample: impl FnMut(&mut Pcg64Dxsm) -> Option<(T, bool)>,
) -> Option<T> {
    loop {
        let (answer, marker) = sample(rng)?;
        if extras.is_empty() {
            return Some(answer);
        }
        let index = rng.next_bounded(extras.len() as u64 + 1)? as usize;
        if index == extras.len() {
            return Some(answer);
        }
        if marker {
            return extras.into_iter().nth(index);
        }
    }
}
