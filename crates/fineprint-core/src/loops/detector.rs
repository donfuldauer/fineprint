// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The loop detector: the incremental rules-relevant hash, the visited window, the
//! mandatory-loop verdict, choice classification and the step budget (REQ-LOOP-001 items 1,
//! 2, 3 and 5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{ComponentPath, Digest, MerkleTree};

use super::hash::{put, ranked_leaves};
use super::types::{
    AnswerRelation, ChoiceAnswer, ChoiceClass, EngineFault, LoopComponents, LoopConfig, LoopDraw,
    LoopError, LoopVerdict,
};
use crate::state::GameState;
use fineprint_base::ids::ObjectId;

/// One recorded position.
#[derive(Clone, Debug)]
struct Visit {
    /// The step index where it was recorded.
    step: u64,
    /// [`LoopDetector::set_reserves`] at that step.
    reserves: BTreeMap<Vec<u8>, u64>,
}

/// Detects mandatory loops while the engine advances with no choice pending (CR 104.4b,
/// CR 733.4), classifies choices that cannot break a loop (CR 733.5, CR 733.6) and enforces the
/// step budget `K_max` (SRS 12.1 item 5). See the module documentation for the host protocol.
#[derive(Clone, Debug)]
pub struct LoopDetector {
    /// The step budget.
    config: LoopConfig,
    /// The rules-relevant tree of the last hashed input, updated leaf by leaf.
    tree: MerkleTree,
    /// The leaf paths currently in `tree`.
    paths: BTreeSet<ComponentPath>,
    /// The hashes of the current window, each with the step index where it was first recorded.
    visited: BTreeMap<Digest, Visit>,
    /// What is left now, beyond what the hash counts, of the equal things a chain can use up.
    reserves: BTreeMap<Vec<u8>, u64>,
    steps: u64,
    objects: BTreeMap<ObjectId, ObjectId>,
}

impl Default for LoopDetector {
    /// `LoopDetector::new(LoopConfig::default())`.
    fn default() -> Self {
        LoopDetector::new(LoopConfig::default())
    }
}

