// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The optional-loop shortcut protocol (REQ-LOOP-001 items 4 and 6, REQ-NET-003; SRS 12.1):
//! shortcut proposals, the accept/shorten round, the mandatory different choice after a
//! shortening, the fragmented-loop chooser, fast-forwarding and the tournament loop policy.
//!
//! Everything here is pure and deterministic: ordered containers, integers only, no clock,
//! globals or I/O (REQ-CORE-001, REQ-CORE-006). Every user-controlled count, index and nesting
//! is handled with checked arithmetic and without materialising an expanded sequence, so no
//! input can panic, overflow the stack or exhaust memory (R12).

use std::collections::BTreeMap;
use std::fmt;

use fineprint_base::encode::{CanonicalEncode, put_variant};
use fineprint_base::ids::PlayerId;

use crate::choice::{ChoicePayload, ChoiceResponse, ShortcutUntil};

/// The deepest nesting of [`ShortcutItem::Repeat`] a proposal may have (a top-level `Repeat`
/// has depth 1). Deeper proposals are rejected with [`ShortcutError::NestingTooDeep`], so every
/// walk of a proposal is depth-bounded.
pub const MAX_NESTING_DEPTH: u32 = 64;

/// One game choice of one player in a shortcut proposal (CR 733.2a): the player and an opaque,
/// host-supplied canonical description of the choice (taking an action or passing priority).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShortcutStep {
    /// The player who makes the choice (the player with priority at that point).
    pub player: PlayerId,
    /// The host's canonical description of the choice.
    pub choice: String,
}

/// One element of a proposed shortcut sequence (CR 733.2a: a non-repetitive series of
/// choices, a loop repeated a specified number of times, multiple loops or nested loops).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShortcutItem {
    /// A single game choice.
    Step(ShortcutStep),
    /// `body` repeated `count` times. A `count` of 0 contributes no steps.
    Repeat {
        /// How many times the body is repeated.
        count: u64,
        /// The repeated items (may themselves contain `Repeat`s).
        body: Vec<ShortcutItem>,
    },
    /// A conditional action, where the outcome of a game event determines the next action.
    /// Representable only so that it can be rejected (CR 733.2a).
    Conditional {
        /// The host's description of the conditional action.
        description: String,
    },
}

/// The tournament loop policy (REQ-LOOP-001 item 6, CR 733.1c): a separate configuration
/// layer, not part of [`LoopConfig`](super::LoopConfig) or
/// [`LoopDetector`](super::LoopDetector). When `enabled`, it takes precedence over the
/// default shortcut rules and [`propose_shortcut`] rejects proposals that exceed any of its
/// limits. The engine ships no Tournament Rules text or numbers: every limit is host-supplied.
/// The default is disabled with no limits.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TournamentLoopPolicy {
    /// Whether the policy applies. A disabled policy restricts nothing.
    pub enabled: bool,
    /// The largest number of expanded steps a proposal may have.
    pub max_expanded_steps: Option<u64>,
    /// The largest `count` any `Repeat` may have.
    pub max_repeat_count: Option<u64>,
    /// The deepest `Repeat` nesting a proposal may have (a top-level `Repeat` has depth 1).
    pub max_nesting_depth: Option<u32>,
}

/// A limit of an enabled [`TournamentLoopPolicy`] that a proposal exceeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyViolation {
    /// The expanded sequence is longer than `max_expanded_steps`.
    ExpandedStepsExceeded {
        /// The expanded length of the proposal.
        len: u64,
        /// The policy limit.
        max: u64,
    },
    /// A `Repeat` count is larger than `max_repeat_count`.
    RepeatCountExceeded {
        /// The largest repeat count in the proposal.
        count: u64,
        /// The policy limit.
        max: u64,
    },
    /// The `Repeat` nesting is deeper than `max_nesting_depth`.
    NestingTooDeep {
        /// The nesting depth of the proposal (saturated at `u32::MAX`).
        depth: u32,
        /// The policy limit.
        max: u32,
    },
}

impl fmt::Display for PolicyViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyViolation::ExpandedStepsExceeded { len, max } => write!(
                f,
                "the shortcut has {len} expanded steps, above the tournament limit {max}"
            ),
            PolicyViolation::RepeatCountExceeded { count, max } => write!(
                f,
                "the shortcut repeats {count} times, above the tournament limit {max}"
            ),
            PolicyViolation::NestingTooDeep { depth, max } => write!(
                f,
                "the shortcut nests loops {depth} deep, above the tournament limit {max}"
            ),
        }
    }
}

/// An error of the shortcut protocol. A function that returns one changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutError {
    /// The proposal contains a conditional action (CR 733.2a).
    ConditionalAction,
    /// The proposal expands to no step at all.
    EmptySequence,
    /// The expanded length of the proposal does not fit in a `u64`.
    LengthOverflow,
    /// The `Repeat` nesting is deeper than [`MAX_NESTING_DEPTH`].
    NestingTooDeep,
    /// An enabled tournament policy rejects the proposal (CR 733.1c).
    PolicyViolation(PolicyViolation),
    /// The choice response is neither `ACCEPT` nor `SHORTEN`.
    NotAShortcutResponse,
    /// The expanded sequence is longer than the caller's payload limit.
    SequenceTooLong {
        /// The expanded length.
        len: u64,
        /// The limit given.
        limit: usize,
    },
    /// The proposer is not in the turn order.
    ProposerNotInTurnOrder,
    /// A player appears more than once in the turn order.
    DuplicatePlayer,
    /// The turn order has fewer than two players.
    TooFewPlayers,
    /// The responding player is not the next responder.
    OutOfTurn,
    /// Every other player has already responded.
    RoundFinished,
    /// A shortening must name a point before the current ending point (CR 733.2b).
    ShortenNotEarlier {
        /// The index named.
        at_index: u64,
        /// The current ending point.
        current_end: u64,
    },
    /// The choice is made by a player other than the one who must choose.
    WrongPlayer,
    /// The choice is the one that must not be made again (CR 733.2c, CR 733.3).
    SameChoiceAsProposed,
    /// No involved player is in the turn order (CR 733.3).
    NoInvolvedPlayer,
    /// The active player is not in the turn order.
    ActiveNotInTurnOrder,
    /// A fast-forwarded value does not fit in an `i64`.
    Overflow {
        /// The first key, in ascending order, whose value overflows.
        key: String,
    },
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShortcutError::ConditionalAction => {
                f.write_str("a shortcut cannot include conditional actions")
            }
            ShortcutError::EmptySequence => f.write_str("the shortcut contains no game choice"),
            ShortcutError::LengthOverflow => {
                f.write_str("the expanded shortcut length does not fit in 64 bits")
            }
            ShortcutError::NestingTooDeep => write!(
                f,
                "the shortcut nests loops deeper than {MAX_NESTING_DEPTH} levels"
            ),
            ShortcutError::PolicyViolation(v) => write!(f, "tournament loop policy: {v}"),
            ShortcutError::NotAShortcutResponse => {
                f.write_str("the response is neither ACCEPT nor SHORTEN")
            }
            ShortcutError::SequenceTooLong { len, limit } => write!(
                f,
                "the shortcut has {len} expanded steps, above the payload limit {limit}"
            ),
            ShortcutError::ProposerNotInTurnOrder => {
                f.write_str("the proposer is not in the turn order")
            }
            ShortcutError::DuplicatePlayer => {
                f.write_str("a player appears twice in the turn order")
            }
            ShortcutError::TooFewPlayers => f.write_str("a shortcut round needs two players"),
            ShortcutError::OutOfTurn => f.write_str("it is not this player's turn to respond"),
            ShortcutError::RoundFinished => f.write_str("every player has already responded"),
            ShortcutError::ShortenNotEarlier {
                at_index,
                current_end,
            } => write!(
                f,
                "shortening at {at_index} is not before the current ending point {current_end}"
            ),
            ShortcutError::WrongPlayer => f.write_str("the choice is made by the wrong player"),
            ShortcutError::SameChoiceAsProposed => {
                f.write_str("the player must make a different game choice")
            }
            ShortcutError::NoInvolvedPlayer => {
                f.write_str("no involved player is in the turn order")
            }
            ShortcutError::ActiveNotInTurnOrder => {
                f.write_str("the active player is not in the turn order")
            }
            ShortcutError::Overflow { key } => {
                write!(f, "fast-forwarding `{key}` overflows a 64-bit value")
            }
        }
    }
}

impl std::error::Error for ShortcutError {}

/// A compiled sequence: its nodes, the cumulative end offset of each node and its length.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seq {
    /// The nodes in order.
    nodes: Vec<Node>,
    /// `ends[i]` is the expanded offset just after node `i`.
    ends: Vec<u64>,
    /// The expanded length.
    len: u64,
}

/// A compiled item (no conditionals).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    /// One step.
    Step(ShortcutStep),
    /// A repeated body.
    Repeat {
        /// The repeat count (non-zero when the node has a non-zero length).
        count: u64,
        /// The compiled body.
        body: Seq,
    },
}

