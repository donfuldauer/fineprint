// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native-effect usage counts for the coverage report (REQ-DSL-015, REQ-ING-013): counted
//! separately from support status. Integer arithmetic only (R3).

use std::collections::BTreeMap;

use super::NativeKey;

/// How often each native is called, per definition or merged (REQ-DSL-015). Ordered map
/// inside (R3); counts saturate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeUsage {
    /// Count per key.
    counts: BTreeMap<NativeKey, u64>,
}

impl NativeUsage {
    /// No use.
    #[must_use]
    pub fn new() -> NativeUsage {
        NativeUsage::default()
    }

    /// Counts one use of `key` (saturating).
    pub fn add(&mut self, key: NativeKey) {
        let n = self.counts.entry(key).or_insert(0);
        *n = n.saturating_add(1);
    }

    /// The uses of `key` (0 if none).
    #[must_use]
    pub fn get(&self, key: &NativeKey) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    /// The uses of every key (saturating sum).
    #[must_use]
    pub fn total(&self) -> u64 {
        self.counts.values().fold(0u64, |a, n| a.saturating_add(*n))
    }

    /// The number of distinct keys used.
    #[must_use]
    pub fn distinct(&self) -> usize {
        self.counts.len()
    }

    /// Every `(key, count)`, ascending by key.
    pub fn iter(&self) -> impl Iterator<Item = (&NativeKey, u64)> {
        self.counts.iter().map(|(k, n)| (k, *n))
    }

    /// Adds `other`'s counts (saturating; commutative and associative).
    pub fn merge(&mut self, other: &NativeUsage) {
        for (k, n) in &other.counts {
            let mine = self.counts.entry(k.clone()).or_insert(0);
            *mine = mine.saturating_add(*n);
        }
    }

    /// Whether no native is used.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }
}

/// Native-effect usage over many definitions, for the coverage report (REQ-ING-013: "the
/// native-effect count"). Counted separately from support status (SRS §14.8: using a native
/// "does not by itself lower a card's support status").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeUsageSummary {
    /// Definitions recorded.
    definitions_scanned: u64,
    /// Definitions with at least one native use.
    definitions_with_native: u64,
    /// Uses per key over every recorded definition.
    uses: NativeUsage,
}

impl NativeUsageSummary {
    /// Records one definition's usage: one more definition scanned, one more with a native if
    /// `usage` is non-empty, and its counts merged (all saturating).
    pub fn record(&mut self, usage: &NativeUsage) {
        self.definitions_scanned = self.definitions_scanned.saturating_add(1);
        if !usage.is_empty() {
            self.definitions_with_native = self.definitions_with_native.saturating_add(1);
        }
        self.uses.merge(usage);
    }

    /// The number of definitions recorded.
    #[must_use]
    pub fn definitions_scanned(&self) -> u64 {
        self.definitions_scanned
    }

    /// The number of recorded definitions that use a native.
    #[must_use]
    pub fn definitions_with_native(&self) -> u64 {
        self.definitions_with_native
    }

    /// The uses per key.
    #[must_use]
    pub fn uses(&self) -> &NativeUsage {
        &self.uses
    }

    /// SRS §14.8 target: fewer than 0.5% of scanned definitions use a native, in integer
    /// arithmetic: `definitions_with_native * 200 < definitions_scanned` (u128, no overflow);
    /// true when nothing was scanned.
    #[must_use]
    pub fn meets_target(&self) -> bool {
        self.definitions_scanned == 0
            || u128::from(self.definitions_with_native) * 200 < u128::from(self.definitions_scanned)
    }

    /// A summary with the given counters and no uses (tests of the extremes).
    #[cfg(test)]
    pub(super) fn with_counts(scanned: u64, with_native: u64) -> NativeUsageSummary {
        NativeUsageSummary {
            definitions_scanned: scanned,
            definitions_with_native: with_native,
            uses: NativeUsage::new(),
        }
    }
}