impl LoopDetector {
    /// A detector with an empty window and an empty tree.
    #[must_use]
    pub fn new(config: LoopConfig) -> LoopDetector {
        LoopDetector {
            config,
            tree: MerkleTree::new(),
            paths: BTreeSet::new(),
            visited: BTreeMap::new(),
            reserves: BTreeMap::new(),
            steps: 0,
            objects: BTreeMap::new(),
        }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> LoopConfig {
        self.config
    }

    /// The exact counts of the next observed position that its hash caps. A chain that uses such
    /// things up ends by itself, so a hash that repeats with fewer of them left is no repeat
    /// (CR 104.4b; docs/DECISIONS.md "#422 — Endless chains of state-based actions").
    pub(crate) fn set_reserves(&mut self, reserves: BTreeMap<Vec<u8>, u64>) {
        self.reserves = reserves;
    }

    /// Removes the leaf at `path` and every ancestor the removal leaves empty, so the tree
    /// stays equal to one built from scratch (which has no empty internal nodes).
    pub(crate) fn set_objects(&mut self, objects: Vec<ObjectId>) {
        self.objects.clear();
        for id in objects {
            let rank = ObjectId::new(self.objects.len() as u64 + 1);
            self.objects.entry(id).or_insert(rank);
        }
    }

    fn remove_leaf(&mut self, path: &ComponentPath) {
        self.tree.remove(path);
        let labels = path.labels();
        for depth in (1..labels.len()).rev() {
            let ancestor = ComponentPath::new(labels.iter().take(depth).cloned().collect());
            match self.tree.child_labels(&ancestor) {
                Some(children) if children.is_empty() => {
                    self.tree.remove(&ancestor);
                }
                _ => break,
            }
        }
    }

    /// The incremental rules-relevant hash of `(game, components)` WITHOUT recording a step
    /// (REQ-LOOP-001 item 1, REQ-NFR-006): only the leaves whose payloads changed are rehashed,
    /// leaves of components that disappeared are removed. Always equal to
    /// [`rules_relevant_hash`](super::rules_relevant_hash)`(game, components)`.
    ///
    /// # Errors
    /// [`LoopError::InvalidComponentName`] if a component name is empty or contains `/`; the
    /// detector is then unchanged.
    pub fn hash_of(
        &mut self,
        game: &GameState,
        components: &LoopComponents,
    ) -> Result<Digest, LoopError> {
        let next = ranked_leaves(game, components, &self.objects)?;
        let gone: Vec<ComponentPath> = self
            .paths
            .iter()
            .filter(|p| !next.contains_key(*p))
            .cloned()
            .collect();
        for path in &gone {
            self.remove_leaf(path);
        }
        let mut paths = BTreeSet::new();
        for (path, payload) in next {
            // `set_leaf` leaves an unchanged payload clean, so only changed leaves rehash.
            put(&mut self.tree, &path, payload);
            paths.insert(path);
        }
        self.paths = paths;
        Ok(self.tree.root_digest())
    }

    /// Records the state after one choice-free heartbeat iteration and judges it. In order:
    ///
    /// 1. the hash was seen in the current window: [`LoopVerdict::MandatoryLoop`], nothing
    ///    recorded, the window unchanged (CR 104.4b, CR 733.4);
    /// 2. otherwise the hash is recorded at index `steps` and `steps` grows by one;
    /// 3. if `steps` now exceeds `K_max`: [`LoopVerdict::StepBudgetExceeded`] (not a game
    ///    result, SRS 12.1 item 5) and the window is cleared; the detector keeps working.
    ///
    /// Otherwise [`LoopVerdict::Continue`].
    ///
    /// # Errors
    /// [`LoopError::InvalidComponentName`]; the detector is then unchanged.
    pub fn observe(
        &mut self,
        game: &GameState,
        components: &LoopComponents,
    ) -> Result<LoopVerdict, LoopError> {
        let hash = self.hash_of(game, components)?;
        // CR 104.4b, CR 733.4: a repeated state with no breaking choice in between is a loop of
        // mandatory actions.
        if let Some(visit) = self.visited.get(&hash)
            && !self.used_up_since(visit)
        {
            let first_seen_step = visit.step;
            return Ok(LoopVerdict::MandatoryLoop(LoopDraw {
                hash,
                first_seen_step,
                repeated_at_step: self.steps,
            }));
        }
        Ok(self.record(hash))
    }

    /// Whether less is left of something than at `visit`. What isn't listed is within the cap.
    fn used_up_since(&self, visit: &Visit) -> bool {
        let left = |key| self.reserves.get(key).copied().unwrap_or(0);
        visit.reserves.iter().any(|(key, &n)| left(key) < n)
    }

    /// Records the position last observed although its hash repeats, because the host can't show
    /// that nothing was used up since: the chain goes on until the step budget is spent.
    pub(crate) fn record_in_doubt(&mut self) -> LoopVerdict {
        let hash = self.tree.root_digest();
        self.record(hash)
    }

    fn record(&mut self, hash: Digest) -> LoopVerdict {
        let visit = Visit {
            step: self.steps,
            reserves: self.reserves.clone(),
        };
        self.visited.insert(hash, visit);
        self.steps = self.steps.saturating_add(1);
        // SRS 12.1 item 5: the safety valve; an engine fault, never a game result.
        if self.steps > self.config.k_max() {
            let fault = EngineFault::step_budget_exceeded(self.config.k_max(), self.steps);
            self.reset();
            return LoopVerdict::StepBudgetExceeded(fault);
        }
        LoopVerdict::Continue
    }

    /// Classifies a pending choice by its possible `answers` (CR 733.5, CR 733.6).
    ///
    /// [`ChoiceClass::Mandatory`] iff at least one answer is
    /// [`AnswerRelation::CalledForByLoop`] and every such answer leads to a hash already in the
    /// visited window. [`AnswerRelation::Unrelated`] answers (CR 733.5) and
    /// [`AnswerRelation::UnlessAlternative`] answers (CR 733.6) are ignored: no player can be
    /// forced to take them. Otherwise [`ChoiceClass::Optional`]. Pure.
    #[must_use]
    pub fn judge_choice(&self, answers: &[ChoiceAnswer]) -> ChoiceClass {
        let mut called_for = answers
            .iter()
            .filter(|a| a.relation == AnswerRelation::CalledForByLoop)
            .peekable();
        if called_for.peek().is_none() {
            return ChoiceClass::Optional;
        }
        // CR 733.5, CR 733.6: only the answers the loop itself calls for decide.
        if called_for.all(|a| self.visited.contains_key(&a.resulting_hash)) {
            ChoiceClass::Mandatory
        } else {
            ChoiceClass::Optional
        }
    }

    /// A player answered the choice with `answers[chosen]`. If
    /// [`judge_choice`](LoopDetector::judge_choice)`(answers)` is
    /// [`ChoiceClass::Mandatory`] and the chosen answer is
    /// [`AnswerRelation::CalledForByLoop`], the window is kept and `Mandatory` is returned.
    /// Otherwise the choice broke or changed the loop: the window is cleared and `Optional` is
    /// returned (CR 733.5, CR 733.6).
    ///
    /// # Errors
    /// [`LoopError::ChosenOutOfRange`] if `chosen >= answers.len()`; the detector is then
    /// unchanged.
    pub fn choice_answered(
        &mut self,
        answers: &[ChoiceAnswer],
        chosen: usize,
    ) -> Result<ChoiceClass, LoopError> {
        let Some(answer) = answers.get(chosen) else {
            return Err(LoopError::ChosenOutOfRange {
                chosen,
                len: answers.len(),
            });
        };
        if self.judge_choice(answers) == ChoiceClass::Mandatory
            && answer.relation == AnswerRelation::CalledForByLoop
        {
            Ok(ChoiceClass::Mandatory)
        } else {
            self.reset();
            Ok(ChoiceClass::Optional)
        }
    }

    pub(crate) fn record_continuation(&mut self, relation: AnswerRelation) {
        // Passing or declining an alternative leaves the observed position
        // unchanged. Resolution is a separate transition checked by observe.
        let position = self.tree.root_digest();
        let answers = [
            ChoiceAnswer {
                resulting_hash: position,
                relation: AnswerRelation::CalledForByLoop,
            },
            ChoiceAnswer {
                resulting_hash: position,
                relation,
            },
        ];
        let _ = self.choice_answered(
            &answers,
            usize::from(relation != AnswerRelation::CalledForByLoop),
        );
    }

    #[must_use]
    /// Number of observations in the active window.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// The number of distinct hashes in the current window.
    #[must_use]
    pub fn visited_len(&self) -> usize {
        self.visited.len()
    }

    /// The cumulative digest computations of the incremental tree (tests only).
    #[cfg(test)]
    pub(super) fn tree_hash_operations(&self) -> u64 {
        self.tree.hash_operations()
    }

    /// Clears the window (visited hashes and step count); the incremental tree is kept.
    pub fn reset(&mut self) {
        self.visited.clear();
        self.steps = 0;
    }
}