/// Compiles `items` (no conditionals, nesting at most [`MAX_NESTING_DEPTH`], so the recursion
/// is bounded). Errors only on length overflow.
fn compile(items: &[ShortcutItem]) -> Result<Seq, ShortcutError> {
    let mut nodes = Vec::with_capacity(items.len());
    let mut ends = Vec::with_capacity(items.len());
    let mut len: u64 = 0;
    for item in items {
        let (node, node_len) = match item {
            ShortcutItem::Step(step) => (Node::Step(step.clone()), 1),
            ShortcutItem::Repeat { count, body } => {
                let body = compile(body)?;
                let node_len = count
                    .checked_mul(body.len)
                    .ok_or(ShortcutError::LengthOverflow)?;
                (
                    Node::Repeat {
                        count: *count,
                        body,
                    },
                    node_len,
                )
            }
            ShortcutItem::Conditional { .. } => return Err(ShortcutError::ConditionalAction),
        };
        len = len
            .checked_add(node_len)
            .ok_or(ShortcutError::LengthOverflow)?;
        nodes.push(node);
        ends.push(len);
    }
    Ok(Seq { nodes, ends, len })
}

/// Facts gathered by one iterative walk of the item tree.
struct Scan {
    /// Whether a conditional action occurs anywhere.
    conditional: bool,
    /// The deepest `Repeat` nesting (saturated).
    depth: u32,
    /// The largest `Repeat` count, if any `Repeat` occurs.
    max_count: Option<u64>,
}

/// Walks the item tree iteratively (no recursion, so any nesting is safe).
fn scan(items: &[ShortcutItem]) -> Scan {
    let mut out = Scan {
        conditional: false,
        depth: 0,
        max_count: None,
    };
    let mut stack: Vec<(&ShortcutItem, u32)> = items.iter().map(|i| (i, 0)).collect();
    while let Some((item, level)) = stack.pop() {
        match item {
            ShortcutItem::Step(_) => {}
            ShortcutItem::Conditional { .. } => out.conditional = true,
            ShortcutItem::Repeat { count, body } => {
                let depth = level.saturating_add(1);
                out.depth = out.depth.max(depth);
                out.max_count = Some(out.max_count.map_or(*count, |m| m.max(*count)));
                stack.extend(body.iter().map(|i| (i, depth)));
            }
        }
    }
    out
}

/// Drops an item tree iteratively, so a deeply nested rejected proposal cannot overflow the
/// stack through recursive drop glue.
fn dismantle(items: Vec<ShortcutItem>) {
    let mut stack = items;
    while let Some(item) = stack.pop() {
        if let ShortcutItem::Repeat { body, .. } = item {
            stack.extend(body);
        }
    }
}

/// A validated shortcut proposal (CR 733.2a). Its expanded sequence is never materialised:
/// [`ShortcutProposal::step_at`] computes any step in time proportional to the nesting depth
/// (times a logarithm of the widest item list).
///
/// The ending point of the proposal is the priority point after the last step, index
/// [`ShortcutProposal::total_len`]. At an index `i < total_len()` the player with priority is
/// `step_at(i).player`, who is about to make the proposed choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutProposal {
    /// The player who suggested the shortcut.
    proposer: PlayerId,
    /// The items as proposed.
    items: Vec<ShortcutItem>,
    /// The compiled form.
    seq: Seq,
    /// Where it ends at the latest.
    until: Option<ShortcutUntil>,
}

/// Proposes a shortcut (REQ-LOOP-001 item 4): the player with priority, `proposer`, describes
/// a sequence of game choices for all players (CR 733.2a). The sequence may be a plain series,
/// a loop repeated a given number of times, multiple or nested loops, and may cross turns; it
/// can't include conditional actions (CR 733.2a). When `policy` is `Some` and enabled, the
/// tournament loop policy takes precedence and its limits apply (CR 733.1c).
///
/// The host is responsible for the legality of the described choices; the engine checks only
/// the shape of the proposal.
///
/// # Errors
/// Checked in this order: [`ShortcutError::ConditionalAction`] (anywhere, at any depth);
/// [`ShortcutError::PolicyViolation`] with [`PolicyViolation::NestingTooDeep`];
/// [`ShortcutError::NestingTooDeep`] (deeper than [`MAX_NESTING_DEPTH`]);
/// [`PolicyViolation::RepeatCountExceeded`]; [`ShortcutError::LengthOverflow`];
/// [`ShortcutError::EmptySequence`]; [`PolicyViolation::ExpandedStepsExceeded`].
pub fn propose_shortcut(
    proposer: PlayerId,
    items: Vec<ShortcutItem>,
    policy: Option<&TournamentLoopPolicy>,
) -> Result<ShortcutProposal, ShortcutError> {
    match validate(&items, policy) {
        Ok(seq) => Ok(ShortcutProposal {
            proposer,
            items,
            seq,
            until: None,
        }),
        Err(e) => {
            dismantle(items);
            Err(e)
        }
    }
}

/// Validates and compiles `items` under `policy`.
fn validate(
    items: &[ShortcutItem],
    policy: Option<&TournamentLoopPolicy>,
) -> Result<Seq, ShortcutError> {
    // CR 733.1c: an enabled tournament policy takes precedence.
    let policy = policy.filter(|p| p.enabled);
    let facts = scan(items);
    // CR 733.2a: no conditional actions.
    if facts.conditional {
        return Err(ShortcutError::ConditionalAction);
    }
    if let Some(max) = policy.and_then(|p| p.max_nesting_depth)
        && facts.depth > max
    {
        return Err(ShortcutError::PolicyViolation(
            PolicyViolation::NestingTooDeep {
                depth: facts.depth,
                max,
            },
        ));
    }
    if facts.depth > MAX_NESTING_DEPTH {
        return Err(ShortcutError::NestingTooDeep);
    }
    if let (Some(max), Some(count)) = (policy.and_then(|p| p.max_repeat_count), facts.max_count)
        && count > max
    {
        return Err(ShortcutError::PolicyViolation(
            PolicyViolation::RepeatCountExceeded { count, max },
        ));
    }
    let seq = compile(items)?;
    if seq.len == 0 {
        return Err(ShortcutError::EmptySequence);
    }
    if let Some(max) = policy.and_then(|p| p.max_expanded_steps)
        && seq.len > max
    {
        return Err(ShortcutError::PolicyViolation(
            PolicyViolation::ExpandedStepsExceeded { len: seq.len, max },
        ));
    }
    Ok(seq)
}

impl ShortcutProposal {
    /// The same proposal, ending at `until` at the latest. The host applies it: the ending points
    /// of the round are places in the sequence.
    #[must_use]
    pub fn with_until(mut self, until: Option<ShortcutUntil>) -> Self {
        self.until = until;
        self
    }

    /// Where the shortcut ends at the latest, if not only with its sequence.
    #[must_use]
    pub fn until(&self) -> Option<ShortcutUntil> {
        self.until
    }

    /// The player who suggested the shortcut.
    #[must_use]
    pub fn proposer(&self) -> PlayerId {
        self.proposer
    }

    /// The number of expanded steps (at least 1).
    #[must_use]
    pub fn total_len(&self) -> u64 {
        self.seq.len
    }

    /// The items as proposed.
    #[must_use]
    pub fn items(&self) -> &[ShortcutItem] {
        &self.items
    }

    /// The expanded step at `index`, or `None` if `index >= total_len()`. Computed without
    /// expanding the sequence.
    #[must_use]
    pub fn step_at(&self, index: u64) -> Option<ShortcutStep> {
        if index >= self.seq.len {
            return None;
        }
        let mut seq = &self.seq;
        let mut i = index;
        loop {
            // The first node whose end is past `i` contains `i` (zero-length nodes are skipped).
            let pos = seq.ends.partition_point(|&end| end <= i);
            let node = seq.nodes.get(pos)?;
            let start = match pos.checked_sub(1) {
                Some(prev) => *seq.ends.get(prev)?,
                None => 0,
            };
            let local = i.checked_sub(start)?;
            match node {
                Node::Step(step) => return Some(step.clone()),
                Node::Repeat { body, .. } => {
                    i = local.checked_rem(body.len)?;
                    seq = body;
                }
            }
        }
    }

    /// The `SHORTCUT_RESPONSE` payload (REQ-NET-003, CR 733.2b): one description per expanded
    /// step, in order, each `"<player>:<choice>"` with the player's `Debug` form (for example
    /// `PlayerId(1):pass`).
    ///
    /// # Errors
    /// [`ShortcutError::SequenceTooLong`] if `total_len() > limit`, or if the sequence cannot
    /// be allocated at all; nothing larger than `limit` is ever allocated.
    pub fn to_payload(&self, limit: usize) -> Result<ChoicePayload, ShortcutError> {
        let too_long = ShortcutError::SequenceTooLong {
            len: self.seq.len,
            limit,
        };
        let len = usize::try_from(self.seq.len).map_err(|_| too_long.clone())?;
        if len > limit {
            return Err(too_long);
        }
        let mut sequence: Vec<String> = Vec::new();
        // A limit too large to allocate is reported, never a capacity panic.
        sequence.try_reserve_exact(len).map_err(|_| too_long)?;
        for index in 0..self.seq.len {
            if let Some(step) = self.step_at(index) {
                sequence.push(format!("{:?}:{}", step.player, step.choice));
            }
        }
        Ok(ChoicePayload::ShortcutResponse {
            sequence,
            until: self.until,
        })
    }
}

/// A response to a shortcut proposal (REQ-NET-003, CR 733.2b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutResponse {
    /// Accept the proposed sequence (up to the current ending point).
    Accept,
    /// Shorten the sequence: the player will make a different game choice at the priority
    /// point before step `at_index`, which becomes the new ending point.
    Shorten {
        /// The index in the expanded sequence where the shortcut stops.
        at_index: u64,
    },
}

impl TryFrom<&ChoiceResponse> for ShortcutResponse {
    type Error = ShortcutError;

    /// `ACCEPT` and `SHORTEN{atIndex}` only (REQ-NET-003).
    fn try_from(value: &ChoiceResponse) -> Result<Self, Self::Error> {
        match value {
            ChoiceResponse::Accept => Ok(ShortcutResponse::Accept),
            ChoiceResponse::Shorten { at_index } => Ok(ShortcutResponse::Shorten {
                at_index: *at_index,
            }),
            _ => Err(ShortcutError::NotAShortcutResponse),
        }
    }
}

impl From<ShortcutResponse> for ChoiceResponse {
    fn from(value: ShortcutResponse) -> Self {
        match value {
            ShortcutResponse::Accept => ChoiceResponse::Accept,
            ShortcutResponse::Shorten { at_index } => ChoiceResponse::Shorten { at_index },
        }
    }
}

/// The choice a player must not repeat after a shortened shortcut (CR 733.2c).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MustDiffer {
    /// The player who has priority at the ending point.
    pub player: PlayerId,
    /// The ending point (the index of the proposed step that must not be taken).
    pub index: u64,
    /// The step originally proposed there.
    pub proposed: ShortcutStep,
}

/// The agreed result of a shortcut round (CR 733.2c).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutOutcome {
    /// The agreed ending point: steps `0..end_index` are taken as proposed.
    pub end_index: u64,
    /// Whether the proposal was shortened.
    pub shortened: bool,
    /// When shortened, the choice the player now with priority must not make.
    pub must_differ: Option<MustDiffer>,
}

impl ShortcutOutcome {
    /// The number of proposed steps taken (`end_index`).
    #[must_use]
    pub fn steps_to_take(&self) -> u64 {
        self.end_index
    }

    /// The proposed step the player now with priority must not take, if the shortcut was
    /// shortened, so the host can remove it from the legal choices (CR 733.2c).
    #[must_use]
    pub fn forbidden_choice(&self) -> Option<&ShortcutStep> {
        self.must_differ.as_ref().map(|m| &m.proposed)
    }

    /// Checks the first choice made at the ending point (CR 733.2c: if the shortcut was
    /// shortened, the player who now has priority must make a different game choice than what
    /// was originally proposed for that player). Always `Ok` if it was not shortened.
    ///
    /// # Errors
    /// [`ShortcutError::WrongPlayer`] if `actual` is not by that player;
    /// [`ShortcutError::SameChoiceAsProposed`] if it is the proposed choice.
    pub fn check_choice(&self, actual: &ShortcutStep) -> Result<(), ShortcutError> {
        match &self.must_differ {
            None => Ok(()),
            Some(m) => check_different_choice(&m.proposed, actual),
        }
    }
}

/// The result of a valid response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundStatus {
    /// More players must respond; `next_responder` is next.
    Pending {
        /// The next player to respond.
        next_responder: PlayerId,
    },
    /// Every other player has responded; the shortcut is taken (CR 733.2c).
    Agreed(ShortcutOutcome),
}

/// The accept/shorten round of a shortcut proposal (REQ-LOOP-001 item 4, CR 733.2b, 733.2c).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRound {
    /// The proposal.
    proposal: ShortcutProposal,
    /// The turn order as given.
    turn_order: Vec<PlayerId>,
    /// The other players, in turn order starting after the proposer.
    responders: Vec<PlayerId>,
    /// How many responders have responded.
    responded: usize,
    /// The current ending point.
    current_end: u64,
}

impl CanonicalEncode for ShortcutItem {
    /// A step 0 (player, choice), a repetition 1 (count, body) or a conditional action 2.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            ShortcutItem::Step(step) => {
                put_variant(out, 0);
                step.player.encode_canonical(out);
                step.choice.encode_canonical(out);
            }
            ShortcutItem::Repeat { count, body } => {
                put_variant(out, 1);
                count.encode_canonical(out);
                body.encode_canonical(out);
            }
            ShortcutItem::Conditional { description } => {
                put_variant(out, 2);
                description.encode_canonical(out);
            }
        }
    }
}

impl CanonicalEncode for ShortcutRound {
    /// The proposer, the proposed items, the turn order, the current end, the number of
    /// responses so far and, only if there is one, the tag `until` and the latest end
    /// (REQ-NFR-006). The rest follows from these.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.proposal.proposer.encode_canonical(out);
        self.proposal.items.encode_canonical(out);
        self.turn_order.encode_canonical(out);
        self.current_end.encode_canonical(out);
        (self.responded as u64).encode_canonical(out);
        if let Some(until) = self.proposal.until {
            out.extend_from_slice(b"until");
            until.encode_canonical(out);
        }
    }
}

impl ShortcutRound {
    /// Opens the round. `turn_order` lists every player in turn order starting from the
    /// active player.
    ///
    /// # Errors
    /// [`ShortcutError::DuplicatePlayer`], [`ShortcutError::TooFewPlayers`] (fewer than two),
    /// [`ShortcutError::ProposerNotInTurnOrder`], checked in that order.
    pub fn new(
        proposal: ShortcutProposal,
        turn_order: Vec<PlayerId>,
    ) -> Result<ShortcutRound, ShortcutError> {
        let mut sorted = turn_order.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err(ShortcutError::DuplicatePlayer);
        }
        if turn_order.len() < 2 {
            return Err(ShortcutError::TooFewPlayers);
        }
        let seat = turn_order
            .iter()
            .position(|&p| p == proposal.proposer)
            .ok_or(ShortcutError::ProposerNotInTurnOrder)?;
        // CR 733.2b: each other player, in turn order starting after the proposer.
        let responders: Vec<PlayerId> = turn_order
            .iter()
            .cycle()
            .skip(seat + 1)
            .take(turn_order.len() - 1)
            .copied()
            .collect();
        let current_end = proposal.total_len();
        Ok(ShortcutRound {
            proposal,
            turn_order,
            responders,
            responded: 0,
            current_end,
        })
    }

    /// The proposal under discussion.
    #[must_use]
    pub fn proposal(&self) -> &ShortcutProposal {
        &self.proposal
    }

    /// The turn order as given.
    #[must_use]
    pub fn turn_order(&self) -> &[PlayerId] {
        &self.turn_order
    }

    /// The current ending point (starts at `total_len()`; lowered by each shortening).
    #[must_use]
    pub fn current_end(&self) -> u64 {
        self.current_end
    }

    /// The next player to respond, or `None` once every other player has responded
    /// (CR 733.2b).
    #[must_use]
    pub fn next_responder(&self) -> Option<PlayerId> {
        self.responders.get(self.responded).copied()
    }

    /// Whether every other player has responded.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.responded >= self.responders.len()
    }

    /// The agreed outcome, once the round is finished (CR 733.2c).
    #[must_use]
    pub fn outcome(&self) -> Option<ShortcutOutcome> {
        if self.is_finished() {
            Some(self.make_outcome())
        } else {
            None
        }
    }

    /// Records `player`'s response (CR 733.2b). A shortening names a place before the current
    /// ending point, which becomes the new ending point.
    ///
    /// # Errors
    /// [`ShortcutError::RoundFinished`], [`ShortcutError::OutOfTurn`],
    /// [`ShortcutError::ShortenNotEarlier`], [`ShortcutError::WrongPlayer`]; the round is unchanged on error.
    pub fn respond(
        &mut self,
        player: PlayerId,
        response: ShortcutResponse,
    ) -> Result<RoundStatus, ShortcutError> {
        let expected = self.next_responder().ok_or(ShortcutError::RoundFinished)?;
        if player != expected {
            return Err(ShortcutError::OutOfTurn);
        }
        if let ShortcutResponse::Shorten { at_index } = response {
            if at_index >= self.current_end {
                return Err(ShortcutError::ShortenNotEarlier {
                    at_index,
                    current_end: self.current_end,
                });
            }
            // CR 733.2b: the responder names their own different choice.
            if self
                .proposal
                .step_at(at_index)
                .is_none_or(|s| s.player != player)
            {
                return Err(ShortcutError::WrongPlayer);
            }
            // CR 733.2b: this place becomes the new ending point.
            self.current_end = at_index;
        }
        self.responded += 1;
        Ok(match self.next_responder() {
            Some(next_responder) => RoundStatus::Pending { next_responder },
            // CR 733.2c: once the last player has responded, the shortcut is taken.
            None => RoundStatus::Agreed(self.make_outcome()),
        })
    }

    /// The outcome at the current ending point.
    fn make_outcome(&self) -> ShortcutOutcome {
        let end_index = self.current_end;
        // CR 733.2c: if shortened, the player who now has priority must choose differently.
        let must_differ = self.proposal.step_at(end_index).map(|proposed| MustDiffer {
            player: proposed.player,
            index: end_index,
            proposed,
        });
        ShortcutOutcome {
            end_index,
            shortened: must_differ.is_some(),
            must_differ,
        }
    }
}

/// Walks the agreed steps of a shortcut, `0..end_index`, without expanding the sequence
/// (CR 733.2c). Engine decision (docs/DECISIONS.md "#78 FP-076 — Shortcut interruption"):
/// the host calls [`ShortcutCursor::interrupt`] at the first point that needs a choice the
/// proposal does not contain, or when the game ends, and the shortcut stops there.
#[derive(Clone, Debug)]
pub struct ShortcutCursor<'a> {
    /// The proposal walked.
    proposal: &'a ShortcutProposal,
    /// The next index.
    position: u64,
    /// The exclusive end.
    end: u64,
}

impl<'a> ShortcutCursor<'a> {
    /// A cursor over the steps `0..outcome.end_index` of `proposal`.
    #[must_use]
    pub fn new(proposal: &'a ShortcutProposal, outcome: &ShortcutOutcome) -> ShortcutCursor<'a> {
        ShortcutCursor {
            proposal,
            position: 0,
            end: outcome.end_index.min(proposal.total_len()),
        }
    }

    /// The next agreed step, or `None` at the ending point or after an interruption.
    pub fn next_step(&mut self) -> Option<ShortcutStep> {
        if self.position >= self.end {
            return None;
        }
        let step = self.proposal.step_at(self.position)?;
        self.position += 1;
        Some(step)
    }

    /// The number of steps yielded so far.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Stops the shortcut at the current position and returns it; `next_step` then yields
    /// `None`.
    pub fn interrupt(&mut self) -> u64 {
        self.end = self.position;
        self.position
    }
}

/// The player who must make a different game choice in a fragmented loop (CR 733.3): the
/// active player if involved, otherwise the first involved player in turn order, scanning
/// from the active player and wrapping (docs/DECISIONS.md "#78 FP-076 — Fragmented-loop
/// chooser"). `turn_order` lists the players in turn order.
///
/// # Errors
/// [`ShortcutError::ActiveNotInTurnOrder`]; [`ShortcutError::NoInvolvedPlayer`] if
/// `involved` is empty or none of them is in `turn_order`.
pub fn fragmented_loop_chooser(
    turn_order: &[PlayerId],
    active: PlayerId,
    involved: &[PlayerId],
) -> Result<PlayerId, ShortcutError> {
    let seat = turn_order
        .iter()
        .position(|&p| p == active)
        .ok_or(ShortcutError::ActiveNotInTurnOrder)?;
    // CR 733.3: the active player, or the first player in turn order who is involved.
    turn_order
        .iter()
        .cycle()
        .skip(seat)
        .take(turn_order.len())
        .find(|p| involved.contains(p))
        .copied()
        .ok_or(ShortcutError::NoInvolvedPlayer)
}

/// Checks that `actual` is a different game choice by the same player as `previous`
/// (CR 733.2c after a shortening, CR 733.3 for the fragmented-loop chooser).
///
/// # Errors
/// [`ShortcutError::WrongPlayer`]; [`ShortcutError::SameChoiceAsProposed`].
pub fn check_different_choice(
    previous: &ShortcutStep,
    actual: &ShortcutStep,
) -> Result<(), ShortcutError> {
    if actual.player != previous.player {
        Err(ShortcutError::WrongPlayer)
    } else if actual.choice == previous.choice {
        Err(ShortcutError::SameChoiceAsProposed)
    } else {
        Ok(())
    }
}

/// A per-key amount (counters, life, tokens and similar values) under stable names, in an
/// ordered container (R3).
pub type StateDelta = BTreeMap<String, i64>;

/// Fast-forwards a loop in closed form (REQ-LOOP-001 item 4, CR 733.1b): `start[k] + n *
/// per_iteration[k]` for every key of either map (a missing key counts as 0; every key of
/// either map is present in the result, even when its value is 0). Computed in `i128`.
///
/// # Errors
/// [`ShortcutError::Overflow`] naming the first key, in ascending order, whose result does not
/// fit in an `i64`.
pub fn fast_forward_linear(
    start: &StateDelta,
    per_iteration: &StateDelta,
    n: u64,
) -> Result<StateDelta, ShortcutError> {
    let mut keys: Vec<&String> = start.keys().chain(per_iteration.keys()).collect();
    keys.sort_unstable();
    keys.dedup();
    let n = i128::from(n);
    let mut out = StateDelta::new();
    for key in keys {
        let base = i128::from(start.get(key).copied().unwrap_or(0));
        let delta = i128::from(per_iteration.get(key).copied().unwrap_or(0));
        let value = delta
            .checked_mul(n)
            .and_then(|v| v.checked_add(base))
            .and_then(|v| i64::try_from(v).ok())
            .ok_or_else(|| ShortcutError::Overflow { key: key.clone() })?;
        out.insert(key.clone(), value);
    }
    Ok(out)
}

/// An error of [`fast_forward_iterative`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FastForwardError<E> {
    /// More iterations were asked for than the step limit allows; no step was run.
    StepLimitExceeded {
        /// The iterations asked for.
        needed: u64,
        /// The step limit.
        limit: u64,
    },
    /// A step failed.
    Step(E),
}

impl<E: fmt::Display> fmt::Display for FastForwardError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FastForwardError::StepLimitExceeded { needed, limit } => write!(
                f,
                "fast-forwarding needs {needed} iterations, above the step limit {limit}"
            ),
            FastForwardError::Step(e) => write!(f, "fast-forward step failed: {e}"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for FastForwardError<E> {}

/// Fast-forwards a loop by iterating `step` `n` times (REQ-LOOP-001 item 4, CR 733.1b). The
/// SRS "time limit" is the deterministic step count `step_limit` (no clock, R3).
///
/// # Errors
/// [`FastForwardError::StepLimitExceeded`] if `n > step_limit`, before running any step;
/// [`FastForwardError::Step`] with the first step error.
pub fn fast_forward_iterative<S, E>(
    state: S,
    n: u64,
    step_limit: u64,
    mut step: impl FnMut(&S) -> Result<S, E>,
) -> Result<S, FastForwardError<E>> {
    if n > step_limit {
        return Err(FastForwardError::StepLimitExceeded {
            needed: n,
            limit: step_limit,
        });
    }
    let mut state = state;
    for _ in 0..n {
        state = step(&state).map_err(FastForwardError::Step)?;
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    //! Unit tests of the shortcut protocol (REQ-LOOP-001 items 4 and 6, REQ-NET-003;
    //! CR 733.1b, 733.1c, 733.2a, 733.2b, 733.2c, 733.3).

    use super::*;
    use fineprint_base::encode::encode_to_vec;

    fn p(n: u64) -> PlayerId {
        PlayerId::new(n)
    }

    fn st(player: u64, choice: &str) -> ShortcutStep {
        ShortcutStep {
            player: p(player),
            choice: choice.to_owned(),
        }
    }

    fn step(player: u64, choice: &str) -> ShortcutItem {
        ShortcutItem::Step(st(player, choice))
    }

    fn rep(count: u64, body: Vec<ShortcutItem>) -> ShortcutItem {
        ShortcutItem::Repeat { count, body }
    }

    fn cond() -> ShortcutItem {
        ShortcutItem::Conditional {
            description: "if.drawn.then.act".to_owned(),
        }
    }

    fn propose(items: Vec<ShortcutItem>) -> ShortcutProposal {
        propose_shortcut(p(1), items, None).expect("valid proposal")
    }

    fn expand(proposal: &ShortcutProposal) -> Vec<ShortcutStep> {
        (0..proposal.total_len())
            .map(|i| proposal.step_at(i).expect("in range"))
            .collect()
    }

    /// A proposal of `len` alternating steps of players 1 and 2.
    fn alternating(len: u64) -> ShortcutProposal {
        propose(vec![rep(len / 2, vec![step(1, "act.a"), step(2, "pass")])])
    }

    fn nest(depth: usize) -> Vec<ShortcutItem> {
        let mut items = vec![step(1, "act.a")];
        for _ in 0..depth {
            items = vec![rep(2, items)];
        }
        items
    }

    // ---- Proposal (REQ-LOOP-001 item 4, CR 733.2a) ----

    #[test]
    fn plain_sequence_req_loop_001_cr_733_2a() {
        let pr = propose(vec![step(1, "act.a"), step(2, "pass"), step(1, "pass")]);
        assert_eq!(pr.proposer(), p(1));
        assert_eq!(pr.total_len(), 3);
        assert_eq!(
            expand(&pr),
            vec![st(1, "act.a"), st(2, "pass"), st(1, "pass")]
        );
        assert_eq!(pr.step_at(3), None);
        assert_eq!(pr.step_at(u64::MAX), None);
        assert_eq!(pr.items().len(), 3);
    }

    #[test]
    fn repeat_and_boundaries_req_loop_001_cr_733_2a() {
        let pr = propose(vec![
            step(2, "pre"),
            rep(3, vec![step(1, "a"), step(2, "b")]),
            step(1, "post"),
        ]);
        assert_eq!(pr.total_len(), 8);
        let names: Vec<String> = expand(&pr).into_iter().map(|s| s.choice).collect();
        assert_eq!(names, ["pre", "a", "b", "a", "b", "a", "b", "post"]);
        assert_eq!(pr.step_at(1), Some(st(1, "a")));
        assert_eq!(pr.step_at(6), Some(st(2, "b")));
        assert_eq!(pr.step_at(7), Some(st(1, "post")));
    }

    #[test]
    fn nested_and_multiple_loops_req_loop_001_cr_733_2a() {
        // Multiple loops, nested loops and a zero-count loop (decision (f)).
        let pr = propose(vec![
            rep(2, vec![step(1, "x"), rep(2, vec![step(2, "y")])]),
            rep(0, vec![step(1, "never")]),
            rep(2, vec![step(1, "z")]),
        ]);
        assert_eq!(pr.total_len(), 8);
        let names: Vec<String> = expand(&pr).into_iter().map(|s| s.choice).collect();
        assert_eq!(names, ["x", "y", "y", "x", "y", "y", "z", "z"]);
    }

    #[test]
    fn multi_turn_length_sequence_req_loop_001_cr_733_2a() {
        // A sequence spanning several turns: each turn passes through many priority points.
        let turn = vec![
            step(1, "pass.upkeep"),
            step(2, "pass.upkeep"),
            step(1, "pass.draw"),
            step(2, "pass.draw"),
            step(1, "act.main"),
            step(2, "pass.main"),
        ];
        let pr = propose(vec![rep(5, turn.clone())]);
        assert_eq!(pr.total_len(), 30);
        for (i, s) in expand(&pr).into_iter().enumerate() {
            let ShortcutItem::Step(expected) = &turn[i % 6] else {
                unreachable!()
            };
            assert_eq!(&s, expected);
        }
    }

    #[test]
    fn huge_repeat_is_queryable_req_loop_001_cr_733_2a() {
        let pr = propose(vec![
            step(2, "start"),
            rep(
                1_000_000_000_000_000,
                vec![step(1, "a"), step(2, "b"), step(1, "c")],
            ),
        ]);
        assert_eq!(pr.total_len(), 3_000_000_000_000_001);
        assert_eq!(pr.step_at(0), Some(st(2, "start")));
        assert_eq!(pr.step_at(3_000_000_000_000_000), Some(st(1, "c")));
        assert_eq!(pr.step_at(2_999_999_999_999_998), Some(st(1, "a")));
        assert_eq!(pr.step_at(3_000_000_000_000_001), None);
        // Nested 10^5 x 10^5 x 10^5 = 10^15.
        let pr = propose(vec![rep(
            100_000,
            vec![rep(100_000, vec![rep(100_000, vec![step(1, "n")])])],
        )]);
        assert_eq!(pr.total_len(), 1_000_000_000_000_000);
        assert_eq!(pr.step_at(999_999_999_999_999), Some(st(1, "n")));
    }

    #[test]
    fn conditional_rejected_req_loop_001_cr_733_2a() {
        assert_eq!(
            propose_shortcut(p(1), vec![step(1, "a"), cond()], None),
            Err(ShortcutError::ConditionalAction)
        );
        assert_eq!(
            propose_shortcut(
                p(1),
                vec![rep(3, vec![step(1, "a"), rep(2, vec![cond()])])],
                None
            ),
            Err(ShortcutError::ConditionalAction)
        );
        // Even inside a zero-count loop.
        assert_eq!(
            propose_shortcut(p(1), vec![step(1, "a"), rep(0, vec![cond()])], None),
            Err(ShortcutError::ConditionalAction)
        );
    }

    #[test]
    fn empty_sequence_req_loop_001_cr_733_2a() {
        assert_eq!(
            propose_shortcut(p(1), vec![], None),
            Err(ShortcutError::EmptySequence)
        );
        assert_eq!(
            propose_shortcut(p(1), vec![rep(0, vec![step(1, "a")]), rep(5, vec![])], None),
            Err(ShortcutError::EmptySequence)
        );
    }

    #[test]
    fn length_overflow_req_loop_001_cr_733_2a() {
        assert_eq!(
            propose_shortcut(
                p(1),
                vec![rep(u64::MAX, vec![step(1, "a"), step(2, "b")])],
                None
            ),
            Err(ShortcutError::LengthOverflow)
        );
        assert_eq!(
            propose_shortcut(
                p(1),
                vec![rep(u64::MAX, vec![step(1, "a")]), step(1, "b")],
                None
            ),
            Err(ShortcutError::LengthOverflow)
        );
        // u64::MAX steps exactly fit.
        let pr = propose(vec![rep(u64::MAX, vec![step(1, "a")])]);
        assert_eq!(pr.total_len(), u64::MAX);
        assert_eq!(pr.step_at(u64::MAX - 1), Some(st(1, "a")));
        // A huge count over an empty body is zero steps, not an overflow.
        assert_eq!(
            propose_shortcut(p(1), vec![rep(u64::MAX, vec![rep(0, vec![])])], None),
            Err(ShortcutError::EmptySequence)
        );
    }

    #[test]
    fn nesting_depth_cap_req_loop_001_cr_733_2a() {
        let at_cap = propose_shortcut(p(1), nest(MAX_NESTING_DEPTH as usize), None);
        assert!(at_cap.is_err(), "2^64 steps overflow");
        assert_eq!(at_cap, Err(ShortcutError::LengthOverflow));
        // At the cap with count 1 per level: accepted.
        let mut items = vec![step(1, "a")];
        for _ in 0..MAX_NESTING_DEPTH {
            items = vec![rep(1, items)];
        }
        let pr = propose(items);
        assert_eq!(pr.total_len(), 1);
        assert_eq!(pr.step_at(0), Some(st(1, "a")));
        assert_eq!(
            propose_shortcut(p(1), nest(MAX_NESTING_DEPTH as usize + 1), None),
            Err(ShortcutError::NestingTooDeep)
        );
        // A 10_000-deep nest is rejected without overflowing the stack.
        assert_eq!(
            propose_shortcut(p(1), nest(10_000), None),
            Err(ShortcutError::NestingTooDeep)
        );
    }

    // ---- Responses and payload (REQ-NET-003, CR 733.2b) ----

    #[test]
    fn choice_response_conversions_req_net_003_cr_733_2b() {
        assert_eq!(
            ShortcutResponse::try_from(&ChoiceResponse::Accept),
            Ok(ShortcutResponse::Accept)
        );
        assert_eq!(
            ShortcutResponse::try_from(&ChoiceResponse::Shorten { at_index: 7 }),
            Ok(ShortcutResponse::Shorten { at_index: 7 })
        );
        assert_eq!(
            ShortcutResponse::try_from(&ChoiceResponse::TakeMulligan),
            Err(ShortcutError::NotAShortcutResponse)
        );
        assert_eq!(
            ChoiceResponse::from(ShortcutResponse::Accept),
            ChoiceResponse::Accept
        );
        assert_eq!(
            ChoiceResponse::from(ShortcutResponse::Shorten { at_index: u64::MAX }),
            ChoiceResponse::Shorten { at_index: u64::MAX }
        );
    }

    #[test]
    fn payload_req_net_003_cr_733_2b() {
        let pr = propose(vec![step(2, "pre"), rep(2, vec![step(1, "a")])]);
        assert_eq!(
            pr.to_payload(3),
            Ok(ChoicePayload::ShortcutResponse {
                sequence: vec![
                    "PlayerId(2):pre".to_owned(),
                    "PlayerId(1):a".to_owned(),
                    "PlayerId(1):a".to_owned(),
                ],
                until: None,
            })
        );
        assert_eq!(
            pr.to_payload(2),
            Err(ShortcutError::SequenceTooLong { len: 3, limit: 2 })
        );
        let huge = propose(vec![rep(u64::MAX, vec![step(1, "a")])]);
        assert_eq!(
            huge.to_payload(usize::MAX),
            Err(ShortcutError::SequenceTooLong {
                len: u64::MAX,
                limit: usize::MAX
            })
        );
    }

    /// The encoding in the match checkpoint (CR-098): the kind of the item, then every field of it.
    #[test]
    fn req_nfr_006_shortcut_items_are_encoded_in_full() {
        let parts = |put: &dyn Fn(&mut Vec<u8>)| {
            let mut out = Vec::new();
            put(&mut out);
            out
        };
        let body = vec![step(1, "a"), step(2, "b")];
        assert_eq!(
            encode_to_vec(&rep(3, body.clone())),
            parts(&|out| {
                put_variant(out, 1);
                3_u64.encode_canonical(out);
                body.encode_canonical(out);
            })
        );
        assert_eq!(
            encode_to_vec(&cond()),
            parts(&|out| {
                put_variant(out, 2);
                "if.drawn.then.act".to_owned().encode_canonical(out);
            })
        );
        let mut seen = std::collections::BTreeSet::new();
        for item in [
            step(1, "a"),
            step(2, "a"),
            step(1, "b"),
            rep(1, vec![step(1, "a")]),
            rep(2, vec![step(1, "a")]),
            rep(1, vec![step(1, "b")]),
            rep(1, vec![step(1, "a"), step(1, "a")]),
            rep(1, vec![rep(2, vec![step(1, "a")])]),
            cond(),
            ShortcutItem::Conditional {
                description: "if.lost".to_owned(),
            },
        ] {
            assert!(seen.insert(encode_to_vec(&item)), "{item:?}");
            assert_eq!(encode_to_vec(&item), encode_to_vec(&item.clone()));
        }
    }

    // ---- Round (REQ-LOOP-001 item 4, CR 733.2b, CR 733.2c) ----

    #[test]
    fn accept_by_everyone_req_loop_001_cr_733_2c() {
        let pr = alternating(10);
        let mut round = ShortcutRound::new(pr.clone(), vec![p(1), p(2), p(3)]).expect("round");
        assert_eq!(round.next_responder(), Some(p(2)));
        assert_eq!(
            round.respond(p(2), ShortcutResponse::Accept),
            Ok(RoundStatus::Pending {
                next_responder: p(3)
            })
        );
        let RoundStatus::Agreed(outcome) = round
            .respond(p(3), ShortcutResponse::Accept)
            .expect("agreed")
        else {
            panic!("not agreed")
        };
        assert_eq!(outcome.end_index, 10);
        assert!(!outcome.shortened);
        assert_eq!(outcome.must_differ, None);
        assert_eq!(outcome.steps_to_take(), 10);
        assert_eq!(outcome.forbidden_choice(), None);
        assert_eq!(outcome.check_choice(&st(1, "act.a")), Ok(()));
        assert_eq!(outcome.check_choice(&st(3, "anything")), Ok(()));
        assert_eq!(round.next_responder(), None);
        assert!(round.is_finished());
        assert_eq!(round.outcome(), Some(outcome));
        assert_eq!(round.proposal(), &pr);
        assert_eq!(round.turn_order(), &[p(1), p(2), p(3)]);
    }

    fn agree(round: &mut ShortcutRound, responses: &[ShortcutResponse]) -> ShortcutOutcome {
        let mut last = None;
        for r in responses {
            let who = round.next_responder().expect("responder");
            last = Some(round.respond(who, *r).expect("valid"));
        }
        match last {
            Some(RoundStatus::Agreed(o)) => o,
            other => panic!("not agreed: {other:?}"),
        }
    }

    #[test]
    fn shorten_by_first_responder_req_loop_001_cr_733_2b_cr_733_2c() {
        let pr = alternating(10);
        let mut round = ShortcutRound::new(pr.clone(), vec![p(1), p(2), p(3)]).expect("round");
        let o = agree(
            &mut round,
            &[
                ShortcutResponse::Shorten { at_index: 5 },
                ShortcutResponse::Accept,
            ],
        );
        assert_eq!(o.end_index, 5);
        assert!(o.shortened);
        assert_eq!(
            o.must_differ,
            Some(MustDiffer {
                player: p(2),
                index: 5,
                proposed: st(2, "pass"),
            })
        );
        assert_eq!(o.forbidden_choice(), Some(&st(2, "pass")));
        assert_eq!(o.steps_to_take(), 5);
    }

    #[test]
    fn shorten_by_second_and_both_req_loop_001_cr_733_2b() {
        let proposal = propose(
            (0..10)
                .map(|i| {
                    step(
                        match i {
                            3 | 4 => 3,
                            6 => 2,
                            _ => 1,
                        },
                        "pass",
                    )
                })
                .collect(),
        );
        let order = vec![p(1), p(2), p(3)];
        let mut round = ShortcutRound::new(proposal.clone(), order.clone()).expect("round");
        let o = agree(
            &mut round,
            &[
                ShortcutResponse::Accept,
                ShortcutResponse::Shorten { at_index: 4 },
            ],
        );
        assert_eq!(o.end_index, 4);
        assert_eq!(o.must_differ.as_ref().map(|m| m.player), Some(p(3)));

        let mut round = ShortcutRound::new(proposal.clone(), order.clone()).expect("round");
        assert!(
            round
                .respond(p(2), ShortcutResponse::Shorten { at_index: 6 })
                .is_ok()
        );
        assert_eq!(round.current_end(), 6);
        // A second shortening must be earlier than the current end.
        let before = round.clone();
        assert_eq!(
            round.respond(p(3), ShortcutResponse::Shorten { at_index: 6 }),
            Err(ShortcutError::ShortenNotEarlier {
                at_index: 6,
                current_end: 6
            })
        );
        assert_eq!(
            round.respond(p(3), ShortcutResponse::Shorten { at_index: 9 }),
            Err(ShortcutError::ShortenNotEarlier {
                at_index: 9,
                current_end: 6
            })
        );
        assert_eq!(round, before);
        let o = agree(&mut round, &[ShortcutResponse::Shorten { at_index: 3 }]);
        assert_eq!(o.end_index, 3);
        assert_eq!(
            o.must_differ,
            Some(MustDiffer {
                player: p(3),
                index: 3,
                proposed: st(3, "pass")
            })
        );
        // Shortening at the full length is not earlier.
        let mut round = ShortcutRound::new(alternating(10), order).expect("round");
        assert_eq!(
            round.respond(p(2), ShortcutResponse::Shorten { at_index: 10 }),
            Err(ShortcutError::ShortenNotEarlier {
                at_index: 10,
                current_end: 10
            })
        );
        let before = round.clone();
        assert_eq!(
            round.respond(p(2), ShortcutResponse::Shorten { at_index: 0 }),
            Err(ShortcutError::WrongPlayer)
        );
        assert_eq!(round, before);
        // Index zero is legal when the responder owns the first step.
        let mut round =
            ShortcutRound::new(propose(vec![step(2, "act.a")]), vec![p(1), p(2), p(3)]).unwrap();
        let o = agree(
            &mut round,
            &[
                ShortcutResponse::Shorten { at_index: 0 },
                ShortcutResponse::Accept,
            ],
        );
        assert_eq!(o.end_index, 0);
        assert_eq!(o.steps_to_take(), 0);
        assert_eq!(o.must_differ.map(|m| m.proposed), Some(st(2, "act.a")));
    }

    #[test]
    fn responder_order_every_seat_req_loop_001_cr_733_2b() {
        for n in 2..=4u64 {
            let order: Vec<PlayerId> = (1..=n).map(p).collect();
            for seat in 0..n as usize {
                let proposer = order[seat];
                let pr = propose_shortcut(proposer, vec![step(proposer.get(), "a")], None)
                    .expect("proposal");
                let mut round = ShortcutRound::new(pr, order.clone()).expect("round");
                let mut seen = Vec::new();
                while let Some(next) = round.next_responder() {
                    seen.push(next);
                    round
                        .respond(next, ShortcutResponse::Accept)
                        .expect("in turn");
                }
                let expected: Vec<PlayerId> = (1..n as usize)
                    .map(|k| order[(seat + k) % n as usize])
                    .collect();
                assert_eq!(seen, expected, "players {n}, proposer seat {seat}");
            }
        }
    }

    #[test]
    fn invalid_responses_leave_round_unchanged_req_loop_001_cr_733_2b() {
        let mut round = ShortcutRound::new(alternating(4), vec![p(1), p(2), p(3)]).expect("round");
        let before = round.clone();
        assert_eq!(
            round.respond(p(3), ShortcutResponse::Accept),
            Err(ShortcutError::OutOfTurn)
        );
        assert_eq!(
            round.respond(p(1), ShortcutResponse::Accept),
            Err(ShortcutError::OutOfTurn)
        );
        assert_eq!(round, before);
        round.respond(p(2), ShortcutResponse::Accept).expect("ok");
        let before = round.clone();
        // Double response by p2.
        assert_eq!(
            round.respond(p(2), ShortcutResponse::Accept),
            Err(ShortcutError::OutOfTurn)
        );
        assert_eq!(round, before);
        round.respond(p(3), ShortcutResponse::Accept).expect("ok");
        let before = round.clone();
        assert_eq!(
            round.respond(p(2), ShortcutResponse::Accept),
            Err(ShortcutError::RoundFinished)
        );
        assert_eq!(
            round.respond(p(1), ShortcutResponse::Shorten { at_index: 0 }),
            Err(ShortcutError::RoundFinished)
        );
        assert_eq!(round, before);
    }

    #[test]
    fn round_construction_errors_req_loop_001_cr_733_2b() {
        let pr = alternating(2);
        assert_eq!(
            ShortcutRound::new(pr.clone(), vec![p(1)]),
            Err(ShortcutError::TooFewPlayers)
        );
        assert_eq!(
            ShortcutRound::new(pr.clone(), vec![p(1), p(2), p(1)]),
            Err(ShortcutError::DuplicatePlayer)
        );
        assert_eq!(
            ShortcutRound::new(pr.clone(), vec![p(2), p(3)]),
            Err(ShortcutError::ProposerNotInTurnOrder)
        );
        assert!(ShortcutRound::new(pr, vec![p(2), p(1)]).is_ok());
    }

    // ---- Mandatory different choice (REQ-LOOP-001 item 4, CR 733.2c) ----

    #[test]
    fn shortened_shortcut_forces_a_different_choice_req_loop_001_cr_733_2c() {
        let pr = propose(vec![rep(
            4,
            vec![step(1, "act.loop"), step(2, "pass"), step(1, "pass")],
        )]);
        let mut round = ShortcutRound::new(pr, vec![p(1), p(2)]).expect("round");
        let RoundStatus::Agreed(o) = round
            .respond(p(2), ShortcutResponse::Shorten { at_index: 7 })
            .expect("valid")
        else {
            panic!("two players: one response agrees")
        };
        let m = o.must_differ.clone().expect("must differ");
        assert_eq!(m.player, p(2));
        assert_eq!(m.index, 7);
        assert_eq!(m.proposed, st(2, "pass"));
        assert_eq!(
            o.check_choice(&st(2, "pass")),
            Err(ShortcutError::SameChoiceAsProposed)
        );
        assert_eq!(o.check_choice(&st(2, "act.respond")), Ok(()));
        assert_eq!(
            o.check_choice(&st(1, "act.respond")),
            Err(ShortcutError::WrongPlayer)
        );
    }

    // ---- Cursor (CR 733.2c, decision (c)) ----

    #[test]
    fn cursor_yields_agreed_steps_req_loop_001_cr_733_2c() {
        let pr = alternating(10);
        let mut round = ShortcutRound::new(pr.clone(), vec![p(1), p(2)]).expect("round");
        let RoundStatus::Agreed(o) = round
            .respond(p(2), ShortcutResponse::Shorten { at_index: 5 })
            .expect("valid")
        else {
            panic!("agreed")
        };
        let mut cursor = ShortcutCursor::new(&pr, &o);
        let mut got = Vec::new();
        while let Some(s) = cursor.next_step() {
            got.push(s);
        }
        assert_eq!(got, expand(&pr)[..5].to_vec());
        assert_eq!(cursor.position(), 5);
        assert_eq!(cursor.next_step(), None);
    }

    #[test]
    fn cursor_interrupt_req_loop_001_cr_733_2c() {
        let pr = propose(vec![rep(u64::MAX, vec![step(1, "a")])]);
        let o = ShortcutOutcome {
            end_index: u64::MAX,
            shortened: false,
            must_differ: None,
        };
        let mut cursor = ShortcutCursor::new(&pr, &o);
        assert_eq!(cursor.next_step(), Some(st(1, "a")));
        assert_eq!(cursor.next_step(), Some(st(1, "a")));
        assert_eq!(cursor.interrupt(), 2);
        assert_eq!(cursor.next_step(), None);
        assert_eq!(cursor.position(), 2);
        // An end index past the proposal is clamped.
        let small = alternating(2);
        let mut c = ShortcutCursor::new(&small, &o);
        assert!(c.next_step().is_some());
        assert!(c.next_step().is_some());
        assert_eq!(c.next_step(), None);
    }

    // ---- Fragmented loops (REQ-LOOP-001 item 4, CR 733.3) ----

    #[test]
    fn fragmented_chooser_req_loop_001_cr_733_3() {
        let order = [p(1), p(2), p(3), p(4)];
        assert_eq!(
            fragmented_loop_chooser(&order, p(2), &[p(4), p(2)]),
            Ok(p(2))
        );
        assert_eq!(
            fragmented_loop_chooser(&order, p(2), &[p(4), p(3)]),
            Ok(p(3))
        );
        // Wraps around after the last seat.
        assert_eq!(
            fragmented_loop_chooser(&order, p(3), &[p(2), p(1)]),
            Ok(p(1))
        );
        assert_eq!(
            fragmented_loop_chooser(&order, p(3), &[]),
            Err(ShortcutError::NoInvolvedPlayer)
        );
        assert_eq!(
            fragmented_loop_chooser(&order, p(3), &[p(9)]),
            Err(ShortcutError::NoInvolvedPlayer)
        );
        assert_eq!(
            fragmented_loop_chooser(&order, p(9), &[p(1)]),
            Err(ShortcutError::ActiveNotInTurnOrder)
        );
    }

    #[test]
    fn check_different_choice_req_loop_001_cr_733_3() {
        let prev = st(1, "act.a");
        assert_eq!(check_different_choice(&prev, &st(1, "act.b")), Ok(()));
        assert_eq!(
            check_different_choice(&prev, &st(1, "act.a")),
            Err(ShortcutError::SameChoiceAsProposed)
        );
        assert_eq!(
            check_different_choice(&prev, &st(2, "act.b")),
            Err(ShortcutError::WrongPlayer)
        );
    }

    // ---- Fast-forward (REQ-LOOP-001 item 4, CR 733.1b) ----

    fn delta(pairs: &[(&str, i64)]) -> StateDelta {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
    }

    /// Applies `d` to `s` once with checked addition; the first overflowing key in order.
    fn apply_once(s: &StateDelta, d: &StateDelta) -> Result<StateDelta, String> {
        let mut out = s.clone();
        for (k, v) in d {
            let cur = out.get(k).copied().unwrap_or(0);
            let next = cur.checked_add(*v).ok_or_else(|| k.clone())?;
            out.insert(k.clone(), next);
        }
        Ok(out)
    }

    #[test]
    fn linear_results_req_loop_001_cr_733_1b() {
        let start = delta(&[("life.p1", 20), ("counters.x", 3)]);
        let per = delta(&[("life.p1", -1), ("tokens.p2", 1)]);
        assert_eq!(
            fast_forward_linear(&start, &per, 0),
            Ok(delta(&[
                ("counters.x", 3),
                ("life.p1", 20),
                ("tokens.p2", 0)
            ]))
        );
        assert_eq!(
            fast_forward_linear(&start, &per, 1),
            Ok(delta(&[
                ("counters.x", 3),
                ("life.p1", 19),
                ("tokens.p2", 1)
            ]))
        );
        assert_eq!(
            fast_forward_linear(&start, &per, 1_000_000_000_000),
            Ok(delta(&[
                ("counters.x", 3),
                ("life.p1", 20 - 1_000_000_000_000),
                ("tokens.p2", 1_000_000_000_000)
            ]))
        );
        assert_eq!(
            fast_forward_linear(&StateDelta::new(), &StateDelta::new(), u64::MAX),
            Ok(StateDelta::new())
        );
        // Extreme but representable.
        assert_eq!(
            fast_forward_linear(&delta(&[("k", i64::MIN)]), &delta(&[("k", 1)]), u64::MAX),
            Ok(delta(&[("k", i64::MAX)]))
        );
    }

    #[test]
    fn linear_overflow_req_loop_001_cr_733_1b() {
        let start = delta(&[("a", 0), ("b", i64::MAX), ("c", i64::MIN)]);
        let per = delta(&[("b", 1), ("c", -1)]);
        assert_eq!(
            fast_forward_linear(&start, &per, 1),
            Err(ShortcutError::Overflow {
                key: "b".to_owned()
            })
        );
        assert_eq!(
            fast_forward_linear(&delta(&[("z", 0)]), &delta(&[("z", i64::MIN)]), u64::MAX),
            Err(ShortcutError::Overflow {
                key: "z".to_owned()
            })
        );
        assert_eq!(
            fast_forward_linear(&start, &delta(&[("c", -1)]), 1),
            Err(ShortcutError::Overflow {
                key: "c".to_owned()
            })
        );
    }

    #[test]
    fn iterative_equals_linear_req_loop_001_cr_733_1b() {
        let start = delta(&[("life.p1", 20), ("counters.x", 3)]);
        let per = delta(&[("life.p1", -3), ("tokens.p2", 2), ("counters.x", 0)]);
        for n in 0..300u64 {
            let linear = fast_forward_linear(&start, &per, n).expect("fits");
            let iter =
                fast_forward_iterative(start.clone(), n, 300, |s| apply_once(s, &per)).expect("ok");
            // The iterative run only adds keys that the delta touches; compare on the union.
            let mut iter_full = iter;
            for k in start.keys().chain(per.keys()) {
                iter_full.entry(k.clone()).or_insert(0);
            }
            assert_eq!(linear, iter_full, "n = {n}");
        }
    }

    #[test]
    fn step_limit_runs_no_step_req_loop_001_cr_733_1b() {
        let mut calls = 0u32;
        let r = fast_forward_iterative(0i64, 11, 10, |s| {
            calls += 1;
            Ok::<i64, String>(s + 1)
        });
        assert_eq!(
            r,
            Err(FastForwardError::StepLimitExceeded {
                needed: 11,
                limit: 10
            })
        );
        assert_eq!(calls, 0);
        assert_eq!(
            fast_forward_iterative(0i64, 10, 10, |s| Ok::<i64, String>(s + 1)),
            Ok(10)
        );
    }

    #[test]
    fn step_error_propagates_req_loop_001_cr_733_1b() {
        let mut calls = 0u32;
        let r = fast_forward_iterative(0i64, 100, 100, |s| {
            calls += 1;
            if *s == 4 {
                Err("stuck".to_owned())
            } else {
                Ok(s + 1)
            }
        });
        assert_eq!(r, Err(FastForwardError::Step("stuck".to_owned())));
        assert_eq!(calls, 5);
        let e: Box<dyn std::error::Error> = Box::new(FastForwardError::<ShortcutError>::Step(
            ShortcutError::EmptySequence,
        ));
        assert!(e.to_string().contains("step failed"));
        assert!(
            FastForwardError::<String>::StepLimitExceeded {
                needed: 2,
                limit: 1
            }
            .to_string()
            .contains("step limit")
        );
    }

    /// A tiny deterministic LCG (no new dependency).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 11
        }

        fn signed(&mut self) -> i64 {
            // Mix small and extreme values.
            let raw = self.next();
            match raw % 4 {
                0 => (raw as i64 % 100) - 50,
                1 => (self.next() << 11) as i64,
                2 => i64::MAX - (raw % 50) as i64,
                _ => i64::MIN + (raw % 50) as i64,
            }
        }
    }

    #[test]
    fn property_closed_form_equals_step_by_step_req_loop_001_cr_733_1b() {
        let mut rng = Lcg(0x005e_ed0f_0076);
        for case in 0..2_000u32 {
            let key = "k".to_owned();
            let start = delta(&[("k", rng.signed())]);
            let d = if rng.next().is_multiple_of(3) {
                (rng.next() % 7) as i64 - 3
            } else {
                rng.signed()
            };
            let per = delta(&[("k", d)]);
            let n = rng.next() % 200;
            let linear = fast_forward_linear(&start, &per, n);
            let stepwise = fast_forward_iterative(start.clone(), n, 200, |s| apply_once(s, &per));
            match (linear, stepwise) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "case {case}"),
                (Err(ShortcutError::Overflow { key: k1 }), Err(FastForwardError::Step(k2))) => {
                    assert_eq!(k1, key);
                    assert_eq!(k2, key);
                }
                (a, b) => panic!("case {case}: closed form {a:?} vs step by step {b:?}"),
            }
        }
        // Multi-key: results agree whenever neither overflows; overflow agrees in occurrence.
        for case in 0..1_000u32 {
            let start = delta(&[("a", rng.signed()), ("b", (rng.next() % 1000) as i64)]);
            let per = delta(&[
                ("a", (rng.next() % 11) as i64 - 5),
                ("c", (rng.next() % 11) as i64 - 5),
            ]);
            let n = rng.next() % 300;
            let linear = fast_forward_linear(&start, &per, n);
            let stepwise = fast_forward_iterative(start.clone(), n, 300, |s| apply_once(s, &per))
                .map(|mut s| {
                    for k in start.keys().chain(per.keys()) {
                        s.entry(k.clone()).or_insert(0);
                    }
                    s
                });
            assert_eq!(linear.is_ok(), stepwise.is_ok(), "case {case}");
            if let (Ok(a), Ok(b)) = (linear, stepwise) {
                assert_eq!(a, b, "case {case}");
            }
        }
    }

    // ---- Tournament policy (REQ-LOOP-001 item 6, CR 733.1c) ----

    fn policy() -> TournamentLoopPolicy {
        TournamentLoopPolicy {
            enabled: true,
            ..TournamentLoopPolicy::default()
        }
    }

    #[test]
    fn policy_disabled_or_none_changes_nothing_req_loop_001_cr_733_1c() {
        let items = vec![rep(1_000, vec![rep(1_000, vec![step(1, "a")])])];
        let strict_but_off = TournamentLoopPolicy {
            enabled: false,
            max_expanded_steps: Some(1),
            max_repeat_count: Some(1),
            max_nesting_depth: Some(0),
        };
        let a = propose_shortcut(p(1), items.clone(), None);
        let b = propose_shortcut(p(1), items.clone(), Some(&strict_but_off));
        let c = propose_shortcut(p(1), items, Some(&TournamentLoopPolicy::default()));
        assert!(a.is_ok());
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert!(!TournamentLoopPolicy::default().enabled);
        // The policy is a separate layer: the detector configuration is untouched by it.
        assert_eq!(
            crate::loops::LoopConfig::default().k_max(),
            crate::loops::DEFAULT_K_MAX
        );
    }

    #[test]
    fn policy_expanded_steps_limit_req_loop_001_cr_733_1c() {
        let pol = TournamentLoopPolicy {
            max_expanded_steps: Some(6),
            ..policy()
        };
        assert!(
            propose_shortcut(
                p(1),
                vec![rep(3, vec![step(1, "a"), step(2, "b")])],
                Some(&pol)
            )
            .is_ok()
        );
        assert_eq!(
            propose_shortcut(
                p(1),
                vec![rep(3, vec![step(1, "a"), step(2, "b")]), step(1, "c")],
                Some(&pol)
            ),
            Err(ShortcutError::PolicyViolation(
                PolicyViolation::ExpandedStepsExceeded { len: 7, max: 6 }
            ))
        );
    }

    #[test]
    fn policy_repeat_count_limit_req_loop_001_cr_733_1c() {
        let pol = TournamentLoopPolicy {
            max_repeat_count: Some(5),
            ..policy()
        };
        assert!(
            propose_shortcut(
                p(1),
                vec![rep(5, vec![rep(2, vec![step(1, "a")])])],
                Some(&pol)
            )
            .is_ok()
        );
        assert_eq!(
            propose_shortcut(
                p(1),
                vec![rep(2, vec![rep(6, vec![step(1, "a")])])],
                Some(&pol)
            ),
            Err(ShortcutError::PolicyViolation(
                PolicyViolation::RepeatCountExceeded { count: 6, max: 5 }
            ))
        );
        // No Repeat at all: nothing to check.
        assert!(propose_shortcut(p(1), vec![step(1, "a")], Some(&pol)).is_ok());
    }

    #[test]
    fn policy_nesting_limit_req_loop_001_cr_733_1c() {
        let pol = TournamentLoopPolicy {
            max_nesting_depth: Some(2),
            ..policy()
        };
        let mut two = vec![step(1, "a")];
        for _ in 0..2 {
            two = vec![rep(1, two)];
        }
        assert!(propose_shortcut(p(1), two.clone(), Some(&pol)).is_ok());
        assert_eq!(
            propose_shortcut(p(1), vec![rep(1, two)], Some(&pol)),
            Err(ShortcutError::PolicyViolation(
                PolicyViolation::NestingTooDeep { depth: 3, max: 2 }
            ))
        );
        // A policy cap below the engine cap reports the policy violation, even for a deep nest.
        assert_eq!(
            propose_shortcut(p(1), nest(10_000), Some(&pol)),
            Err(ShortcutError::PolicyViolation(
                PolicyViolation::NestingTooDeep {
                    depth: 10_000,
                    max: 2
                }
            ))
        );
        // A policy cap above the engine cap does not lift it.
        let loose = TournamentLoopPolicy {
            max_nesting_depth: Some(u32::MAX),
            ..policy()
        };
        assert_eq!(
            propose_shortcut(p(1), nest(MAX_NESTING_DEPTH as usize + 1), Some(&loose)),
            Err(ShortcutError::NestingTooDeep)
        );
    }

    // ---- Hygiene and determinism ----

    #[test]
    fn errors_display_req_loop_001() {
        let all = [
            ShortcutError::ConditionalAction,
            ShortcutError::EmptySequence,
            ShortcutError::LengthOverflow,
            ShortcutError::NestingTooDeep,
            ShortcutError::PolicyViolation(PolicyViolation::ExpandedStepsExceeded {
                len: 2,
                max: 1,
            }),
            ShortcutError::PolicyViolation(PolicyViolation::RepeatCountExceeded {
                count: 2,
                max: 1,
            }),
            ShortcutError::PolicyViolation(PolicyViolation::NestingTooDeep { depth: 2, max: 1 }),
            ShortcutError::NotAShortcutResponse,
            ShortcutError::SequenceTooLong { len: 2, limit: 1 },
            ShortcutError::ProposerNotInTurnOrder,
            ShortcutError::DuplicatePlayer,
            ShortcutError::TooFewPlayers,
            ShortcutError::OutOfTurn,
            ShortcutError::RoundFinished,
            ShortcutError::ShortenNotEarlier {
                at_index: 2,
                current_end: 1,
            },
            ShortcutError::WrongPlayer,
            ShortcutError::SameChoiceAsProposed,
            ShortcutError::NoInvolvedPlayer,
            ShortcutError::ActiveNotInTurnOrder,
            ShortcutError::Overflow {
                key: "k".to_owned(),
            },
        ];
        let texts: std::collections::BTreeSet<String> = all
            .iter()
            .map(|e| {
                let boxed: &dyn std::error::Error = e;
                boxed.to_string()
            })
            .collect();
        assert_eq!(texts.len(), all.len());
        assert!(texts.iter().all(|t| !t.is_empty()));
    }

    #[test]
    fn determinism_req_loop_001_req_net_003() {
        let run = || {
            let pr = propose(vec![
                step(2, "pre"),
                rep(7, vec![step(3, "a"), rep(3, vec![step(2, "b")])]),
            ]);
            let mut round = ShortcutRound::new(pr.clone(), vec![p(2), p(1), p(3)]).expect("round");
            // CR 733.2b: the first responder owns the nested endpoint.
            assert_eq!(round.next_responder(), pr.step_at(17).map(|s| s.player));
            let o = agree(
                &mut round,
                &[
                    ShortcutResponse::Shorten { at_index: 17 },
                    ShortcutResponse::Accept,
                ],
            );
            let payload = pr.to_payload(100).expect("payload");
            let ff = fast_forward_linear(&delta(&[("x", 5)]), &delta(&[("x", -2), ("y", 3)]), 9);
            (pr, o, payload, ff)
        };
        let first = run();
        for _ in 0..5 {
            assert_eq!(run(), first);
        }
    }
}
