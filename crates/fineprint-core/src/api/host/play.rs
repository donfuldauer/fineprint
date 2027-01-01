// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Match-local action bookkeeping and the priority action adapter.
mod colored_mana;
mod land_mana;
use crate::choice::Decided;
pub(super) use land_mana::{Made, OwnOutput, Recipient, with_paid_x};
use std::collections::{BTreeMap, BTreeSet};

use super::payments::CostFault;
use super::*;
use crate::actions::{
    AbilityCandidate, ActionHost, CastCandidate, LandCandidate, SpecialCandidate, TimingContext,
    TurnFaceUpCandidate,
};
use crate::casting::{
    self, ActivateOutcome, ActivateState, AnnounceOutcome, CastKind, CastRequest, PayOutcome,
    PayState,
};
use crate::layers::{CostStages, RuleEntry, RuleSet};
use crate::mana::{ManaPool, ManaType, ManaUnit};
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::PendingTrigger;
use crate::txn::Transactions;
use fineprint_dsl::ability::{
    AbilityAST, ActivatedAbilityAST, CostAST, RuleKind, RuleModification, StaticEffect,
    TargetSlotAST, TriggeredAbilityAST,
};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::expr::{ObjectSelectorAST, PredicateAST, ReferenceAST, Zone};
use fineprint_dsl::mana::ManaCostDSL;

// CR-128. The zone is always the battlefield. Reuse the LKI encoding
// for the fully evaluated characteristics, including their text trees.
fn encode_entrant(view: &crate::interp::ObjectView, out: &mut Vec<u8>) {
    view.id.encode_canonical(out);
    view.owner.encode_canonical(out);
    view.controller.encode_canonical(out);
    crate::memory::encode_characteristics(&view.characteristics, out);
    view.mana_value.encode_canonical(out);
    view.power.encode_canonical(out);
    view.toughness.encode_canonical(out);
    view.loyalty.encode_canonical(out);
    view.defense.encode_canonical(out);
    view.timestamp.encode_canonical(out);
    view.zone_position.encode_canonical(out);
    view.is_token.encode_canonical(out);
    view.face_down.encode_canonical(out);
    view.tapped.encode_canonical(out);
    view.attacking.encode_canonical(out);
    view.blocking.encode_canonical(out);
    view.entered_this_turn.encode_canonical(out);
    view.was_cast.encode_canonical(out);
    view.keywords.encode_canonical(out);
    view.designations.encode_canonical(out);
    view.counters.encode_canonical(out);
}

/// The most mana that one activation of a mana ability adds. Definitions are untrusted.
pub(super) const MAX_MANA_UNITS: usize = 4096;
/// The use keys of resolved permissions for one cast in all. They last past the turn.
pub(super) const ONE_CAST_IN_ALL: &str = "turn.accepted.cast.resolved.";

/// Why the live host can't run an activated ability as a mana ability
/// ([`World::fixed_production`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::api) enum NoMana<'a> {
    /// It isn't declared as one.
    NotMana,
    Loyalty,
    /// The cost item that can't be paid, or `None` if only their order or number is the problem.
    Cost(Option<&'a CostAST>),
    Target,
    Mode,
    /// It functions where no mana ability is offered.
    Zone,
    /// The instruction that is the problem, if there is one, and what is wrong.
    Output(Option<&'a fineprint_dsl::effect::Instruction>, &'static str),
}

impl NoMana<'_> {
    /// The reason in words, for the support report (REQ-ING-008).
    pub(super) fn describe(self) -> String {
        use fineprint_dsl::effect::Instruction;
        let what = match self {
            NoMana::NotMana => "is not declared".into(),
            NoMana::Loyalty => "can't be a loyalty ability".into(),
            NoMana::Cost(Some(cost)) => format!("can't have the cost {}", cost.name()),
            NoMana::Cost(None) => "can't have this combination of costs".into(),
            NoMana::Target => "can't have a target".into(),
            NoMana::Mode => "can't have a mode".into(),
            NoMana::Zone => "can't function in this zone".into(),
            NoMana::Output(None, why) => format!("can't run: its output {why}"),
            NoMana::Output(Some(Instruction::NativeEffect(n)), why) => {
                let key = n.registry_key();
                format!("can't run: its output NATIVE_EFFECT {key} {why}")
            }
            NoMana::Output(Some(i), why) => format!("can't run: its output {} {why}", i.name()),
        };
        format!("a mana ability {what}")
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Intervention {
    pub(crate) movement: Option<crate::sandbox::SandboxCommand>,
    pub(crate) settle: bool,
    pub(crate) answers: Vec<ChoiceResponse>,
    /// Who decided the first of these, those that were given in the match of which this is a
    /// determinized fork.
    pub(crate) given: Vec<Decided>,
    /// In a determinized fork, whether the edit was made in the match (REQ-API-004).
    pub(crate) of_match: bool,
}

impl Intervention {
    fn encode_command(&self, out: &mut Vec<u8>) {
        self.movement.is_some().encode_canonical(out);
        if let Some(command) = &self.movement {
            crate::layers::put_typed(out, command);
        }
        self.settle.encode_canonical(out);
    }
}

/// CR-098, REQ-NFR-006. What leads from the recorded world to the question it waits for: the
/// recorded world is the one before the unfinished action, so nothing else tells two of them
/// apart. Part of the match checkpoint, never of the state hash or a save.
#[derive(Clone, Debug, Default)]
pub(in crate::api) struct OpenAction {
    /// The answers since the last ordinary decision, with the one that opened the action.
    pub(super) answers: Vec<ChoiceResponse>,
    /// Who left the game at a later question, counted from that decision.
    pub(super) departures: Vec<(u64, PlayerId)>,
    /// The sandbox edits that have not settled, in the order they were made. The last one asks
    /// the question, and then the answers they interrupted are given again.
    pub(super) edits: Vec<Intervention>,
}

impl OpenAction {
    fn is_empty(&self) -> bool {
        self.answers.is_empty() && self.departures.is_empty() && self.edits.is_empty()
    }

    /// Writes nothing at an ordinary decision.
    pub(in crate::api) fn encode(&self, out: &mut Vec<u8>) {
        if self.is_empty() {
            return;
        }
        out.extend_from_slice(b"open-action");
        self.answers.encode_canonical(out);
        self.departures.encode_canonical(out);
        (self.edits.len() as u64).encode_canonical(out);
        for edit in &self.edits {
            edit.encode_command(out);
            edit.answers.encode_canonical(out);
        }
    }
}

/// REQ-API-004. Whether a fork for `viewers` tells an answer of the match: only if every one of
/// them decided it.
fn tells(viewers: &BTreeSet<PlayerId>, answer: Decided) -> bool {
    viewers.iter().all(|&v| v == answer.decider)
}

impl OpenAction {
    /// As [`OpenAction::encode`], but only with what every viewer knows. An answer given in the
    /// match is told only if every viewer gave it, for themselves or for a player whom they
    /// controlled then (CR 724.5). Of the others only their number is told, for each player whom
    /// the questions named, as the events do. That holds for an open question too: its answer can
    /// be in no view and no event before the action ends. An edit made in the match isn't
    /// mentioned, and the answers behind it count like any other.
    /// `decided` has who decided each of the answers, if it was given in the match.
    fn encode_sample(
        &self,
        viewers: &BTreeSet<PlayerId>,
        decided: &[Option<Decided>],
        out: &mut Vec<u8>,
    ) {
        let waiting = self.edits.iter().flat_map(|edit| {
            let given = edit.given.iter().copied().map(Some);
            edit.answers
                .iter()
                .zip(given.chain(std::iter::repeat(None)))
        });
        let answers = self.answers.iter().zip(decided.iter().copied());
        let mut others = BTreeMap::<PlayerId, u64>::new();
        let mut told = Vec::new();
        for (answer, decided) in waiting.chain(answers) {
            match decided {
                Some(d) if !tells(viewers, d) => {
                    let count = others.entry(d.chooser).or_default();
                    *count = count.saturating_add(1);
                }
                _ => told.push(answer.clone()),
            }
        }
        out.extend_from_slice(b"open-action-sample");
        others.encode_canonical(out);
        told.encode_canonical(out);
        self.departures.encode_canonical(out);
        let own = || self.edits.iter().filter(|edit| !edit.of_match);
        (own().count() as u64).encode_canonical(out);
        for edit in own() {
            edit.encode_command(out);
            (edit.answers.len() as u64).encode_canonical(out);
        }
    }
}

/// What the world of an unfinished resolution holds at the question it asks.
#[derive(Clone, Debug)]
pub(in crate::api) struct Unfinished {
    /// The question. A cell written before it, for example by a trial, doesn't belong to it.
    pub(super) request: crate::choice::PendingChoiceRequest,
    pub(super) memories: MemoryTable,
    pub(super) lki: LkiStore,
    pub(in crate::api) zones: Zones,
    pub(in crate::api) permanents: Permanents,
    pub(in crate::api) knowledge: crate::knowledge::Knowledge,
    pub(in crate::api) defs: Arc<BTreeMap<CardId, CardDefinitionDSL>>,
    pub(in crate::api) restarts: u64,
}

/// The opening hands that a player of a determinized fork has seen since the game was restarted
/// in the open action, for the fork to deal them again (REQ-API-004, CR 728.2): per player the
/// definitions of each hand, oldest first, in the order the cards were drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::api) struct Deals {
    pub(in crate::api) hands: BTreeMap<PlayerId, std::collections::VecDeque<Vec<String>>>,
    /// Whether the restart has happened, so that the next shuffles are those of the new game.
    pub(in crate::api) restarted: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Play {
    /// How often this game was restarted (CR 728.1). Every card has a new id since the last one.
    /// Never encoded or hashed.
    pub(in crate::api) restarts: u64,
    /// Set only where a determinized fork begins. In its key, never in the state hash.
    pub(in crate::api) deals: Deals,
    pub(super) child_checkpoint: Option<Tap>,
    /// The world of a suspended resolution, recorded as the run unwinds: the resolution itself
    /// runs on a clone it then drops. Each run has its own cell. Read by sandbox edits and
    /// determinized forks only: never encoded or hashed.
    pub(super) unfinished: Option<Arc<Mutex<Option<Unfinished>>>>,
    /// The request id of the latest ordinary decision: one whose state a later run can continue
    /// from. A resolution runs on a clone, so its own questions never set it on the recorded
    /// world. Never encoded or hashed.
    pub(in crate::api) decision: Option<u64>,
    /// The request id of the last ordinary decision of this run. Unlike `decision` it stays
    /// during the action that the decision opened. Never encoded or hashed.
    pub(super) last_decision: Option<u64>,
    /// Set on the recorded world only. Covered by the match checkpoint, not by the state hash.
    pub(in crate::api) open: OpenAction,
    pub(crate) child_seed: Option<u64>,
    /// Who decided the first answers of a run of a determinized fork from here, those that were
    /// given in the match. Never in the state hash.
    pub(in crate::api) given: Vec<Decided>,
    /// Set with `open` on the recorded world of a determinized fork: who decided each of its
    /// answers, if it was given in the match. Never in the state hash.
    pub(super) decided: Vec<Option<Decided>>,
    /// In a determinized fork, the players for whom it was sampled (REQ-API-004). Never hashed.
    pub(in crate::api) viewers: Option<BTreeSet<PlayerId>>,
    /// The modes chosen for the triggered abilities that were put on the stack, with who decided
    /// (CR 603.3c). A determinized fork has only those of which its checkpoint may tell. Never in
    /// the state hash, which has the chosen instructions.
    pub(super) trigger_modes: BTreeMap<ObjectId, (PlayerId, Vec<u32>)>,
    /// What was announced for the spells and abilities on the stack, for views and events; the
    /// stack has the targets. Never in a hash.
    pub(in crate::api) announced: BTreeMap<ObjectId, crate::view::Announcement>,
    pub(crate) inline_subgames: bool,
    pub(crate) returned_children: std::collections::VecDeque<BTreeSet<CardId>>,
    /// The players who didn't win each of `returned_children`.
    pub(crate) child_losers: std::collections::VecDeque<BTreeSet<PlayerId>>,
    /// How much of the log and of `domain` precedes the last child that returned in this
    /// chunk. Only used to report the events after it: never encoded or hashed.
    pub(in crate::api) resumed: Option<crate::api::domain::Reported>,
    /// Whether a card of the submitted decks offers the reveal of CR 702.94a. Fixed for the
    /// match, its subgames and its forks, so asking about a draw tells nothing about the card.
    pub(in crate::api) reveal_offers: bool,
    pub(crate) parent_cards: BTreeMap<CardId, CardId>,
    pub(in crate::api) variants: super::variants::Supplements,
    pub(super) agenda_reveals: BTreeMap<PlayerId, Vec<String>>,
    pub(crate) ante: crate::format::ante::Ante,
    pub(crate) command: Command,
    pub(super) digital: super::digital::Digital,
    pub(super) top_reveals: super::top_reveals::TopReveals,
    /// While a melded permanent enters: the object that is moved and the other card of the pair.
    /// Empty outside `meld_cards`.
    pub(super) melding: Option<(ObjectId, CardId)>,
    /// Whether the current turn is an extra turn, and who began one (CR 500.7).
    pub(super) extra_turns: super::extra_turns::ExtraTurns,
    /// The sideboard cards that no effect brought into the game yet, by definition id (CR
    /// 400.11a). Supplementary cards are not among them, see `outside`.
    pub(in crate::api) lessons: BTreeMap<PlayerId, Vec<String>>,
    /// The cards that were brought into the game without being shown, their owner, and the
    /// definitions that the owner could have chosen instead: what a player who knows the deck
    /// lists can tell about them (REQ-API-004).
    pub(in crate::api) brought: BTreeMap<CardId, (PlayerId, BTreeSet<String>)>,
    pub(crate) sticker_sheets: BTreeMap<PlayerId, Vec<String>>,
    pub(crate) chosen_sheets: BTreeMap<PlayerId, Vec<String>>,
    pub(super) stickers: BTreeMap<(PlayerId, u32), super::stickers::Placement>,
    pub(crate) companion_options: BTreeMap<PlayerId, BTreeMap<ObjectId, String>>,
    pub(super) companions: BTreeMap<PlayerId, (ObjectId, CardId)>,
    pub(super) seats_at_turn_start: Vec<PlayerId>,
    pub(crate) nested_departures: Vec<(u64, PlayerId)>,
    pub(super) involved: BTreeMap<PlayerId, u64>,
    pub(super) drawn: BTreeSet<PlayerId>,
    pub(super) last_players: BTreeMap<PlayerId, super::environment::LastPlayerInfo>,
    pub(super) departed: BTreeSet<PlayerId>,
    /// The permanents that change every color word, and what they have changed so far. It follows
    /// from the permanents and the registered effects.
    pub(super) color_words: BTreeMap<ObjectId, super::rules::ColorWords>,
    /// Spells exiled for a time, by the objects their cards are in exile, as they were on the stack.
    pub(super) delayed_spells: BTreeMap<ObjectId, super::stack::StormSnapshot>,
    pub(super) sneak: BTreeMap<ObjectId, Option<crate::permanent::AttackTarget>>,
    /// The own `{T}` and `{Q}` items of the activation being paid, set only while costs are paid
    /// or previewed: never encoded or hashed.
    pub(super) own_symbols: Option<casting::OwnSymbols>,
    /// While one cost item is paid with choices: the actions it performs, which are proposed to
    /// the replacement effects afterwards (CR 118.11). Never encoded or hashed.
    pub(super) cost_actions: Option<Vec<(casting::CostAction, Vec<ObjectId>)>>,
    /// What is still to be paid of the cost being paid. Never encoded or hashed.
    pub(super) items_ahead: Option<casting::ItemsAhead>,
    /// On the scratch board of an offer: the cast or activation that is looked at. What announcing
    /// it would store about its costs is read from it. Never encoded or hashed.
    pub(super) previewed: Option<Arc<CastRequest>>,
    /// On the scratch board that shows whether an extra cost can be paid: mana abilities whose price
    /// is {T} and life count too. Never encoded or hashed.
    pub(super) life_for_mana: bool,
    /// The ability being activated, as it was announced: paying its costs can remove it from its
    /// source. Set only during the activation: never encoded or hashed.
    /// With its [`World::uses_key`].
    pub(super) activating: Option<(ObjectId, ActivatedAbilityAST, String)>,
    /// Whether a payment that a resolving spell or ability asks for is being made (CR 118.12).
    /// Set only during the payment: never encoded or hashed.
    pub(super) paying_on_resolution: bool,
    /// Whether the cost paid during the resolution was announced with {X}.
    pub(super) paying_x: bool,
    /// CR 702.33. Scope restricted mana to this announced kicked spell
    /// while paying. Never encoded or hashed.
    pub(super) paying_kicker: Option<ObjectId>,
    /// CR 106.6, 118.9. The announced spell whose alternative cost without a keyword is being paid
    /// or looked at. Never encoded or hashed.
    pub(super) paying_alternative: Option<ObjectId>,
    /// CR 106.6. Only these exact spells paid with protected mana.
    pub(super) protected_spells: BTreeSet<ObjectId>,
    pub(super) announced_sacrifices: BTreeMap<ObjectId, Vec<super::payments::Sacrifice>>,
    /// CR 702.47a. The cards whose text is added to each spell that is being cast, while its costs
    /// are paid. Never encoded or hashed.
    pub(super) spliced: BTreeMap<ObjectId, Vec<ObjectId>>,
    pub(super) read_ahead: BTreeSet<ObjectId>,
    pub(super) entry_x: BTreeMap<ObjectId, i64>,
    pub(super) grave_count: i64,
    pub(super) prowl: BTreeMap<PlayerId, BTreeSet<String>>,
    pub(super) freerunning: BTreeSet<PlayerId>,
    pub(super) discarded: BTreeSet<ObjectId>,
    pub(super) upkeep_control: BTreeMap<ObjectId, PlayerId>,
    pub(super) suspend_haste: BTreeMap<ObjectId, (PlayerId, fineprint_base::ids::EffectId)>,
    pub(super) phased_under: BTreeMap<ObjectId, PlayerId>,
    pub(super) previous_casts: BTreeMap<PlayerId, i64>,
    /// The previous turn's casts affect more than day/night in this match.
    pub(super) track_previous_casts: bool,
    /// CR 307.5a. Spells which schedule a sacrifice upon becoming permanents.
    pub(super) cleanup_spells: BTreeSet<ObjectId>,
    /// CR 614.1a. The cast spell only, never copies or another incarnation.
    pub(super) stack_grave_exile: BTreeSet<ObjectId>,
    /// CR 614.1a. The spells that go to the bottom of their owner's library instead.
    pub(super) stack_grave_library: BTreeSet<ObjectId>,
    /// CR 614.1c. The spells whose permission to cast says that they enter tapped.
    pub(super) stack_enters_tapped: BTreeSet<ObjectId>,
    /// CR 608.2i. The unique declarations relevant to turn counts.
    pub(super) attack_history: BTreeSet<(ObjectId, PlayerId, Option<PlayerId>)>,
    /// CR 509.1g, 608.2i. Each attacker and blocker of this turn's blocks as they were then, kept
    /// only in a match with a card that asks for them.
    pub(super) block_pairs: Vec<(crate::interp::ObjectView, crate::interp::ObjectView)>,
    /// CR 608.2i. Other past events that a card in the match asks about.
    pub(super) chronicle: crate::interp::Chronicle,
    /// CR 508.1, 608.2i. Power of each player's declared attackers this combat.
    pub(super) combat_power: BTreeMap<PlayerId, Option<i64>>,
    /// Players who declared attackers this turn, fixed at declaration time.
    pub(super) attacking_players: BTreeSet<PlayerId>,
    /// CR 700.13. Only the first qualifying announcement of the turn matters.
    pub(super) crimes: BTreeSet<PlayerId>,
    /// The spell or ability controller and each targeted incarnation this turn.
    pub(super) targeted_by: BTreeMap<PlayerId, BTreeSet<ObjectId>>,
    // CR-136. Mode choice belongs to the source and ability instance,
    // not the player. A true flag expires when the next turn starts.
    pub(super) chosen_modes: BTreeMap<(ObjectId, String, u32), bool>,
    /// CR 707.10b. The source incarnation and printed ability identify the series.
    pub(super) ability_resolutions: BTreeMap<(ObjectId, String), i64>,
    pub(super) dilemmas: BTreeMap<PlayerId, i64>,
    pub(super) first_combat_finished: bool,
    pub(super) face_down_effects: BTreeMap<ObjectId, fineprint_base::ids::EffectId>,
    pub(in crate::api) day_night: Option<crate::designations::DayNight>,
    pub(super) speed_turn: BTreeMap<PlayerId, u64>,
    pub(super) inherent: Vec<PendingTrigger>,
    pub(super) sourceless: crate::triggers::SourcelessTriggers,
    pub(super) flips: BTreeMap<ObjectId, u64>,
    pub(super) flip_snapshot: BTreeMap<ObjectId, u64>,
    pub(crate) loop_paused: bool,
    pub(super) entry: super::replacement::Entry,
    pub(crate) control: crate::turn::PlayerControl,
    pub(crate) opening: Option<crate::turn::start::StartCursor>,
    pub(crate) suspended: Option<crate::choice::ChoiceType>,
    pub(super) equip_luminaries: BTreeSet<ObjectId>,
    pub(super) injected_replacements: Vec<(
        ObjectId,
        PlayerId,
        fineprint_dsl::ability::ReplacementAbilityAST,
    )>,
    pub(super) injected_layers: crate::layers::PostLayerEffects,
    pub(super) injected: Vec<crate::triggers::TriggerRegistration>,
    pub(super) suppress_triggers: bool,
    /// The injection commands of the sandbox, each hashed onto those before it.
    pub(crate) injections: Option<Digest>,
    /// CR-098. The same with what the references of a rule or player effect named when it was
    /// injected, for the match checkpoint. A determinized fork begins without it.
    pub(crate) told_injections: Option<Digest>,
    pub(crate) interventions: Vec<Intervention>,
    pub(crate) checkpoints: BTreeMap<u64, Arc<World>>,
    pub(crate) resume: Option<Arc<crate::api::engine::Resume>>,
    // Ephemeral markers within one resumable chunk. Never included in canonical state.
    pub(crate) domain: Vec<crate::api::domain::Marker>,
    pub(crate) back_faces: BTreeSet<ObjectId>,
    pub(super) play_back: Option<ObjectId>,
    pub(super) combat: combat::Combat,
    pub(in crate::api) reversed: bool,
    pub(super) exiled: BTreeMap<ObjectId, (PlayerId, u64, String)>,
    pub(super) cast: Vec<(PlayerId, crate::interp::ObjectView)>,
    pub(super) died: Vec<crate::interp::ObjectView>,
    /// The pairs of creatures that fought since triggered abilities were last put onto the stack.
    pub(super) fights: BTreeSet<(ObjectId, ObjectId)>,
    pub(super) sacrificed: Vec<crate::interp::ObjectView>,
    pub(super) entered: Vec<crate::interp::ObjectView>,
    /// The same for the turn before, only while a card in the match asks for it.
    pub(super) entered_last: Vec<crate::interp::ObjectView>,
    /// CR 508.1b, 608.2i. This turn's attackers as they were declared, each with the player that it
    /// attacked directly, only while a card in the match asks for them.
    pub(super) assailants: Vec<(PlayerId, crate::interp::ObjectView)>,
    pub(super) turns: BTreeMap<PlayerId, u64>,
    pub(crate) lands: BTreeMap<PlayerId, i64>,
    pub(crate) pools: BTreeMap<PlayerId, ManaPool>,
    pub(super) empty: ManaPool,
    pub(super) used_turn: BTreeMap<(ObjectId, String), u32>,
    pub(super) used_game: BTreeMap<(ObjectId, String), u32>,
    /// How often each player has activated abilities of a keyword or loyalty abilities this turn,
    /// while a card in the match asks.
    pub(super) kind_uses: BTreeMap<(PlayerId, String), u32>,
    pub(super) loyalty: BTreeSet<ObjectId>,
    /// The permanents of `loyalty` that activated a loyalty ability twice this turn or more.
    pub(super) loyalty_again: BTreeSet<ObjectId>,
    /// CR 702.142a. The creatures declared as attackers this turn, kept only in a match with a
    /// card that asks for it.
    pub(super) attacked: BTreeSet<ObjectId>,
    /// CR 508.1, 509.1. Declaration history by interval, populated only
    /// for conditions used by the match. Keys are HAS_DESIGNATION kinds.
    pub(super) combat_declarations: BTreeMap<String, BTreeSet<ObjectId>>,
    /// CR 118.9a, 702.113a. The awaken ability whose cost each spell on the stack was cast for,
    /// kept only for a spell that has several.
    pub(super) awaken: BTreeMap<ObjectId, String>,
    /// The activation of a cycling ability. Never encoded or hashed.
    pub(super) cycling: super::cycling::Cycling,
    pub(crate) rules: RuleSet,
    pub(super) costs: CostStages,
    // Zones stores card-backed spells. This list orders both spells and cardless abilities.
    pub(super) stack: Vec<StackEntry>,
    pub(super) nested_cost: Option<(ObjectId, Vec<CostAST>)>,
    /// CR 601.2f. What the instruction that lets a player cast the object adds to its cost, scoped
    /// like `nested_cost`.
    pub(super) nested_price: Option<(ObjectId, Vec<CostAST>)>,
    // CR 107.3, 202.3e. Exists only while announcing this specific spell.
    pub(super) nested_x_limit: Option<(ObjectId, u64)>,
    /// CR 118.14. Scoped to one in-progress announcement or payment.
    /// A nested cast without a spending grant suppresses other routes.
    pub(super) spending: Option<(ObjectId, Option<fineprint_dsl::effect::SpendAs>)>,
    /// CR 601.2f. What a permission adds to the cost of the spell being announced, scoped like
    /// `spending`.
    /// The number is the generic mana by which a permission reduces it.
    pub(super) permission_price: Option<(Vec<CostAST>, u64)>,
    pub(super) proposals: BTreeMap<ObjectId, casting::Proposal>,
    pub(super) slots: BTreeMap<ObjectId, Vec<TargetSlotAST>>,
    pub(super) target_controllers: BTreeMap<ObjectId, BTreeMap<ObjectId, PlayerId>>,
    /// CR 601.2c. Who chose the targets of a slot, by its place, from its announcement until the
    /// spell or ability has its script.
    pub(super) target_choosers: BTreeMap<ObjectId, BTreeMap<u32, PlayerId>>,
    pub(super) cost_layers: BTreeMap<ObjectId, (String, fineprint_base::ids::EffectId)>,
    pub(super) delayed_costs: BTreeMap<ObjectId, (PlayerId, TriggeredAbilityAST)>,
    pub(super) waiting: Vec<(PendingTrigger, TriggeredAbilityAST)>,
    pub(super) cursor: usize,
    pub(super) hooks: super::instructions::Hooks,
    pub(crate) knowledge: crate::knowledge::Knowledge,
    pub(super) state_triggers: crate::triggers::StateTriggers,
    /// The key in `state_triggers` of each state trigger on the stack, from when it triggered.
    /// Like `state_triggers`, it is not encoded.
    pub(super) state_keys: BTreeMap<ObjectId, String>,
    pub(super) error: Option<Interrupt>,
    /// CR 702.55b, 702.167c. What CRAFT and HAUNT linked to cards and permanents.
    pub(super) links: super::keyword_links::KeywordLinks,
}

crate::rename::rename_ids!(Play { top_reveals, trigger_modes, announced, variants, ante, command, stickers, companion_options, companions, color_words, delayed_spells, sneak, own_symbols, cost_actions, activating, paying_kicker, paying_alternative, protected_spells, announced_sacrifices, spliced, read_ahead, entry_x, discarded, upkeep_control, suspend_haste, phased_under, cleanup_spells, stack_grave_exile, stack_enters_tapped, attack_history, block_pairs, chronicle, targeted_by, chosen_modes, ability_resolutions, face_down_effects, inherent, flips, flip_snapshot, entry, equip_luminaries, injected_replacements, injected_layers, injected, back_faces, play_back, combat, exiled, cast, died, fights, sacrificed, entered, entered_last, pools, empty, used_turn, used_game, loyalty, attacked, combat_declarations, awaken, cycling, rules, costs, stack, nested_cost, nested_price, nested_x_limit, spending, permission_price, proposals, slots, target_controllers, target_choosers, cost_layers, delayed_costs, waiting, hooks, state_triggers, state_keys, links, melding, loyalty_again, brought, stack_grave_library, assailants } keep { extra_turns, restarts, deals, child_checkpoint, unfinished, decision, last_decision, open, child_seed, given, decided, viewers, inline_subgames, returned_children, resumed, reveal_offers, parent_cards, agenda_reveals, digital, lessons, sticker_sheets, chosen_sheets, seats_at_turn_start, nested_departures, involved, drawn, last_players, departed, items_ahead, previewed, life_for_mana, kind_uses, paying_on_resolution, paying_x, grave_count, prowl, freerunning, previous_casts, track_previous_casts, combat_power, attacking_players, crimes, dilemmas, first_combat_finished, day_night, speed_turn, sourceless, loop_paused, control, opening, suspended, suppress_triggers, injections, told_injections, interventions, checkpoints, resume, domain, reversed, turns, lands, cursor, knowledge, error, child_losers });
#[cfg(test)]
impl Play {
    /// The stack, bottom first, and how many triggered abilities wait.
    pub(in crate::api) fn stacked(&self) -> (Vec<ObjectId>, usize) {
        let ids = self.stack.iter().map(|e| e.id).collect();
        (ids, self.waiting.len() + self.inherent.len())
    }

    /// The answers since the last ordinary decision.
    pub(in crate::api) fn open_answers(&self) -> &[ChoiceResponse] {
        &self.open.answers
    }

    /// Whether nothing is there that is kept only while a cost is paid or looked at.
    pub(in crate::api) fn no_cost_is_being_paid(&self) -> bool {
        self.items_ahead.is_none() && self.previewed.is_none()
    }
}

impl Play {
    /// CR 601.3. Notes a cast with a limited permission. A turn's permission is free again next
    /// turn, a permission for one cast in all is not.
    pub(super) fn use_cast_permission(&mut self, key: &(ObjectId, String)) {
        if key.1.starts_with(ONE_CAST_IN_ALL) {
            self.used_game.insert(key.clone(), 1);
        }
        self.used_turn.insert(key.clone(), 1);
    }
    /// The part `open-action` of the match checkpoint. Every determinized fork has the part
    /// `open-action-sample` instead, wherever it was made.
    pub(in crate::api) fn encode_open(&self, out: &mut Vec<u8>) {
        match &self.viewers {
            Some(_) if self.open.is_empty() => (),
            Some(viewers) => self.open.encode_sample(viewers, &self.decided, out),
            None => self.open.encode(out),
        }
    }

    /// REQ-API-004. This is the world of a determinized fork for `viewer` now. No view and no event
    /// tells of the sandbox commands of the match, so its checkpoint doesn't either. It leaves out
    /// the mode that somebody else chose for a trigger, too, though the views tell it if the source
    /// is known. What `viewer` may not know of an announcement isn't in the fork at all.
    pub(in crate::api) fn begin_sample(&mut self, viewer: PlayerId) {
        self.viewers.get_or_insert_default().insert(viewer);
        self.trigger_modes
            .retain(|_, (decider, _)| *decider == viewer);
        let subjects = BTreeSet::from([viewer]);
        self.announced.retain(|_, a| a.known_by(&subjects));
        self.told_injections = None;
        for edit in &mut self.interventions {
            edit.of_match = true;
        }
    }

    /// The part of the key of a determinized fork for what else its checkpoint depends on
    /// (REQ-API-004, CR-098): the players it was sampled for; per answer of the match that it
    /// begins with, the player asked if the answer isn't told; and the departures still to come.
    pub(in crate::api) fn encode_sample(&self, out: &mut Vec<u8>) {
        let Some(viewers) = &self.viewers else {
            return;
        };
        out.extend_from_slice(b"sampled-for");
        viewers.encode_canonical(out);
        let masked = |answers: &[Decided]| -> Vec<Option<PlayerId>> {
            let asked = |d: &Decided| (!tells(viewers, *d)).then_some(d.chooser);
            answers.iter().map(asked).collect()
        };
        let edits = self.interventions.iter().map(|edit| masked(&edit.given));
        let answers: Vec<_> = edits.chain([masked(&self.given)]).collect();
        if answers.iter().any(|a| !a.is_empty()) {
            out.extend_from_slice(b"sampled-answers");
            answers.encode_canonical(out);
        }
        if !self.deals.hands.is_empty() {
            out.extend_from_slice(b"sampled-deals");
            for (player, hands) in &self.deals.hands {
                player.encode_canonical(out);
                Vec::from_iter(hands.iter().cloned()).encode_canonical(out);
            }
        }
        if !self.nested_departures.is_empty() {
            out.extend_from_slice(b"sampled-departures");
            self.nested_departures.encode_canonical(out);
        }
    }

    #[cfg(test)]
    pub(in crate::api) fn demo_push(&mut self, entry: StackEntry) {
        self.stack.push(entry);
    }

    pub(in crate::api) fn demo_entries(&self) -> &[StackEntry] {
        &self.stack
    }

    pub(super) fn encode(&self, permanents: &crate::permanent::Permanents, out: &mut Vec<u8>) {
        self.encode_common(permanents, out);
        self.encode_abilities(out);
        // CR 724.1. Who decides for whom, now and in the next turn.
        self.control.encode(out);
    }

    /// As [`Play::encode`], for the checkpoint and the key of a determinized fork (REQ-API-004,
    /// CR-098).
    pub(super) fn encode_told(&self, permanents: &crate::permanent::Permanents, out: &mut Vec<u8>) {
        self.encode_common(permanents, out);
        self.encode_told_modes(out);
        self.control.encode(out);
    }

    fn encode_common(&self, permanents: &crate::permanent::Permanents, out: &mut Vec<u8>) {
        self.ante.encode(out);
        if !self.agenda_reveals.is_empty() {
            out.extend_from_slice(b"agenda-reveals");
            self.agenda_reveals.encode_canonical(out);
        }
        self.command.encode(out);
        self.variants.encode(out);
        self.digital.encode(out);
        self.top_reveals.encode(out);
        self.combat.encode(permanents, out);
        self.knowledge.encode_canonical(out);
        self.back_faces.encode_canonical(out);
        self.turns.encode_canonical(out);
        if let Some(day) = self.day_night {
            out.extend_from_slice(b"day-night");
            out.push(match day {
                crate::designations::DayNight::Day => 1,
                crate::designations::DayNight::Night => 2,
                crate::designations::DayNight::Neither => 0,
            });
            self.previous_casts.encode_canonical(out);
        } else if self.track_previous_casts && !self.previous_casts.is_empty() {
            out.extend_from_slice(b"previous-spells");
            self.previous_casts.encode_canonical(out);
        }
        if !self.stack_grave_exile.is_empty() {
            out.extend_from_slice(b"stack-grave-exile");
            self.stack_grave_exile.encode_canonical(out);
        }
        if !self.stack_grave_library.is_empty() {
            out.extend_from_slice(b"stack-grave-library");
            self.stack_grave_library.encode_canonical(out);
        }
        if !self.stack_enters_tapped.is_empty() {
            out.extend_from_slice(b"stack-enters-tapped");
            self.stack_enters_tapped.encode_canonical(out);
        }
        if !self.cleanup_spells.is_empty() {
            out.extend_from_slice(b"cleanup-spells");
            self.cleanup_spells.encode_canonical(out);
        }
        if !self.attack_history.is_empty() {
            out.extend_from_slice(b"attack-history");
            self.attack_history.encode_canonical(out);
        }
        if !self.chronicle.is_empty() {
            out.extend_from_slice(b"chronicle");
            self.chronicle.encode_canonical(out);
        }
        if !self.block_pairs.is_empty() {
            out.extend_from_slice(b"block-pairs-this-turn");
            fineprint_base::encode::put_len(out, self.block_pairs.len());
            for (attacker, blocker) in &self.block_pairs {
                encode_entrant(attacker, out);
                encode_entrant(blocker, out);
            }
        }
        if !self.combat_power.is_empty() {
            out.extend_from_slice(b"attack-power");
            self.combat_power.encode_canonical(out);
        }
        if !self.attacking_players.is_empty() {
            out.extend_from_slice(b"attacking-players-this-turn");
            self.attacking_players.encode_canonical(out);
        }
        if !self.crimes.is_empty() {
            out.extend_from_slice(b"crimes-this-turn");
            self.crimes.encode_canonical(out);
        }
        if !self.targeted_by.is_empty() {
            out.extend_from_slice(b"targeted-by-this-turn");
            self.targeted_by.encode_canonical(out);
        }
        if !self.sacrificed.is_empty() {
            out.extend_from_slice(b"permanents-sacrificed-this-turn");
            fineprint_base::encode::put_len(out, self.sacrificed.len());
            for view in &self.sacrificed {
                encode_entrant(view, out);
            }
        }
        if !self.entered.is_empty() {
            out.extend_from_slice(b"permanents-entered-this-turn");
            fineprint_base::encode::put_len(out, self.entered.len());
            for view in &self.entered {
                encode_entrant(view, out);
            }
        }
        if !self.assailants.is_empty() {
            out.extend_from_slice(b"assailants");
            fineprint_base::encode::put_len(out, self.assailants.len());
            for (attacked, view) in &self.assailants {
                attacked.encode_canonical(out);
                encode_entrant(view, out);
            }
        }
        if !self.entered_last.is_empty() {
            out.extend_from_slice(b"permanents-entered-last-turn");
            fineprint_base::encode::put_len(out, self.entered_last.len());
            for view in &self.entered_last {
                encode_entrant(view, out);
            }
        }
        if !self.protected_spells.is_empty() {
            out.extend_from_slice(b"mana-protected-spells");
            self.protected_spells.encode_canonical(out);
        }
        if self.first_combat_finished {
            out.extend_from_slice(b"first-combat-finished");
        }
        if !self.ability_resolutions.is_empty() {
            out.extend_from_slice(b"ability-resolutions");
            self.ability_resolutions.encode_canonical(out);
        }
        if !self.dilemmas.is_empty() {
            out.extend_from_slice(b"dilemmas-faced");
            self.dilemmas.encode_canonical(out);
        }
        if !self.chosen_modes.is_empty() {
            out.extend_from_slice(b"trigger-modes-chosen");
            self.chosen_modes.encode_canonical(out);
        }
        if !self.speed_turn.is_empty() {
            out.extend_from_slice(b"speed-turn");
            self.speed_turn.encode_canonical(out);
        }
        if !self.phased_under.is_empty() {
            out.extend_from_slice(b"phased-under");
            self.phased_under.encode_canonical(out);
        }
        if !self.flips.is_empty() {
            out.extend_from_slice(b"flips");
            self.flips.encode_canonical(out);
            self.flip_snapshot.encode_canonical(out);
        }
        if !self.equip_luminaries.is_empty() {
            out.extend_from_slice(b"EQUIP_LUMINARY");
            self.equip_luminaries.encode_canonical(out);
        }
        if !self.delayed_spells.is_empty() {
            out.extend_from_slice(b"delayed-spells");
            fineprint_base::encode::put_len(out, self.delayed_spells.len());
            for (id, spell) in &self.delayed_spells {
                id.encode_canonical(out);
                spell.encode(out);
            }
        }
        if !self.fights.is_empty() {
            out.extend_from_slice(b"fights");
            self.fights.encode_canonical(out);
        }
        if !self.sneak.is_empty() {
            out.extend_from_slice(b"sneak-target");
            self.sneak.encode_canonical(out);
        }
        if self.grave_count != 0
            || !self.prowl.is_empty()
            || !self.freerunning.is_empty()
            || !self.discarded.is_empty()
            || !self.upkeep_control.is_empty()
            || !self.suspend_haste.is_empty()
        {
            out.extend_from_slice(b"keyword-history");
            self.grave_count.encode_canonical(out);
            self.prowl.encode_canonical(out);
            self.freerunning.encode_canonical(out);
            self.discarded.encode_canonical(out);
            self.upkeep_control.encode_canonical(out);
            self.suspend_haste.encode_canonical(out);
        }
        self.extra_turns.encode_pending(out);
        if !self.lessons.is_empty() {
            out.extend_from_slice(b"outside-lessons");
            self.lessons.encode_canonical(out);
        }
        if !self.brought.is_empty() {
            out.extend_from_slice(b"outside-brought");
            self.brought.encode_canonical(out);
        }
        if !self.stickers.is_empty() {
            out.extend_from_slice(b"sticker-placements");
            (self.stickers.len() as u64).encode_canonical(out);
            for (&(seat, slot), placement) in &self.stickers {
                seat.encode_canonical(out);
                slot.encode_canonical(out);
                placement.object.encode_canonical(out);
                placement.after.encode_canonical(out);
                placement.effects.encode_canonical(out);
            }
        }
        if !self.sticker_sheets.is_empty() {
            out.extend_from_slice(b"sticker-sheets");
            self.sticker_sheets.encode_canonical(out);
            self.chosen_sheets.encode_canonical(out);
        }
        if !self.companion_options.is_empty() {
            out.extend_from_slice(b"companion-options");
            self.companion_options.encode_canonical(out);
        }
        if !self.companions.is_empty() {
            out.extend_from_slice(b"companions");
            self.companions.encode_canonical(out);
        }
        if !self.attacked.is_empty() {
            out.extend_from_slice(b"attacked-this-turn");
            self.attacked.encode_canonical(out);
        }
        if !self.combat_declarations.is_empty() {
            out.extend_from_slice(b"combat-declarations");
            self.combat_declarations.encode_canonical(out);
        }
        self.lands.encode_canonical(out);
        self.pools.encode_canonical(out);
        self.used_turn.encode_canonical(out);
        self.used_game.encode_canonical(out);
        self.loyalty.encode_canonical(out);
        if !self.loyalty_again.is_empty() {
            out.extend_from_slice(b"loyalty-twice");
            self.loyalty_again.encode_canonical(out);
        }
        if !self.kind_uses.is_empty() {
            out.extend_from_slice(b"kind-uses");
            self.kind_uses.encode_canonical(out);
        }
        if !self.delayed_costs.is_empty() {
            out.extend_from_slice(b"delayed-costs");
            for (&id, (p, trigger)) in &self.delayed_costs {
                id.encode_canonical(out);
                p.encode_canonical(out);
                trigger.base.ability_id.encode_canonical(out);
            }
        }
        (self.stack.len() as u64).encode_canonical(out);
        for entry in &self.stack {
            entry.id.encode_canonical(out);
            if let Some(p) = self.proposals.get(&entry.id)
                && (!p.modes.is_empty()
                    || p.division.is_some()
                    || p.costs != casting::CostChoice::default())
            {
                out.extend_from_slice(b"proposal");
                p.modes.encode_canonical(out);
                p.costs.x.encode_canonical(out);
                p.costs.alternative.encode_canonical(out);
                p.costs.harmonize.encode_canonical(out);
                p.costs.symbol_options.encode_canonical(out);
                p.costs.additional.encode_canonical(out);
                (p.division.as_ref().map_or(0, Vec::len) as u64).encode_canonical(out);
                for (target, amount) in p.division.iter().flatten() {
                    target.encode_canonical(out);
                    amount.encode_canonical(out);
                }
            }
            entry.source.encode_canonical(out);
            entry.controller.encode_canonical(out);
            (entry.targets.len() as u64).encode_canonical(out);
            for t in &entry.targets {
                t.slot.encode_canonical(out);
                t.target.encode_canonical(out);
            }
        }
        // REQ-CORE-005. Grant order is observable when enumerating legal plays.
        if !self.hooks.grants.is_empty() {
            out.extend_from_slice(b"play-grants");
            (self.hooks.grants.len() as u64).encode_canonical(out);
            for (g, expiry) in &self.hooks.grants {
                g.object.encode_canonical(out);
                g.who.encode_canonical(out);
                g.also_as.encode_canonical(out);
                if g.exile_on_graveyard {
                    // CR-249. Not a valid Option<ObjectId> discriminant.
                    out.extend_from_slice(b"exile-on-graveyard");
                }
                g.source.encode_canonical(out);
                g.granted_by.encode_canonical(out);
                if let Some((group, left)) = g.limit {
                    // Only for a permission with a limit, as above.
                    out.extend_from_slice(b"limit");
                    group.encode_canonical(out);
                    left.encode_canonical(out);
                }
                if g.until_next_grant {
                    out.extend_from_slice(b"until-next-grant");
                }
                if g.enters_tapped {
                    out.extend_from_slice(b"enters-tapped");
                }
                if let Some(condition) = &g.only_if {
                    out.extend_from_slice(b"only-if");
                    let text = serde_json::to_string(condition).unwrap_or_default();
                    text.encode_canonical(out);
                }
                encode_expiry(expiry, out);
            }
        }
        if !self.hooks.open_zones.is_empty() {
            out.extend_from_slice(b"open-zones");
            (self.hooks.open_zones.len() as u64).encode_canonical(out);
            for (zone, expiry) in &self.hooks.open_zones {
                zone.encode(out);
                encode_expiry(expiry, out);
            }
        }
        // REQ-CORE-005. Permissions to cast exiled cards change the legal plays.
        if !self.exiled.is_empty() {
            out.extend_from_slice(b"exile-permissions");
            self.exiled.encode_canonical(out);
        }
        self.hooks.encode_pending(out);
        self.hooks.flow.encode_pending(out);
        // REQ-NFR-006, CR 107.3f, 603.3d. The X chosen as a trigger was put on the stack.
        let chosen: Vec<(ObjectId, i64)> = self
            .stack
            .iter()
            .filter_map(|e| match &e.kind {
                crate::resolve::EntryKind::Triggered(t) => {
                    Some((e.id, super::undefined_x::nonzero_trigger_x(t)?))
                }
                _ => None,
            })
            .collect();
        if !chosen.is_empty() {
            out.extend_from_slice(b"trigger-x");
            (chosen.len() as u64).encode_canonical(out);
            for (entry, x) in chosen {
                entry.encode_canonical(out);
                x.encode_canonical(out);
            }
        }
        // CR-096.
        if !self.awaken.is_empty() {
            out.extend_from_slice(b"awaken-chosen");
            self.awaken.encode_canonical(out);
        }
        self.links.encode(out);
        self.encode_live(out);
        // REQ-NFR-006, CR 103.5. Who kept or takes another hand is public, but until the cards move
        // only this cursor has it.
        if let Some(opening) = &self.opening {
            out.extend_from_slice(b"opening-round");
            opening.encode_canonical(out);
        }
    }

    /// CR-098, REQ-NFR-006, REQ-CORE-006. The parts of the live state that change how the match
    /// goes on and that no other part covers. Each is written only when there is something in it.
    fn encode_live(&self, out: &mut Vec<u8>) {
        if !self.target_controllers.is_empty() {
            out.extend_from_slice(b"target-controller-bindings");
            self.target_controllers.encode_canonical(out);
        }
        if !self.target_choosers.is_empty() {
            out.extend_from_slice(b"target-choosers");
            self.target_choosers.encode_canonical(out);
        }
        // CR 730.5. The children that ended in the resolution that still asks something.
        if !self.returned_children.is_empty() {
            out.extend_from_slice(b"returned-children");
            (self.returned_children.len() as u64).encode_canonical(out);
            for excluded in &self.returned_children {
                excluded.encode_canonical(out);
            }
        }
        if !self.child_losers.is_empty() {
            out.extend_from_slice(b"child-losers");
            (self.child_losers.len() as u64).encode_canonical(out);
            for losers in &self.child_losers {
                losers.encode_canonical(out);
            }
        }
        if let Some(injections) = &self.told_injections {
            out.extend_from_slice(b"sandbox-injections");
            injections.encode_canonical(out);
        }
    }

    /// Of the abilities on the stack and the waiting ones, a determinized fork tells only the modes
    /// that its viewers chose or that were chosen in the fork itself, like the answers. What a
    /// trigger is bound to, the text of an injected one and what waits can be unknown to them.
    fn encode_told_modes(&self, out: &mut Vec<u8>) {
        let told: Vec<_> = self
            .stack
            .iter()
            .filter_map(|e| Some((e.id, &self.trigger_modes.get(&e.id)?.1)))
            .collect();
        if told.is_empty() {
            return;
        }
        out.extend_from_slice(b"stack-modes-sample");
        (told.len() as u64).encode_canonical(out);
        for (id, modes) in told {
            id.encode_canonical(out);
            modes.encode_canonical(out);
        }
    }

    /// The abilities on the stack and the triggered ones that wait.
    fn encode_abilities(&self, out: &mut Vec<u8>) {
        use crate::resolve::EntryKind;
        let script = |entry: &StackEntry, out: &mut Vec<u8>| {
            crate::layers::put_typed(out, &entry.instructions);
            // The slots of the chosen modes decide which targets are still legal (CR 608.2b).
            let slots = self.slots.get(&entry.id).map_or(&[][..], Vec::as_slice);
            crate::layers::put_typed(out, &slots);
        };
        let abilities = |triggered: bool| {
            self.stack.iter().filter(move |e| match e.kind {
                EntryKind::Triggered(_) => triggered,
                EntryKind::Activated => !triggered,
                EntryKind::Spell(_) => false,
            })
        };
        let count = |tag: &[u8], len: usize, out: &mut Vec<u8>| {
            if len > 0 {
                out.extend_from_slice(tag);
                (len as u64).encode_canonical(out);
            }
        };
        count(b"stack-triggers", abilities(true).count(), out);
        for entry in abilities(true) {
            if let EntryKind::Triggered(t) = &entry.kind {
                entry.id.encode_canonical(out);
                put_origin(t, out);
                t.ability_id.encode_canonical(out);
                // `trigger-x` holds this one.
                let mut bindings = t.bindings.clone();
                bindings.remove(super::undefined_x::TRIGGER_X);
                bindings.encode_canonical(out);
                put_ability(t.snapshot.as_deref(), out);
                script(entry, out);
            }
        }
        // CR 602.2a, 707.10. The use counts don't tell in which order the abilities of one source
        // were activated or which of them was copied.
        count(b"stack-activated", abilities(false).count(), out);
        for entry in abilities(false) {
            entry.id.encode_canonical(out);
            script(entry, out);
        }
        // CR 603.3. Triggered abilities that aren't on the stack yet, in the order they triggered.
        let waiting = self.waiting.len().saturating_add(self.inherent.len());
        count(b"waiting-triggers", waiting, out);
        let sourced = self.waiting.iter().map(|(t, a)| (t, Some(a)));
        for (t, ability) in sourced.chain(self.inherent.iter().map(|t| (t, None))) {
            put_origin(t, out);
            t.controller.encode_canonical(out);
            t.source.encode_canonical(out);
            t.ability_id.encode_canonical(out);
            t.bindings.encode_canonical(out);
            t.occurrences.encode_canonical(out);
            put_ability(t.snapshot.as_deref().or(ability), out);
        }
    }
}

/// CR 107.3b. `cost` without its X. `None` if there is nothing that could be paid.
fn without_x(cost: &ManaCostDSL) -> Option<ManaCostDSL> {
    let fixed = cost.symbols().iter().copied();
    let fixed = fixed.filter(|s| !matches!(s, fineprint_dsl::mana::ManaSymbol::Variable(_)));
    ManaCostDSL::new(fixed.collect()).ok()
}

/// Where a trigger came from (CR-098). The ability id tells the sourceless ones apart.
fn put_origin(trigger: &PendingTrigger, out: &mut Vec<u8>) {
    use crate::triggers::TriggerOrigin;
    let tag = match trigger.origin {
        TriggerOrigin::Event => 0,
        TriggerOrigin::State => 1,
        TriggerOrigin::Delayed => 2,
        TriggerOrigin::Reflexive => 3,
        TriggerOrigin::Sourceless(_) => 4,
    };
    fineprint_base::encode::put_variant(out, tag);
}

fn put_ability(ability: Option<&TriggeredAbilityAST>, out: &mut Vec<u8>) {
    ability.is_some().encode_canonical(out);
    if let Some(ability) = ability {
        crate::layers::put_typed(out, ability);
    }
}

/// The CR-075 encoding of the moment an effect ends.
pub(super) fn encode_expiry(expiry: &crate::effects::ExpiryHook, out: &mut Vec<u8>) {
    use crate::effects::ExpiryHook;
    match expiry {
        ExpiryHook::EndOfTurnCleanup => out.push(0),
        ExpiryHook::EndOfCombatPhase => out.push(1),
        ExpiryHook::BeginningOfStep { step, player } => {
            out.push(2);
            step.as_str().encode_canonical(out);
            player.encode_canonical(out);
        }
        ExpiryHook::BeginningOfLaterStep {
            step,
            player,
            after_turn,
        } => {
            out.push(10);
            step.as_str().encode_canonical(out);
            player.encode_canonical(out);
            after_turn.encode_canonical(out);
        }
        ExpiryHook::BeginningOfNextTurnOf { player, after_turn } => {
            out.push(3);
            player.encode_canonical(out);
            after_turn.encode_canonical(out);
        }
        ExpiryHook::EventHappens {
            event,
            or_end_of_turn,
        } => {
            out.push(11);
            fineprint_dsl::canonical::to_canonical_vec(event)
                .unwrap_or_else(|_| serde_json::to_vec(event).unwrap_or_default())
                .encode_canonical(out);
            or_end_of_turn.encode_canonical(out);
        }
        ExpiryHook::WhilePredicateHolds(pred) => {
            out.push(4);
            fineprint_dsl::canonical::to_canonical_vec(pred)
                .unwrap_or_else(|_| serde_json::to_vec(pred).unwrap_or_default())
                .encode_canonical(out);
        }
        ExpiryHook::SourceLeavesBattlefield(object) => {
            out.push(5);
            object.encode_canonical(out);
        }
        ExpiryHook::PlayerStopsControlling { player, object } => {
            out.push(6);
            player.encode_canonical(out);
            object.encode_canonical(out);
        }
        ExpiryHook::Never => out.push(7),
        ExpiryHook::BecomesMonarch { players } => {
            out.push(10);
            players.encode_canonical(out);
        }
        ExpiryHook::CleanupOfNextTurnOf { player, after_turn } => {
            out.push(8);
            player.encode_canonical(out);
            after_turn.encode_canonical(out);
        }
        ExpiryHook::CleanupOfNextTurn { after_turn } => {
            out.push(12);
            after_turn.encode_canonical(out);
        }
        ExpiryHook::CombatOfNextTurnOf { player, after_turn } => {
            out.push(9);
            player.encode_canonical(out);
            after_turn.encode_canonical(out);
        }
    }
}

/// The cast mode of a `CAST_FROM` that casts a card "transformed" or "converted" (CR 712.8a).
pub(super) const TRANSFORMED: &str = "TRANSFORMED";

pub(super) const BASIC_LAND_TYPES: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];

/// The zone whose alternative costs a permission to cast from `zone` allows besides the unbound
/// ones. Those bound to the graveyard or to exile are permissions of their own.
fn unbound_from(zone: Zone) -> Option<&'static str> {
    (zone == Zone::Library).then_some("LIBRARY")
}

/// The land type of an intrinsic mana ability, by the identifier the layers give it.
pub(super) fn intrinsic_type(ability_id: &str) -> Option<&'static str> {
    let name = ability_id.strip_prefix("intrinsic.")?;
    BASIC_LAND_TYPES.into_iter().find(|t| *t == name)
}

pub(super) fn has_type(face: &CardFaceDSL, kind: &str) -> bool {
    face.card_types.iter().any(|t| t == kind)
}

/// CR 710.1b, 710.2. Whether `p`, or its component with the card `def`, has the text of the
/// flipped half.
pub(super) fn shows_flipped(p: &crate::permanent::Permanent, def: &CardDefinitionDSL) -> bool {
    let status = p.status();
    status.flipped && !status.face_down && def.layout == fineprint_dsl::card::LayoutBehavior::Flip
}

pub(super) fn keyword(face: &CardFaceDSL, k: &str) -> bool {
    face.abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Keyword(m) if m.keyword.eq_ignore_ascii_case(k)))
}

/// REQ-ING-008. Why play would never read the `timing` of an alternative cost.
pub(super) fn alternative_timing_fault(rule: &RuleModification) -> Option<String> {
    let timing = rule.params.get("timing")?;
    let sound = timing == "INSTANT"
        && rule
            .params
            .get("keyword")
            // The expansion of sneak states its own timing (CR 702.190a).
            .is_some_and(|k| k == "ALTERNATIVE" || k == "SNEAK")
        && rule.cost.is_some();
    (rule.kind == RuleKind::AltCostGrant && !sound)
        .then(|| "ALT_COST_GRANT timing: only INSTANT, with the keyword ALTERNATIVE".into())
}

impl World {
    pub(super) fn own_cast_permission(
        rule: &fineprint_dsl::ability::RuleModification,
        zone: &str,
    ) -> bool {
        rule.kind == RuleKind::CastPermission
            && rule.params.get("action").is_some_and(|v| v == "CAST")
            && rule.params.get("zone").is_some_and(|v| v == zone)
            && rule
                .params
                .get("objects")
                .is_some_and(|v| v.get("ref").is_some_and(|r| r == "SELF"))
    }

    pub(super) fn face(&self, id: ObjectId) -> Option<&CardFaceDSL> {
        let prepared = self
            .zones
            .object(id)
            .is_some_and(|o| self.events.markers().is_prepare_spell(o.card));
        // CR 712.11a. A nonmodal card has its back face up here only while it enters transformed.
        if self.play.back_faces.contains(&id)
            && let Some(def) = self.zones.object(id).and_then(|o| self.defs.get(&o.card))
            && def.layout == fineprint_dsl::card::LayoutBehavior::DfcNonmodal
        {
            return def.faces.get(1);
        }
        self.face_at(
            id,
            u32::from(prepared || self.play.back_faces.contains(&id)),
        )
    }
    pub(super) fn face_at(&self, id: ObjectId, index: u32) -> Option<&CardFaceDSL> {
        let card = self
            .zones
            .object(id)
            .map(|o| o.card)
            .or_else(|| self.lki.get(id).map(|r| r.card()))?;
        let p = self.permanents.get(id);
        let card = p
            .and_then(|p| p.components.first().copied())
            .unwrap_or(card);
        let def = self.defs.get(&card)?;
        if self.events.markers().is_prepare_spell(card) {
            return def.faces.get(1).filter(|face| {
                index == 1 && face.face_kind == fineprint_dsl::card::FaceKind::PrepareSpell
            });
        }
        if index == 0 && p.is_some_and(|p| p.transformed || p.melded) {
            return def.faces.get(1).or_else(|| def.faces.first());
        }
        if index == 0 && p.is_some_and(|p| shows_flipped(p, def)) {
            return def.faces.get(1);
        }
        if index > 0
            && (index != 1
                || !matches!(
                    def.layout,
                    fineprint_dsl::card::LayoutBehavior::DfcModal
                        | fineprint_dsl::card::LayoutBehavior::Split
                        | fineprint_dsl::card::LayoutBehavior::Prototype
                        | fineprint_dsl::card::LayoutBehavior::Room
                        | fineprint_dsl::card::LayoutBehavior::Omen
                        | fineprint_dsl::card::LayoutBehavior::Adventurer
                ))
        {
            return None;
        }
        def.faces.get(index as usize)
    }

    /// CR 712.6b, 712.8a. The back face of a card whose own layout is a nonmodal double-faced one.
    pub(super) fn nonmodal_back(&self, id: ObjectId) -> Option<&CardFaceDSL> {
        self.own_definition(id)
            .filter(|d| d.layout == fineprint_dsl::card::LayoutBehavior::DfcNonmodal)?
            .faces
            .get(1)
    }

    pub(super) fn own_definition(&self, id: ObjectId) -> Option<&CardDefinitionDSL> {
        let card = self
            .zones
            .object(id)
            .map(|o| o.card)
            .or_else(|| self.lki.get(id).map(|r| r.card()))?;
        self.defs.get(&card)
    }

    /// CR 712.8a, 712.8d. Whether casting `id` in `mode` is casting it "transformed" or
    /// "converted": the mark of a `CAST_FROM`, or an alternative cost of the front face that
    /// says so with its `castMode`.
    pub(super) fn casts_transformed(&self, id: ObjectId, mode: &str) -> bool {
        if mode == TRANSFORMED {
            return true;
        }
        let marks = |rule: &RuleModification| {
            rule.kind == RuleKind::AltCostGrant
                && rule.params.get("keyword").is_some_and(|k| k == mode)
                && rule
                    .params
                    .get("castMode")
                    .is_some_and(|m| m == TRANSFORMED || m == "CONVERTED")
        };
        if mode == "NORMAL" {
            return false;
        }
        // CR 118.9. The alternative cost can come from another object.
        let front = self.face_at(id, 0);
        front.is_some_and(|f| self.granted_cost_rules(id, 0, f).iter().any(marks))
            || self
                .own_definition(id)
                .and_then(|d| d.faces.first())
                .is_some_and(|f| {
                    f.abilities.iter().any(|a| match a {
                        AbilityAST::Keyword(k) if k.keyword.eq_ignore_ascii_case(mode) => {
                            super::combat::ALL_KEYWORDS
                                .expand(k)
                                .is_ok_and(|e| e.rules().into_iter().any(marks))
                        }
                        AbilityAST::Static(a) => a
                            .effects
                            .iter()
                            .any(|e| matches!(e, StaticEffect::Rule(r) if marks(r))),
                        _ => false,
                    })
                })
    }

    /// The face a cast of `id` with this face index and mode puts on the stack. Only a cast
    /// marked transformed selects the back of a nonmodal card, and it selects nothing else
    /// (CR 712.8, 712.8a, 712.8c).
    pub(super) fn spell_face(&self, id: ObjectId, index: u32, mode: &str) -> Option<&CardFaceDSL> {
        if self.casts_transformed(id, mode) {
            return self.nonmodal_back(id).filter(|_| index == 1);
        }
        self.face_at(id, index)
    }

    pub(super) fn check_action(&mut self) -> Result<(), Interrupt> {
        self.play.error.take().map_or(Ok(()), Err)
    }

    /// Whether a continuous effect could change the activated abilities of this object
    /// (CR 613.1a, 613.1d, 613.1f). If not, they are those of its faces. A card outside the
    /// battlefield can change through a resolved effect that names it
    /// (CR 611.2c) or a static grant in its current zone (CR 611.3a).
    pub(super) fn abilities_modified(&self, id: ObjectId) -> bool {
        use crate::layers::{Affected, LayerModification as M};
        let permanent = self.permanents.get(id);
        permanent.is_none_or(|p| !p.status().phased_out)
            && self.game.effects().iter().any(|(_, e)| {
                let here = match &e.affected {
                    Affected::Objects(set) => set.contains(&id),
                    Affected::Selector(fineprint_dsl::expr::ObjectSelectorAST::Filter(sel))
                        if permanent.is_none() =>
                    {
                        self.zones.object(id).is_some_and(|record| {
                            let zone = super::environment::zone(record.zone.kind());
                            matches!(zone, Zone::Hand | Zone::Graveyard | Zone::Exile)
                                && sel.zones.as_deref() == Some(&[zone])
                        })
                    }
                    _ => permanent.is_some(),
                };
                here && match &e.modification {
                    M::AddAbility(AbilityAST::Activated(_))
                    | M::GrantScavengeAtManaCost
                    | M::RemoveAllAbilities
                    | M::RemoveNonmanaAbilities
                    | M::RewriteText { .. }
                    | M::SetTextBox { .. }
                    | M::SetFullText(_)
                    | M::RemoveAbility { .. } => true,
                    M::AddAbility(AbilityAST::Keyword(k)) => {
                        activated_keywords::names_activated_keyword(&k.keyword)
                    }
                    M::RemoveKeyword(k) | M::ForbidKeyword(k) => {
                        activated_keywords::names_activated_keyword(k)
                    }
                    M::CopyValues(_)
                    | M::CopyValuesWithProvenance { .. }
                    | M::ApplyCopyExceptions(_)
                    | M::FaceDown(_)
                    | M::AddTypes { .. }
                    | M::SetTypes { .. }
                    | M::RemoveCardTypes(_)
                    | M::RemoveSubtypes(_) => true,
                    _ => false,
                }
            })
    }

    /// The abilities `id` has after the layers, or `None` where no effect changes them. `live`
    /// is its evaluation, if the caller has it.
    pub(super) fn modified_abilities(
        &self,
        id: ObjectId,
        live: Option<&crate::layers::Evaluated>,
    ) -> Option<Vec<AbilityAST>> {
        if !self.abilities_modified(id) {
            return None;
        }
        let Some(permanent) = self.permanents.get(id) else {
            return Some(Board::of(self).live_value(id)?.characteristics.abilities);
        };
        // CR 708.2. Without its layer-1b effect a face-down permanent would show its face.
        if permanent.status().face_down && !self.play.face_down_effects.contains_key(&id) {
            return Some(vec![]);
        }
        Some(match live {
            Some(v) => v.characteristics.abilities.clone(),
            None => self.combat_object(id)?.characteristics.abilities,
        })
    }

    /// The activated abilities of `id` now, except the intrinsic ones of basic land types.
    pub(super) fn activated_abilities(
        &self,
        id: ObjectId,
        live: Option<&crate::layers::Evaluated>,
    ) -> Vec<ActivatedAbilityAST> {
        let marked = self.marked_abilities(id, live);
        let listed = |(mut a, _)| {
            self.settle_copied_price(id, &mut a);
            self.add_imposed_items(id, &mut a);
            Self::list_mana_cost(&mut a);
            a
        };
        let mut listed = marked.into_iter().map(listed).collect();
        self.add_payments_with_life(id, &mut listed);
        listed
    }

    /// CR 118.8, 605.1a. Puts what rules make the mana ability `a` of `id` cost besides mana into
    /// its cost. The total cost of any other activation has it by itself.
    fn add_imposed_items(&self, id: ObjectId, a: &mut ActivatedAbilityAST) {
        if a.base.is_mana_ability != Some(true) {
            return;
        }
        let sacrifice =
            |e: &&crate::layers::RuleEntry| super::cost_laws::imposed_sacrifice(&e.modification);
        let entries = self.play.rules.entries(RuleKind::CostIncrease).iter();
        let mut entries = entries.filter(sacrifice).peekable();
        if entries.peek().is_none() {
            return;
        }
        let Some(player) = self.live_controller(id) else {
            return;
        };
        let Some(view) = crate::interp::InterpEnv::object(self, id) else {
            return;
        };
        for entry in entries {
            if entry.players.contains(&player) && self.covers(entry, &view) {
                a.cost
                    .extend(entry.modification.cost.iter().flatten().cloned());
            }
        }
    }

    /// CR 112.2. Who controls the spell `id` on the stack.
    pub(super) fn spell_controller(&self, id: ObjectId) -> Option<PlayerId> {
        let spell = self.play.stack.iter().find(|e| e.id == id)?;
        matches!(spell.kind, EntryKind::Spell(_)).then_some(spell.controller)
    }

    /// CR 118.6, 601.2b. The costs of an ability "exile a card and pay its mana cost" that `player`
    /// can choose from: the exile of a card with each name, together with its mana cost.
    fn exile_and_pay(&self, player: PlayerId, id: ObjectId, cost: &[CostAST]) -> Vec<CostAST> {
        use fineprint_dsl::expr::{SelectorFilter, ValueExpressionAST, WordRef};
        let ctx = self.linked_context(player, id);
        let Some((selector, test)) = cost.iter().find_map(|c| match c {
            CostAST::ExileFromZone {
                zone: Zone::Graveyard,
                selector: ObjectSelectorAST::Filter(filter),
                ..
            } => Some((filter, filter.predicate.as_deref()?)),
            _ => None,
        }) else {
            return vec![];
        };
        let mut prices = BTreeMap::new();
        for card in self.zones.contents(ZoneId::Graveyard(player)) {
            let Some(view) = crate::interp::InterpEnv::object(self, card) else {
                continue;
            };
            let fits = crate::interp::eval_predicate_object(self, &ctx, test, &view);
            if fits == Ok(true)
                && let Some(name) = view.characteristics.names.first()
                && let Some(mana) = view.characteristics.mana_cost.as_ref().and_then(without_x)
            {
                prices.insert(name.clone(), mana);
            }
        }
        let priced = |(name, mana): (String, _)| {
            let named = PredicateAST::HasName {
                value: WordRef::Name(name),
            };
            let exiled = CostAST::ExileFromZone {
                zone: Zone::Graveyard,
                selector: ObjectSelectorAST::Filter(SelectorFilter {
                    predicate: Some(Box::new(PredicateAST::And(vec![test.clone(), named]))),
                    ..selector.clone()
                }),
                count: Some(ValueExpressionAST::Literal(1)),
                min_total_mv: None,
            };
            CostAST::Composite {
                costs: vec![exiled, CostAST::PayMana { mana }],
            }
        };
        prices.into_iter().map(priced).collect()
    }

    /// CR 118.6, 107.3b. Puts the mana cost of the object that the price of `a` names into the cost
    /// of `a`, without its X. Without such a cost the price stays, which nobody can pay then.
    fn settle_copied_price(&self, id: ObjectId, a: &mut ActivatedAbilityAST) {
        let price = a.activation_price.as_deref();
        let Some(of) = price.and_then(|price| price.mana_cost_of.as_ref()) else {
            return;
        };
        let Some(player) = self.live_controller(id) else {
            return;
        };
        // CR 601.2b. The card that the same cost exiles is chosen with the cost. Without one there is
        // no option, and nobody can pay.
        if matches!(of, ReferenceAST::Bound { var } if var == super::payments::COST_EXILED) {
            let options = self.exile_and_pay(player, id, &a.cost);
            a.activation_price = None;
            a.cost
                .retain(|c| !matches!(c, CostAST::ExileFromZone { .. }));
            a.cost.push(CostAST::PayOneOf { options });
            return;
        }
        let ctx = self.linked_context(player, id);
        let found = crate::interp::resolve_reference(self, &ctx, of).ok();
        let Some(crate::interp::Referent::Object(of)) =
            found.and_then(|set| set.items.first().cloned())
        else {
            return;
        };
        let view = crate::interp::InterpEnv::object(self, of);
        let Some(mana) = view.and_then(|view| view.characteristics.mana_cost) else {
            return;
        };
        if let Some(mana) = without_x(&mana) {
            a.activation_price = None;
            a.cost.push(CostAST::PayMana { mana });
        }
    }

    /// Whether the activated ability offered as `name`, printed or granted, is an "equip
    /// luminary" ability (CR 702.6d, 702.6e).
    pub(super) fn equips_luminary(&self, id: ObjectId, name: &str) -> bool {
        self.marked_abilities(id, None)
            .iter()
            .any(|(a, mark)| mark.luminary && a.base.ability_id == name)
    }

    pub(super) fn activation_keyword(&self, id: ObjectId, name: &str) -> Option<&'static str> {
        self.marked_abilities(id, None)
            .into_iter()
            .find_map(|(a, mark)| {
                (a.base.ability_id == name)
                    .then_some(mark.keyword)
                    .flatten()
            })
    }

    /// Whether the activated ability offered as `name`, printed or granted, is that of `keyword`.
    pub(super) fn is_keyword_activation(&self, id: ObjectId, name: &str, keyword: &str) -> bool {
        self.marked_abilities(id, None)
            .iter()
            .any(|(a, mark)| mark.keyword == Some(keyword) && a.base.ability_id == name)
    }

    /// [`World::activated_abilities`], each with what its keyword says about it.
    fn marked_abilities(
        &self,
        id: ObjectId,
        live: Option<&crate::layers::Evaluated>,
    ) -> Vec<(ActivatedAbilityAST, activated_keywords::Mark)> {
        let Some(abilities) = self.modified_abilities(id, live) else {
            return self
                .active_faces(id)
                .into_iter()
                .flat_map(|f| activated_keywords::marked_activations(&f.abilities))
                .collect();
        };
        let mut out = activated_keywords::marked_activations(&abilities);
        out.retain(|(a, _)| intrinsic_type(&a.base.ability_id).is_none());
        // Identifiers are local to a card: a grant can repeat a printed or a granted one. The
        // first keeps it.
        let mut ids: BTreeSet<_> = out.iter().map(|(a, _)| a.base.ability_id.clone()).collect();
        let mut seen = BTreeSet::new();
        for (i, (a, _)) in out.iter_mut().enumerate() {
            if !seen.insert(a.base.ability_id.clone()) {
                let mut candidate = format!("{}.instance.{i}", a.base.ability_id);
                while !ids.insert(candidate.clone()) {
                    candidate.push('_');
                }
                a.base.ability_id = candidate;
            }
        }
        out
    }

    /// CR 305.6, 305.7. The basic land types whose intrinsic mana ability `id` has now.
    fn intrinsic_types(
        &self,
        id: ObjectId,
        live: Option<&crate::layers::Evaluated>,
    ) -> Vec<&'static str> {
        if let Some(abilities) = self.modified_abilities(id, live) {
            return abilities
                .iter()
                .filter_map(|a| match a {
                    AbilityAST::Activated(a) => intrinsic_type(&a.base.ability_id),
                    _ => None,
                })
                .collect();
        }
        self.face(id)
            .filter(|f| has_type(f, "Land"))
            .into_iter()
            .flat_map(|f| &f.subtypes)
            .filter_map(|s| BASIC_LAND_TYPES.into_iter().find(|t| t == s))
            .collect()
    }

    pub(super) fn activation(&self, object: ObjectId, id: &str) -> Option<ActivatedAbilityAST> {
        if let Some((source, a, _)) = &self.play.activating
            && *source == object
            && a.base.ability_id == id
        {
            return Some(a.clone());
        }
        self.activated_abilities(object, None)
            .into_iter()
            .find(|a| a.base.ability_id == id)
    }

    // Only for an already offered activation. Other mana abilities may
    // require additional costs or a choice of output.
    pub(in crate::api) fn intrinsic_tap(&self, object: ObjectId, id: &str) -> bool {
        id.starts_with("intrinsic:") && self.production(object, id).is_some()
    }

    /// CR 903.4. Only a complete, ordered set of the five choices, each
    /// containing precisely one unprinted color, is a leader-bound palette.
    /// Return ordinary output calls, for use after filtering.
    pub(super) fn leader_modes(
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<fineprint_dsl::effect::InstructionMode>> {
        use fineprint_dsl::{
            effect::Instruction,
            expr::{PlayerSelectorAST, ReferenceAST},
        };
        let [
            Instruction::ChooseMode {
                random: None,
                hidden: None,
                chooser: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                min: 1,
                max: 1,
                modes,
            },
        ] = a.effect.as_slice()
        else {
            return None;
        };
        let tapped = matches!(
            a.cost.as_slice(),
            [CostAST::TapSource] | [CostAST::PayMana { .. }, CostAST::TapSource]
        );
        if !tapped || modes.len() != 5 {
            return None;
        }
        // CR 106.6. One benefit for every color.
        let benefit = match modes[0].effect.as_slice() {
            [Instruction::NativeEffect(call)] => call.params.get("spellBenefit").cloned(),
            _ => None,
        };
        for (mode, color) in modes.iter().zip(["W", "U", "B", "R", "G"]) {
            let [Instruction::NativeEffect(call)] = mode.effect.as_slice() else {
                return None;
            };
            if mode.targets.is_some()
                || mode.id != color
                || call.id != "native.mana.add"
                || call.version != 1
                || call.params.len() != 2 + usize::from(benefit.is_some())
                || call.params.get("spellBenefit") != benefit.as_ref()
                || benefit.is_some() && Self::mana_benefit(call).is_none()
                || call.layers.is_some()
                || call.rule_kinds.is_some()
                || call.params.get("chosenColor").and_then(|v| v.as_str()) != Some(color)
                || !call
                    .params
                    .get("onlyLeaderColor")
                    .is_some_and(|v| v == true)
            {
                return None;
            }
        }
        let mut result = modes.clone();
        for mode in &mut result {
            if let [Instruction::NativeEffect(call)] = mode.effect.as_mut_slice() {
                call.params.remove("onlyLeaderColor");
            }
        }
        Some(result)
    }

    /// CR 903.4. The colors in the color identity of `p`'s leaders, as a mask, wherever they are.
    pub(super) fn leader_identity(&self, p: PlayerId) -> u8 {
        self.play
            .command
            .leaders
            .iter()
            .filter(|(_, owner)| **owner == p)
            .filter_map(|(card, _)| {
                let chosen = self.play.command.colors.get(card).copied();
                Some(self.defs.get(card)?.color_identity.bits() | chosen.unwrap_or(0))
            })
            .fold(0u8, |all, mask| all | mask)
    }

    /// The creature types of `p`'s leaders, in lower case, as the leaders are now (CR 205.3m).
    pub(super) fn leader_creature_types(&self, p: PlayerId) -> std::collections::BTreeSet<String> {
        use crate::interp::InterpEnv;
        let leaders = &self.play.command.leaders;
        let types: std::collections::BTreeSet<String> = leaders
            .iter()
            .filter(|(_, owner)| **owner == p)
            .filter_map(|(card, _)| self.object(self.zones.object_of_card(*card)?))
            .flat_map(|view| {
                view.characteristics
                    .subtypes
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .map(|name| name.to_ascii_lowercase())
            .collect();
        if types.is_empty() {
            return types;
        }
        self.vocabulary
            .subtypes_of("Creature")
            .map(str::to_ascii_lowercase)
            .filter(|name| types.contains(name))
            .collect()
    }

    /// The union of the player's leaders applies regardless of their zones.
    pub(super) fn leader_outputs(
        &self,
        p: PlayerId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<fineprint_dsl::effect::InstructionMode>> {
        let mut modes = Self::leader_modes(a)?;
        let colors = self.leader_identity(p);
        modes.retain(|mode| {
            fineprint_dsl::mana::Color::ALL.into_iter().any(|color| {
                color.letter().to_string() == mode.id
                    && crate::objects::color_mask(color).bits() & colors != 0
            })
        });
        Some(modes)
    }

    // Intrinsic land abilities and fixed-output mana instructions resolve immediately.
    pub(super) fn production(&self, object: ObjectId, id: &str) -> Option<Vec<ManaType>> {
        if let Some(subtype) = id.strip_prefix("intrinsic:") {
            if !self.intrinsic_types(object, None).contains(&subtype) {
                return None;
            }
            return Some(vec![match subtype {
                "Plains" => ManaType::White,
                "Island" => ManaType::Blue,
                "Swamp" => ManaType::Black,
                "Mountain" => ManaType::Red,
                "Forest" => ManaType::Green,
                _ => return None,
            }]);
        }
        let mut ability = self.activation(object, id)?;
        let mut units = Self::fixed_production(&ability).ok()?;
        if matches!(
            ability.effect.as_slice(),
            [fineprint_dsl::effect::Instruction::If { .. }]
        ) {
            let p = self.live_controller(object)?;
            let mut trial = self.clone();
            trial.permanents.set_tapped(object, true).ok()?;
            units = trial.mana_branch(p, object, &mut ability)?;
        }
        if let Some(modes) = self
            .live_controller(object)
            .and_then(|p| self.preview_mana_modes(p, object, &ability))
        {
            let controller = self.live_controller(object)?;
            // Display the largest possible quantity without committing
            // to a color. Auto-payment prices each legal branch separately.
            let mut best = Vec::new();
            for mode in &modes {
                let output = self.mode_units(controller, object, mode)?;
                if output.len() > best.len() {
                    best = output;
                }
            }
            return Some(best);
        }
        if let Some(times) = Self::mana_factor(&ability) {
            if Self::paid_mana_factor(&ability).is_some() {
                // A manual choice must precede production (CR 605.3b).
                return Some(Vec::new());
            }
            let maximum;
            let times = if let [_, CostAST::RemoveCounters { kind, .. }] = ability.cost.as_slice() {
                maximum = fineprint_dsl::expr::ValueExpressionAST::Literal(
                    self.events
                        .markers()
                        .counter(object, kind)
                        .saturating_add(Self::counter_mana_bonus(&ability)?)
                        .min((MAX_MANA_UNITS / units.len()) as i64),
                );
                &maximum
            } else {
                times
            };
            let player = self.live_controller(object)?;
            // CR 605.3b, 608.2h. The amount is counted once {T} has been paid.
            let untapped = |o: &crate::permanent::Permanent| !o.status().tapped;
            if ability.cost.contains(&CostAST::TapSource)
                && self.permanents.get(object).is_some_and(untapped)
            {
                let mut trial = self.clone();
                trial.permanents.set_tapped(object, true).ok()?;
                return trial
                    .counted_units(player, object, times, &units)
                    .map(|(units, _)| units);
            }
            return self
                .counted_units(player, object, times, &units)
                .map(|(units, _)| units);
        }
        Some(units)
    }

    // CR 605.3b, 608.2h. Resolve the condition after paying the
    // activation cost. A preview uses a private post-tap view.
    pub(super) fn mana_branch(
        &self,
        p: PlayerId,
        object: ObjectId,
        a: &mut ActivatedAbilityAST,
    ) -> Option<Vec<ManaType>> {
        use fineprint_dsl::effect::Instruction;
        let [
            Instruction::If {
                cond,
                then,
                otherwise: Some(other),
            },
        ] = a.effect.as_slice()
        else {
            return None;
        };
        let ctx = self.linked_context(p, object);
        let holds = crate::interp::eval_predicate_player(self, &ctx, cond, p).ok()?;
        a.effect = if holds { then.clone() } else { other.clone() };
        Self::fixed_production(a).ok()
    }

    pub(super) fn mana_guard(test: &fineprint_dsl::expr::PredicateAST) -> bool {
        use fineprint_dsl::expr::{PredicateAST as P, ValueExpressionAST as V};
        let public = |s: &ObjectSelectorAST| matches!(s,ObjectSelectorAST::Filter(filter) if filter.zones.as_deref()==Some(&[Zone::Battlefield]));
        // CR 607.2a. The cards that the source itself has exiled.
        let exiled = |s: &ObjectSelectorAST| {
            use fineprint_dsl::expr::ReferenceAST::Linked;
            let linked = |p: &P| {
                matches!(
                    p,
                    P::SameAs {
                        reference: Linked { .. }
                    }
                )
            };
            matches!(s, ObjectSelectorAST::Filter(filter)
                if filter.zones.as_deref() == Some(&[Zone::Exile])
                    && filter.predicate.as_deref().is_some_and(|p| linked(p)
                        || matches!(p, P::And(terms) if terms.iter().any(linked))))
        };
        let counters = |v: &V| {
            matches!(
                v,
                V::Attr {
                    reference: fineprint_dsl::expr::ReferenceAST::SelfRef,
                    attr: fineprint_dsl::expr::ObjectAttr::Counters(_),
                }
            )
        };
        let atom = |test: &P| match test {
            P::Controls {
                selector,
                player: None,
            } => public(selector),
            P::Compare { lhs, rhs, .. } => {
                // Facts about the player that every player knows.
                let known = matches!(lhs.as_ref(), V::Memory(key) if matches!(key.as_str(),
                    "controller.completedDungeon" | "controller.attackedOpponents"));
                (known
                    || counters(lhs)
                    || matches!(lhs.as_ref(),V::Count(s) if public(s) || exiled(s)))
                    && matches!(rhs.as_ref(), V::Literal(0..))
            }
            _ => false,
        };
        match test {
            P::And(terms) | P::Or(terms) => !terms.is_empty() && terms.iter().all(atom),
            P::Not(term) => atom(term),
            _ => atom(test),
        }
    }

    // CR 605.1a. Each alternative must itself be an untargeted
    // production of mana. Forbid recursion and prevent a restriction
    // from being stripped by the selection of a conditional output.
    fn guarded_units(
        a: &ActivatedAbilityAST,
        effects: &[fineprint_dsl::effect::Instruction],
    ) -> Option<Vec<ManaType>> {
        use fineprint_dsl::effect::Instruction;
        let plain = |items: &[Instruction]| {
            !items.is_empty() && items.iter().all(|item|matches!(item,
            Instruction::NativeEffect(call) if call.id=="native.mana.add" && call.params.keys().all(|k|matches!(k.as_str(),"mana"|"player"|"amount"|"chosenColor"))))
        };
        let legal = match effects {
            [Instruction::ChooseMode { modes, .. }] => modes.iter().all(|m| plain(&m.effect)),
            _ => plain(effects),
        };
        if !legal {
            return None;
        }
        let mut branch = a.clone();
        branch.effect = effects.to_vec();
        Self::fixed_production(&branch).ok()
    }

    /// CR 605.3b. For a choice of a single color the choice surrounds
    /// the repetition. All branches must quote the same expression.
    pub(super) fn mana_factor(
        a: &ActivatedAbilityAST,
    ) -> Option<&fineprint_dsl::expr::ValueExpressionAST> {
        use fineprint_dsl::effect::Instruction;
        let path = match a.effect.as_slice() {
            [Instruction::ChooseMode { modes, .. }] => modes.first()?.effect.as_slice(),
            other => other,
        };
        if let [
            Instruction::Repeat {
                times,
                with_x: None,
                ..
            },
        ] = path
        {
            Some(times)
        } else {
            None
        }
    }

    /// CR 608.2h. This quantity is unknown until exactly one specific
    /// object has been spent. Reject unbound or ambiguous memory keys.
    pub(super) fn paid_mana_factor(a: &ActivatedAbilityAST) -> Option<(&str, i64)> {
        use fineprint_dsl::expr::{MathOp, ValueExpressionAST as V};
        let (key, bonus) = match Self::mana_factor(a)? {
            V::Memory(key) => (key, 0),
            V::Math {
                op: MathOp::Add,
                lhs,
                rhs,
            } => {
                let (V::Literal(n), V::Memory(key)) = (lhs.as_ref(), rhs.as_ref()) else {
                    return None;
                };
                if !(1..=MAX_MANA_UNITS as i64).contains(n) {
                    return None;
                }
                (key, *n)
            }
            _ => return None,
        };
        let (verb, field) = key.strip_prefix("cost.object.")?.split_once('.')?;
        if !matches!(field, "power" | "toughness" | "manaValue" | "count") {
            return None;
        }
        let items = Self::mana_cost_items(a);
        if (verb, field) == ("revealed", "count") {
            let counted = |c: &&CostAST| matches!(c, CostAST::Grouped { cost, .. } if matches!(cost.as_ref(), CostAST::RevealMany { .. }));
            return (items.iter().filter(counted).count() == 1).then_some((key, bonus));
        }
        // CR 107.3a. The payment notes how many were tapped of "up to" that many.
        if (verb, field) == ("tapped", "count") {
            let counted = |c: &&CostAST| matches!(c, CostAST::Grouped { group: fineprint_dsl::ability::CostGroup::UpTo, cost } if matches!(cost.as_ref(), CostAST::TapObjects { .. }));
            if items.iter().any(|c| counted(&c)) {
                return (items.iter().filter(counted).count() == 1).then_some((key, bonus));
            }
        }
        let mut paid = items
            .iter()
            .filter(|c| !matches!(c, CostAST::TapSource | CostAST::PayMana { .. }));
        match (verb, paid.next()?, paid.next()) {
            (
                "sacrificed",
                CostAST::Sacrifice {
                    count: V::Literal(1),
                    ..
                },
                None,
            )
            | (
                "discarded",
                CostAST::Discard {
                    count: V::Literal(1),
                    ..
                },
                None,
            )
            | (
                "tapped",
                CostAST::TapObjects {
                    count: V::Literal(1),
                    ..
                },
                None,
            )
            | (
                "exiled",
                CostAST::ExileFromZone {
                    count: Some(V::Literal(1)),
                    ..
                },
                None,
            ) => Some((key, bonus)),
            _ => None,
        }
    }

    /// CR 107.3d. A counted mana output can include a fixed initial
    /// unit. Only the variable part consumes the chosen counters.
    pub(super) fn counter_mana_bonus(a: &ActivatedAbilityAST) -> Option<i64> {
        use fineprint_dsl::expr::{MathOp, ValueExpressionAST as V};
        let times = Self::mana_factor(a)?;
        match times {
            V::X => Some(0),
            V::Math {
                op: MathOp::Add,
                lhs,
                rhs,
            } if matches!(lhs.as_ref(), V::X) => match rhs.as_ref() {
                V::Literal(n) if (1..=MAX_MANA_UNITS as i64).contains(n) => Some(*n),
                _ => None,
            },
            _ => None,
        }
    }

    /// CR 605.3b. Re-evaluate public state and source
    /// counters, with the same expansion bound as direct mana production.
    pub(super) fn counted_units(
        &self,
        player: PlayerId,
        source: ObjectId,
        times: &fineprint_dsl::expr::ValueExpressionAST,
        unit: &[ManaType],
    ) -> Option<(Vec<ManaType>, usize)> {
        let ctx = self.linked_context(player, source);
        // CR 107.1b. A negative power or toughness produces no mana.
        let count =
            usize::try_from(crate::interp::eval_value(self, &ctx, times).ok()?.max(0)).ok()?;
        if unit.is_empty() || unit.len().checked_mul(count)? > MAX_MANA_UNITS {
            return None;
        }
        Some((unit.repeat(count), count))
    }

    /// The mana that the activated mana ability `a` makes, one unit per symbol. This is the only
    /// judge of such an ability, here and at registration (REQ-ING-008). It is asked very often, so
    /// the reason is only described by [`NoMana::describe`].
    pub(in crate::api) fn fixed_production(
        a: &ActivatedAbilityAST,
    ) -> Result<Vec<ManaType>, NoMana<'_>> {
        if a.base.is_mana_ability != Some(true) {
            return Err(NoMana::NotMana);
        }
        if a.is_loyalty == Some(true) {
            return Err(NoMana::Loyalty);
        }
        use fineprint_dsl::expr::{ReferenceAST::SelfRef, ValueExpressionAST::Literal};
        let items = Self::mana_cost_items(a);
        let costs: &[CostAST] = &items;
        let itself = |cost: &CostAST| {
            matches!(
                cost,
                CostAST::Sacrifice {
                    selector: ObjectSelectorAST::Ref(SelfRef),
                    count: Literal(1)
                }
            )
        };
        let chosen_counters = matches!(
            costs,
            [first,CostAST::RemoveCounters{from:ObjectSelectorAST::Ref(SelfRef),amount:fineprint_dsl::expr::ValueExpressionAST::X,..}]
            if *first==CostAST::TapSource || matches!(first,CostAST::PayMana{mana} if Self::fixed_input(mana).is_some())
        ) && Self::counter_mana_bonus(a).is_some();
        match Self::mana_cost_fault(a, chosen_counters) {
            None => {}
            Some(CostFault::Item(item)) => return Err(NoMana::Cost(item)),
            Some(CostFault::Zone) => return Err(NoMana::Zone),
        }
        if a.targets.is_some() {
            return Err(NoMana::Target);
        }
        if a.modes.is_some() {
            return Err(NoMana::Mode);
        }
        use fineprint_dsl::{
            effect::Instruction,
            expr::{PlayerSelectorAST, ReferenceAST},
        };
        if let [
            Instruction::If {
                cond,
                then,
                otherwise: Some(other),
            },
        ] = a.effect.as_slice()
        {
            if *costs != [CostAST::TapSource] || !Self::mana_guard(cond) {
                return Err(NoMana::Mode);
            }
            let first = Self::guarded_units(a, then).ok_or(NoMana::Mode)?;
            let second = Self::guarded_units(a, other).ok_or(NoMana::Mode)?;
            return Ok(if first.len() > second.len() {
                first
            } else {
                second
            });
        }
        match Self::own_output(a) {
            // Known only once the costs are paid.
            Some(OwnOutput::Made(_)) => return Ok(Vec::new()),
            Some(OwnOutput::For(_, plain)) => {
                let plain = [Instruction::NativeEffect(plain)];
                return Self::fixed_units(&plain)
                    .map_err(|_| NoMana::Output(a.effect.first(), "has invalid mana parameters"));
            }
            None => {}
        }
        if Self::land_output_set(a) || Self::color_output_set(a) {
            // CR 106.7. Only the live state can supply the eligible
            // types. Do not assume any one of them is available.
            return Ok(Vec::new());
        }
        if let Some(modes) = Self::leader_modes(a) {
            return Self::fixed_units(&modes[0].effect).map_err(|_| NoMana::Mode);
        }
        let (effects, _) = Self::mana_instructions(a);
        let factor = Self::mana_factor(a);
        if let Some(times) = factor {
            use fineprint_dsl::expr::{ObjectAttr, ValueExpressionAST};
            let count = match times {
                ValueExpressionAST::X | ValueExpressionAST::Math { .. } => chosen_counters,
                ValueExpressionAST::Count(selector)
                | ValueExpressionAST::Distinct { selector, .. }
                | ValueExpressionAST::Aggregate { selector, .. } => {
                    matches!(selector.as_ref(),ObjectSelectorAST::Filter(f) if matches!(f.zones.as_deref(),Some([Zone::Battlefield] | [Zone::Graveyard])))
                }
                ValueExpressionAST::PlayerAttr {
                    reference: ReferenceAST::Controller,
                    attr: fineprint_dsl::expr::PlayerAttr::Devotion(colors),
                } => !colors.is_empty() && colors.iter().all(|color| matches!(color,
                    fineprint_dsl::expr::WordRef::Name(color_word) if matches!(color_word.as_str(), "white"|"blue"|"black"|"red"|"green")
                )),
                ValueExpressionAST::PlayerAttr {
                    reference: ReferenceAST::Controller,
                    attr: fineprint_dsl::expr::PlayerAttr::Life,
                } => true,
                ValueExpressionAST::Memory(key) => matches!(
                    key.as_str(),
                    "source.counters" | "controller.basicLandTypes"
                        | "controller.totalPower"
                        | "controller.greatestPower"
                        | "controller.partySize"
                        | "controller.attackedOpponents"
                ),
                ValueExpressionAST::History(history) => {
                    use fineprint_dsl::expr::HistoryQuery;
                    matches!(
                        history.as_ref(),
                        HistoryQuery::CardsDrawnThisTurn {
                            player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                        } | HistoryQuery::LifeGainedThisTurn {
                            player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                        } | HistoryQuery::LifeLostThisTurn {
                            player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                        }
                    )
                }
                ValueExpressionAST::Attr {
                    reference: ReferenceAST::SelfRef,
                    attr: ObjectAttr::Counters(_) | ObjectAttr::Power | ObjectAttr::Toughness,
                } => true,
                _ => false,
            };
            let tapping = matches!(
                costs,
                [CostAST::TapSource]
                    | [CostAST::PayMana { .. }]
                    | [CostAST::PayMana { .. }, CostAST::TapSource]
            );
            // CR 608.2h. Sacrificing the source locks exactly its own
            // pre-departure attributes, not a count over a changed board.
            let sacrificed_source = matches!(
                costs, [cost] | [CostAST::TapSource, cost] if itself(cost)
            ) && matches!(
                times,
                ValueExpressionAST::Attr {
                    reference: SelfRef,
                    ..
                }
            );
            if ((!tapping && !chosen_counters && !sacrificed_source) || !count)
                && Self::paid_mana_factor(a).is_none()
            {
                return Err(NoMana::Output(
                    effects.first(),
                    "has unsupported repeat production",
                ));
            }
        }
        // A repeated choice can distribute the quantity across colors.
        // In contrast, a repeated branch produces only the one chosen color.
        let distributed = matches!(effects,[Instruction::Repeat { body, .. }] if matches!(body.as_slice(),[Instruction::ChooseMode {..}]));
        let effects = if distributed {
            let [Instruction::Repeat { body, .. }] = effects else {
                return Err(NoMana::Mode);
            };
            if factor.is_none() {
                return Err(NoMana::Mode);
            }
            body.as_slice()
        } else if let [Instruction::Repeat { body, .. }] = effects {
            if factor.is_none()
                || !matches!(body.as_slice(),[Instruction::NativeEffect(call)] if call.id=="native.mana.add" && !call.params.contains_key("onlyChosenColor"))
            {
                return Err(NoMana::Output(
                    effects.first(),
                    "has unsupported repeat production",
                ));
            }
            let units = Self::fixed_units(body)?;
            if chosen_counters && units.len() != 1 {
                return Err(NoMana::Output(
                    effects.first(),
                    "requires one unit per counter",
                ));
            }
            return Ok(units);
        } else {
            effects
        };
        if let [
            Instruction::ChooseMode {
                random: None,
                hidden: None,
                chooser: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                min: 1,
                max: 1,
                modes,
            },
        ] = effects
        {
            // Only fixed, untargeted outputs with the same spending rule
            // qualify. The availability estimate uses the largest branch.
            let mut best = Vec::new();
            let mut restriction = None;
            for mode in modes {
                if mode.targets.is_some() {
                    return Err(NoMana::Target);
                }
                let output = match (factor, mode.effect.as_slice()) {
                    (None, effects) => Self::mode_mana(effects),
                    (Some(_), [Instruction::NativeEffect(_)]) if distributed => {
                        mode.effect.as_slice()
                    }
                    (
                        Some(expected),
                        [
                            Instruction::Repeat {
                                times,
                                body,
                                with_x: None,
                            },
                        ],
                    ) if !distributed && times == expected && body.len() == 1 => body.as_slice(),
                    _ => return Err(NoMana::Mode),
                };
                let Some(Instruction::NativeEffect(call)) = output.first() else {
                    return Err(NoMana::Mode);
                };
                if call.id == "native.mana.reveal_top"
                    || call.params.contains_key("onlyChosenColor")
                    || factor.is_some() && call.id != "native.mana.add"
                {
                    return Err(NoMana::Mode);
                }
                let units = Self::fixed_units(output)?;
                if factor.is_some() && units.len() != 1 {
                    return Err(NoMana::Mode);
                }
                let current = (
                    Self::mana_restriction(call, false).map_err(|_| NoMana::Mode)?,
                    Self::mana_benefit(call),
                );
                if restriction
                    .replace(current.clone())
                    .is_some_and(|prior| prior != current)
                {
                    return Err(NoMana::Mode);
                }
                if units.len() > best.len() {
                    best = units;
                }
            }
            return if best.is_empty() {
                Err(NoMana::Mode)
            } else {
                Ok(best)
            };
        }
        Self::fixed_units(effects)
    }

    pub(super) fn fixed_units(
        effect: &[fineprint_dsl::effect::Instruction],
    ) -> Result<Vec<ManaType>, NoMana<'_>> {
        let mut units = Vec::new();
        let mut restriction = None;
        for instruction in effect {
            let refuse = |why| NoMana::Output(Some(instruction), why);
            let unknown = refuse("is no fixed production of mana");
            let fineprint_dsl::effect::Instruction::NativeEffect(n) = instruction else {
                return Err(unknown);
            };
            let output = n.mana_production().ok_or(unknown)?;
            // CR 106.3. The entry choice fixes every unit. A later
            // unit cannot switch colors or remove the choice gate.
            if (n.params.contains_key("onlyChosenColor")
                || matches!(effect.first(), Some(fineprint_dsl::effect::Instruction::NativeEffect(first))
                    if first.params.contains_key("onlyChosenColor")))
                && effect.first() != Some(instruction)
            {
                return Err(refuse("requires a single stored color"));
            }
            // CR 106.6. The planner models one restriction for an entire output.
            let current = (
                Self::mana_restriction(n, false)
                    .map_err(|_| refuse("has invalid mana parameters"))?,
                Self::mana_benefit(n),
            );
            if restriction
                .replace(current.clone())
                .is_some_and(|prior| prior != current)
            {
                return Err(refuse("has inconsistent spending restrictions"));
            }
            if n.id == "native.mana.reveal_top" && effect.len() != 1 {
                return Err(refuse("must be the only instruction"));
            }
            // This adapter only services fixed production paid to the controller.
            // Reveal production is a potential unit until activation, never a peek.
            if let Some(player) = n.params.get("player")
                && player != &serde_json::json!({"ref":"CONTROLLER"})
            {
                return Err(refuse("can only add mana for the controller"));
            }
            let symbols = output.symbols.symbols();
            // Keep the expanded output bounded even for untrusted native parameters.
            let amount = usize::try_from(output.amount.get())
                .ok()
                .filter(|amount| {
                    symbols
                        .len()
                        .checked_mul(*amount)
                        .and_then(|n| n.checked_add(units.len()))
                        .is_some_and(|n| n <= MAX_MANA_UNITS)
                })
                .ok_or(refuse("adds too much mana"))?;
            for symbol in (0..amount).flat_map(|_| symbols) {
                use fineprint_dsl::mana::ManaSymbol;
                units.push(match symbol {
                    ManaSymbol::Colored(c) => ManaType::from_color(*c),
                    ManaSymbol::Colorless => ManaType::Colorless,
                    _ => return Err(unknown),
                });
            }
        }
        if units.is_empty() {
            return Err(NoMana::Output(None, "is missing"));
        }
        Ok(units)
    }

    /// The mana abilities that `p` can activate. While an effect lets `p` use only lands, those of
    /// other objects aren't there (CR 101.2).
    pub(super) fn mana_abilities(&self, p: PlayerId) -> Vec<(ObjectId, String)> {
        let mut all = self.every_mana_ability(p);
        if self.play.control.only_land_mana(p) {
            all.retain(|(id, _)| {
                crate::interp::InterpEnv::object(self, *id).is_some_and(|o| {
                    o.zone == Zone::Battlefield
                        && o.controller == Some(p)
                        && o.characteristics.card_types.contains("Land")
                })
            });
        }
        all
    }

    fn every_mana_ability(&self, p: PlayerId) -> Vec<(ObjectId, String)> {
        let mut out = Vec::new();
        let ids = self.permanents.ids();
        let layers = self.game.effects();
        let mut evaluated = (!layers.is_empty()).then(|| {
            let board = Board::of(self);
            crate::layers::evaluate_listed(layers, &GameEnvironment::new(&self.game, &board), &ids)
        });
        for id in ids {
            let Some(perm) = self.permanents.get(id) else {
                continue;
            };
            let Some(face) = self.face(id) else { continue };
            if perm.status().phased_out {
                continue;
            }
            let modified = self.abilities_modified(id);
            if perm.status().face_down && !modified {
                continue;
            }
            if !modified
                && !has_type(face, "Land")
                && !face.abilities.iter().any(|a| match a {
                    AbilityAST::Activated(_) => true,
                    AbilityAST::Keyword(k) => {
                        activated_keywords::names_activated_keyword(&k.keyword)
                    }
                    _ => false,
                })
            {
                continue;
            }
            let live = evaluated
                .as_mut()
                .and_then(|m| m.remove(&id).or_else(|| self.combat_object(id)));
            let controller = live
                .as_ref()
                .map_or_else(|| self.live_controller(id), |v| v.controller);
            let creature = live.as_ref().map_or_else(
                || has_type(face, "Creature"),
                |v| v.characteristics.card_types.contains("Creature"),
            );
            // CR 605.3a. A rule can let a player tap what others control for mana.
            let anothers = controller != Some(p);
            let tapping = !anothers || self.may_tap_anothers(p, id);
            // CR 602.2. An ability can say itself that other players may activate it.
            let open = |a: &ActivatedAbilityAST| {
                a.base.is_mana_ability == Some(true) && a.activators.is_some()
            };
            if !tapping
                && !face
                    .abilities
                    .iter()
                    .any(|a| matches!(a, AbilityAST::Activated(a) if open(a)))
            {
                continue;
            }
            for s in self.intrinsic_types(id, live.as_ref()) {
                let name = format!("intrinsic:{s}");
                if tapping
                    && !perm.status().tapped
                    && self.mana_input_available(p, id, &name, None)
                    && (!creature
                        || self.activation_haste(p, id)
                        || perm.controlled_continuously_since_start_of(
                            self.play.turns.get(&p).copied().unwrap_or_default(),
                        ))
                {
                    out.push((id, name));
                }
            }
            for a in self.activated_abilities(id, live.as_ref()) {
                let name = &a.base.ability_id;
                if anothers && !open(&a) && !(tapping && Self::only_taps(&a)) {
                    continue;
                }
                // CR 107.6. A {Q} can untap the source for its {T}.
                if (!perm.status().tapped
                    || !a.cost.contains(&CostAST::TapSource)
                    || a.cost.contains(&CostAST::UntapSource))
                    && Self::fixed_production(&a).is_ok()
                    && self.matches_stored_color(id, &a)
                    && self.mana_input_available(p, id, &a.base.ability_id, Some(&a))
                    && casting::check_activation(
                        &CastRequest {
                            caster: p,
                            object: id,
                            kind: CastKind::Ability {
                                ability_id: name.clone(),
                            },
                        },
                        &self.facts(p, id, &a),
                    )
                    .is_none()
                {
                    out.push((id, name.clone()));
                }
            }
        }
        // CR 113.6b, 602.2. Only self-exile costs with an explicit
        // matching zone qualify. Never inspect another player's hand.
        for (origin, kind) in [
            (ZoneId::Hand(p), Zone::Hand),
            (ZoneId::Graveyard(p), Zone::Graveyard),
        ] {
            for id in self.zones.contents(origin) {
                if !self.face(id).is_some_and(|f|f.abilities.iter().any(|a|
                    matches!(a,AbilityAST::Activated(a) if a.base.is_mana_ability==Some(true) && a.base.functions_in.as_deref()==Some(&[kind])))) {
                    continue;
                }
                for a in self.activated_abilities(id, None) {
                    if a.base.functions_in.as_deref() == Some(&[kind])
                        && Self::leaves_by_cost(&a.cost, kind)
                        && Self::fixed_production(&a).is_ok()
                        && self.matches_stored_color(id, &a)
                        && self.mana_input_available(p, id, &a.base.ability_id, Some(&a))
                        && casting::check_activation(
                            &CastRequest {
                                caster: p,
                                object: id,
                                kind: CastKind::Ability {
                                    ability_id: a.base.ability_id.clone(),
                                },
                            },
                            &self.facts(p, id, &a),
                        )
                        .is_none()
                    {
                        out.push((id, a.base.ability_id));
                    }
                }
            }
        }
        // CR 114.4, 605.3a. The mana abilities of emblems.
        for id in self.zones.contents(ZoneId::Command) {
            let own = self.zones.object(id).is_some_and(|o| o.owner == p);
            let makes = |a: &AbilityAST| {
                matches!(a, AbilityAST::Activated(a) if a.base.is_mana_ability == Some(true)
                    && a.base.functions_in.as_deref() == Some(&[Zone::Command]))
            };
            if !own || !self.face(id).is_some_and(|f| f.abilities.iter().any(makes)) {
                continue;
            }
            for a in self.activated_abilities(id, None) {
                let name = a.base.ability_id.clone();
                if makes(&AbilityAST::Activated(a.clone()))
                    && Self::fixed_production(&a).is_ok()
                    && self.mana_input_available(p, id, &name, Some(&a))
                    && casting::check_activation(
                        &CastRequest {
                            caster: p,
                            object: id,
                            kind: CastKind::Ability {
                                ability_id: name.clone(),
                            },
                        },
                        &self.facts(p, id, &a),
                    )
                    .is_none()
                {
                    out.push((id, name));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    pub(super) fn available_pool(&self, p: PlayerId, exclude: Option<ObjectId>) -> ManaPool {
        let listeners = self.mana_listeners();
        let mut pool = self.mana_pool(p).clone();
        // CR 118.3, 605.3a. One source can be tapped for mana once and then sacrificed for mana
        // by another ability, unless one ability does both.
        let mut largest = BTreeMap::new();
        for (id, a) in self.available_mana_abilities(p) {
            let ability = self.activation(id, &a);
            if Some(id) != exclude
                && self.pays_automatically(p, id, &a, ability.as_ref())
                && let Some(units) = self.production(id, &a)
            {
                let taps = ability
                    .as_ref()
                    .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
                let [tap, sacrifice, both]: &mut [Vec<_>; 3] = largest.entry(id).or_default();
                let best = match (taps, self.mana_ability_uses_up_source(p, id, &a)) {
                    (true, true) => both,
                    (false, true) => sacrifice,
                    (_, false) => tap,
                };
                let units = self.output_law(id, taps).apply(units);
                let extra =
                    Self::triggered_preview(&listeners, id, taps, &units).unwrap_or_default();
                if units.len() + extra.len() > best.len() {
                    let snow = self.is_snow(id);
                    let origins = self.mana_origins(id);
                    let restriction = self.output_restriction(id, &a);
                    let benefit = self
                        .activation(id, &a)
                        .as_ref()
                        .and_then(Self::output_benefit);
                    *best = units
                        .into_iter()
                        .map(|kind| {
                            let unit = ManaUnit::new(kind, id);
                            let unit = if let Some(b) = benefit.clone() {
                                unit.with_rider(Self::bind_benefit(b, p))
                            } else {
                                unit
                            };
                            let mut unit = if snow { unit.snow() } else { unit };
                            unit.riders.extend(origins.iter().cloned());
                            match &restriction {
                                Some(r) => unit.restricted(r.clone()),
                                None => unit,
                            }
                        })
                        .chain(extra)
                        .collect();
                }
            }
        }
        for [mut units, sacrifice, both] in largest.into_values() {
            units.extend(sacrifice);
            if both.len() > units.len() {
                units = both;
            }
            for t in units {
                pool.add(t);
            }
        }
        pool
    }

    pub(super) fn move_card(
        &mut self,
        object: ObjectId,
        to: ZoneKind,
        controller: Option<PlayerId>,
        cause: ZoneChangeCause,
    ) -> Result<ObjectId, Interrupt> {
        let card = self
            .zones
            .object(object)
            .ok_or_else(|| failure("missing card".into()))?
            .card;
        let to = if self.play.command.signatures.contains_key(&card) && to != ZoneKind::Stack {
            ZoneKind::Command
        } else {
            to
        };
        self.execute_one(GameEvent::ZoneChange {
            object,
            request: MoveRequest {
                controller,
                ..MoveRequest::new(to)
            },
            cause,
        })?;
        self.zones
            .object_of_card(card)
            .ok_or_else(|| failure("missing destination object".into()))
    }

    pub(super) fn put_onto_battlefield(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        object: ObjectId,
    ) -> Result<bool, Interrupt> {
        let report = crate::effects::EffectHost::emit(
            self,
            choices,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request: MoveRequest {
                    controller: Some(p),
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            }]),
        )?;
        Ok(report
            .executed
            .iter()
            .flat_map(|batch| &batch.events)
            .any(|event| {
                matches!(event.outcome, crate::events::Outcome::ZoneChange(m)
                if m.old == object && m.to == ZoneId::Battlefield)
            }))
    }

    pub(super) fn perform(
        &mut self,
        p: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.reversing(|w| w.perform_action(p, action, choices))
    }

    /// CR 116.2a, 305.2a, 614.6, 712.9. Plays a land with the chosen face up. A skipped or
    /// redirected movement never puts this land onto the battlefield.
    pub(super) fn play_land(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        object: ObjectId,
        face_index: u32,
    ) -> Result<(), Interrupt> {
        if face_index == 1 {
            self.play.play_back = Some(object);
        }
        let origin = self.zones.object(object).map(|o| (o.card, o.zone));
        let outer = self.play.hooks.playing_land.replace(object);
        let entered = self.put_onto_battlefield(choices, p, object);
        self.play.hooks.playing_land = outer;
        self.play.play_back = None;
        if entered? {
            *self.play.lands.entry(p).or_default() += 1;
            if let Some((card, from)) = origin
                && let Some(land) = self.zones.object_of_card(card)
            {
                self.land_played(p, object, land, from)?;
            }
        }
        Ok(())
    }

    fn perform_action(
        &mut self,
        p: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.play.costs = self.play.rules.cost_stages(p);
        match action {
            ChoiceResponse::PlayLand { object, face_index } => {
                let spent = self.spent_grant(choices, p, *object, None)?;
                let limited = if spent.is_none() {
                    self.limited_land(p, *object)
                } else {
                    None
                };
                let then = (limited.as_ref()).and_then(|key| self.follow_up_of(key));
                let card = self.zones.object(*object).map(|o| o.card);
                let played = self.play.lands.get(&p).copied();
                if self.tapped_by_grant(p, *object, None) {
                    self.with_tapped_entries(BTreeSet::from([*object]), |w| {
                        w.play_land(choices, p, *object, *face_index)
                    })?;
                } else {
                    self.play_land(choices, p, *object, *face_index)?;
                }
                self.spend_grant(p, spent);
                if let Some(key) = &limited
                    && self.play.lands.get(&p).copied() != played
                {
                    self.play.use_cast_permission(key);
                    self.refresh_rules()?;
                    let land = card.and_then(|card| self.zones.object_of_card(card));
                    if let Some(land) = land.filter(|id| self.permanents.get(*id).is_some()) {
                        self.after_limited_play(choices, then, land)?;
                    }
                }
            }
            ChoiceResponse::InitiateCast {
                object,
                face_index,
                cast_mode,
            } => {
                let req = CastRequest {
                    caster: p,
                    object: *object,
                    kind: CastKind::Spell {
                        face_index: *face_index,
                        cast_mode: cast_mode.clone(),
                    },
                };
                self.cast(&req, choices)?;
            }
            ChoiceResponse::Activate { object, ability_id } => {
                if self.production(*object, ability_id).is_some() {
                    let first = choices.next_request_id();
                    let paid =
                        self.activate_mana_atomically(choices, p, *object, ability_id, None)?;
                    if paid.is_err() {
                        if choices.next_request_id() == first {
                            return Err(refused(choices, "the mana ability can't be activated"));
                        }
                        // CR 734.1. No answer to a later question could make it legal.
                        self.play.reversed = true;
                    }
                } else {
                    let req = CastRequest {
                        caster: p,
                        object: *object,
                        kind: CastKind::Ability {
                            ability_id: ability_id.clone(),
                        },
                    };
                    self.play.costs = self.spell_stages(&req, *object);
                    self.play.own_symbols = self.request_symbols(&req);
                    // CR 113.7a, 602.2a. The ability no longer depends on its source.
                    let previous = self.play.activating.take();
                    self.play.activating = self.activation_with_key(*object, ability_id);
                    let cycling = self.begin_cycling(*object, ability_id);
                    // CR 608.2h. The cost can remove what the source is attached to.
                    let host = crate::interp::InterpEnv::attached_to(self, *object);
                    let saved_paid = self.play.hooks.activation_paid.replace((0, false, 0));
                    let outcome = casting::activate_with(
                        self,
                        choices,
                        &req,
                        Some(World::default_cost),
                        Some(World::default_symbols),
                    );
                    self.play.hooks.activation_paid = saved_paid;
                    self.play.own_symbols = None;
                    match outcome? {
                        ActivateOutcome::Activated {
                            stack_object,
                            proposal,
                            ..
                        } => {
                            self.finish_entry(&req, stack_object, &proposal)?;
                            self.note_chosen_modes(&req, stack_object);
                            self.note_moved_source(stack_object, *object);
                            self.note_host(stack_object, host);
                        }
                        ActivateOutcome::RolledBack(_) => self.play.reversed = true,
                        // Nothing was asked yet, so the refused answer is the action itself.
                        ActivateOutcome::Refused { .. } | ActivateOutcome::NotStarted { .. } => {
                            return Err(refused(choices, "the ability can't be activated"));
                        }
                    }
                    self.play.activating = previous;
                    self.play.cycling = cycling;
                }
            }
            ChoiceResponse::SpecialAction { kind, object } => {
                self.special(p, *object, kind, choices)?
            }
            _ => return Err(misplaced(action.wire_name())),
        }
        self.check_action()
    }

    // CR 723.3c: permission follows the controller at announcement.
    fn prepared_cast_source(&self, id: ObjectId, caster: PlayerId) -> Option<ObjectId> {
        use crate::layouts::actions::{PrepareCopyState, can_cast_prepare_copy};
        use crate::memory::CharacteristicsProvider;
        let copy = self.zones.object(id)?;
        let source = self.events.markers().prepared_source(copy.card, id)?;
        let permanent = self.permanents.get(source)?;
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let provider = LayeredProvider::new(self.game.effects(), &env);
        let state = PrepareCopyState {
            source,
            source_on_battlefield: !permanent.status().phased_out,
            source_prepared: permanent
                .designations()
                .contains_key(crate::layouts::PREPARED_DESIGNATION),
            source_controller: provider
                .controller(source)
                .unwrap_or_else(|| permanent.controller()),
            copy_zone: copy.zone.kind(),
        };
        can_cast_prepare_copy(&state, caster).ok()?;
        Some(source)
    }

    // CR 601.3b-d. An independent timing permission suffices even for
    // a card with an optional additional cost that would also grant flash.
    pub(super) fn timing_permission(&self, p: PlayerId, object: ObjectId) -> bool {
        self.zones.object(object).is_some_and(|record| {
            crate::actions::cast_timing_allows(
                self,
                p,
                super::environment::zone(record.zone.kind()),
                object,
            )
        })
    }

    /// CR 107.3a. The greatest X for which the timing permission `rule` of the spell applies.
    fn flash_x(&self, req: &CastRequest, rule: &RuleModification) -> Option<u64> {
        let value = serde_json::from_value(rule.params.get("xMax")?.clone()).ok();
        let ctx = super::environment::context(req.caster, req.object);
        let n = value.and_then(|v: fineprint_dsl::expr::ValueExpressionAST| {
            crate::interp::eval_value(self, &ctx, &v).ok()
        });
        Some(n.and_then(|n| u64::try_from(n).ok()).unwrap_or(0))
    }

    // CR 601.3b-d. Re-read the conditional permission on the face being
    // proposed. This confers timing, never permission to cast from a zone.
    fn own_flash(&self, req: &CastRequest) -> Vec<RuleModification> {
        let CastKind::Spell {
            cast_mode,
            face_index,
        } = &req.kind
        else {
            return vec![];
        };
        if super::resolve::face_down_cast(req).is_some() || cast_mode == "PLOT" {
            return vec![];
        }
        let grants = |r: &RuleModification| {
            r.kind == RuleKind::TimingPermission
                && r.params.get("action").is_some_and(|v| v == "CAST")
                && r.params.get("timing").is_some_and(|v| v == "INSTANT")
                && r.params
                    .get("objects")
                    .is_some_and(|v| v.get("ref").is_some_and(|v| v == "SELF"))
        };
        if cast_mode == "ALTERNATIVE" {
            let own = self.announcement_rules(req, *face_index, cast_mode);
            let timed = |r: &RuleModification| grants(r) || Self::times_itself(r);
            return own.into_iter().filter(timed).collect();
        }
        if !self.spell_face(req.object,*face_index,cast_mode).is_some_and(|f|f.abilities.iter().any(|a|
            matches!(a,AbilityAST::Static(s) if s.effects.iter().any(|e|matches!(e,StaticEffect::Rule(r) if grants(r))))
        )){
            return vec![];
        }
        self.spell_rules(req.object, *face_index, cast_mode)
            .into_iter()
            .filter(grants)
            .collect()
    }

    // CR 118.9a, 601.2b. Non-keyword alternatives confer no casting permission.
    // Their costs are selected by index during the ordinary announcement.
    pub(super) fn printed_alternative(rule: &RuleModification) -> bool {
        rule.kind == RuleKind::AltCostGrant
            && rule
                .params
                .get("keyword")
                .is_some_and(|v| v == "ALTERNATIVE")
            && (rule.params.len() == 1 || rule.params.len() == 2 && Self::times_itself(rule))
            && rule.cost.as_ref().is_some_and(|c| !c.is_empty())
    }

    /// CR 601.3b, 118.9. Whether a cast for the alternative cost `rule` has the timing of flash.
    pub(super) fn times_itself(rule: &RuleModification) -> bool {
        rule.kind == RuleKind::AltCostGrant
            && rule.params.get("timing").is_some_and(|v| v == "INSTANT")
    }

    /// Whether `rule` is an alternative cost that casts in `mode` pay (CR 118.9).
    fn prices_mode(rule: &RuleModification, mode: &str) -> bool {
        rule.kind == RuleKind::AltCostGrant && rule.params.get("keyword").is_some_and(|k| k == mode)
    }

    /// CR 118.9. The cast modes of the alternative costs of `object`. One bound to certain
    /// zones counts only if `from` is one of them.
    fn alternative_modes(
        &self,
        player: PlayerId,
        registry: &crate::keywords::KeywordRegistry,
        object: ObjectId,
        from: Option<&str>,
    ) -> Vec<&'static str> {
        let mut modes: Vec<_> = self
            .cost_rules(object, 0)
            .into_iter()
            .chain(
                self.cost_rules(object, 1)
                    .into_iter()
                    .filter(Self::printed_alternative),
            )
            .filter(|rule| {
                rule.kind == RuleKind::AltCostGrant
                    && rule.params.get("from").is_none_or(|v| {
                        v.as_array()
                            .is_some_and(|zs| zs.iter().any(|z| from.is_some_and(|f| z == f)))
                    })
            })
            .filter_map(|rule| {
                let id = rule.params.get("keyword")?.as_str()?;
                if Self::printed_alternative(&rule) {
                    return Some("ALTERNATIVE");
                }
                (id == "MORPH"
                    || crate::keywords::cost_kind(id)
                        == Some(crate::keywords::CostKind::Alternative))
                .then(|| registry.get(id).map(|m| m.id))?
            })
            .collect();
        if !modes.contains(&"ALTERNATIVE")
            && (0..=1).any(|index| !self.granted_alternatives(player, object, index).is_empty())
        {
            modes.push("ALTERNATIVE");
        }
        modes
    }

    /// CR 401.2, 401.5. The top card of the library of `p`, if `p` knows it. Nobody is offered a
    /// card they have not seen.
    fn library_top_seen(&self, p: PlayerId) -> Option<ObjectId> {
        let known = self.play.knowledge.position_known(&self.zones, p, p);
        known.get(&0).copied()
    }

    /// Rebuilds the rules in force. A player with a permission to cast spells or play lands from
    /// their library may look at its top card, and does: it counts as seen while it stays where
    /// it is. Callers are never in the middle of a cast, an activation or a land play, so the
    /// next card stays unknown until that is finished (CR 401.5).
    pub(super) fn refresh_rules(&mut self) -> Result<(), Interrupt> {
        self.settle_emblem_makers();
        self.end_grants_off_the_top();
        self.play.rules = self.live_rules()?;
        self.note_wither();
        self.note_bottom_draws();
        self.note_locked_counters();
        let players = self.zones.players();
        let tops = |w: &World| -> Vec<_> {
            let players = w.zones.players().into_iter();
            players.map(|p| w.revealed_library_top(p)).collect()
        };
        let before = tops(self);
        for &p in &players {
            let reveal = |action: &str| {
                self.play
                    .rules
                    .applying(RuleKind::ZoneRule, p)
                    .any(|e| e.action() == Some(action))
            };
            if super::reveal_windows::shows_hand(&self.play.rules, p) {
                for card in self.zones.contents(ZoneId::Hand(p)) {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, card)
                        .map_err(|e| failure(format!("revealed hand: {e:?}")))?;
                }
            }
            let public = reveal("REVEAL_TOP");
            self.reveal_top(p, public)?;
            if !public
                && (!Self::looks_at_library_top(&self.play.rules, p)
                    || self.library_top_seen(p).is_some())
            {
                continue;
            }
            if let Some(&top) = self.library(p).first() {
                for &viewer in &players {
                    if public || viewer == p {
                        self.play
                            .knowledge
                            .set_position_known(&self.zones, viewer, p, 0, top)
                            .map_err(|e| failure(format!("library top: {e:?}")))?;
                    }
                }
            }
        }
        self.show_single_cards(&players)?;
        // CR 406.3. "You may look at cards exiled with this", with the permission to play them.
        let mut looks = vec![];
        for id in self.zones.contents(ZoneId::Exile) {
            if !self.zones.object(id).is_some_and(|o| o.face_down) {
                continue;
            }
            for &p in &players {
                let shown = [
                    RuleKind::CastPermission,
                    RuleKind::PlayPermission,
                    RuleKind::ZoneRule,
                ]
                .into_iter()
                .flat_map(|kind| self.play.rules.applying(kind, p))
                .filter(|e| {
                    looks_at_exiled(&e.modification)
                        || e.modification.kind != RuleKind::ZoneRule
                            && e.modification
                                .params
                                .get("faceDown")
                                .is_some_and(|v| *v == true)
                })
                .any(|e| {
                    let e = &*entry_for(e, p);
                    if e.modification
                        .params
                        .get("objects")
                        .is_some_and(names_owned_links)
                    {
                        let mut ctx = Self::rule_context(e);
                        self.install_links(&mut ctx);
                        let test = (e.modification.params.get("objects"))
                            .and_then(|raw| serde_json::from_value(raw.clone()).ok());
                        return test
                            .zip(crate::interp::InterpEnv::object(self, id))
                            .is_some_and(|(test, card)| {
                                crate::interp::eval_predicate_object(self, &ctx, &test, &card)
                                    == Ok(true)
                            });
                    }
                    let mut ctx = Self::rule_context(e);
                    self.install_links(&mut ctx);
                    e.modification
                        .params
                        .get("objects")
                        .and_then(|raw| serde_json::from_value(raw.clone()).ok())
                        .is_some_and(|r: fineprint_dsl::expr::ReferenceAST| {
                            crate::interp::resolve_reference(self, &ctx, &r).is_ok_and(|found| {
                                found.items.contains(&crate::interp::Referent::Object(id))
                            })
                        })
                });
                if shown && self.play.knowledge.can_identify(&self.zones, p, id) != Ok(true) {
                    looks.push((p, id));
                }
            }
        }
        for (p, id) in looks {
            self.play
                .knowledge
                .grant_look(&self.zones, id, p)
                .map_err(|e| failure(format!("exiled card: {e:?}")))?;
        }
        // CR 708.5. A permission to look at the face-down creatures of others.
        if self
            .play
            .rules
            .entries(RuleKind::ZoneRule)
            .iter()
            .any(looks_at_permanents)
        {
            let hidden: Vec<_> = self
                .zones
                .contents(ZoneId::Battlefield)
                .into_iter()
                .filter(|&id| self.zones.object(id).is_some_and(|o| o.face_down))
                .collect();
            let mut looks = vec![];
            for id in hidden {
                for &p in &players {
                    let shown = self
                        .play
                        .rules
                        .applying(RuleKind::ZoneRule, p)
                        .filter(|e| looks_at_permanents(e))
                        .any(|e| self.combat_selects(e, "objects", id));
                    if shown && self.play.knowledge.can_identify(&self.zones, p, id) != Ok(true) {
                        looks.push((p, id));
                    }
                }
            }
            for (p, id) in looks {
                self.play
                    .knowledge
                    .grant_permanent_look(&self.zones, id, p)
                    .map_err(|e| failure(format!("face-down permanent: {e:?}")))?;
            }
        }
        self.follow_open_zones()?;
        // CR 611.3a. A permanent can have the activated abilities of a revealed top card.
        if tops(self) != before
            && self.uses_text(&["GAIN_ACTIVATIONS", crate::layers::statics::REVEALED_TOP])
        {
            self.refresh_counts()?;
        }
        Ok(())
    }

    /// [`World::refresh_rules`], only if some player may look at the top of their library.
    pub(super) fn refresh_library_look(&mut self) -> Result<(), Interrupt> {
        let mut players = self.zones.players().into_iter();
        if !self.play.hooks.open_zones.is_empty()
            || players.any(|p| Self::looks_at_library_top(&self.play.rules, p))
        {
            self.refresh_rules()?;
        }
        Ok(())
    }

    /// The library of `p`, top first, and the positions in it that each player knows.
    pub(super) fn library_state(
        &self,
        p: PlayerId,
    ) -> (Vec<ObjectId>, Vec<BTreeMap<usize, ObjectId>>) {
        let known = |viewer| self.play.knowledge.position_known(&self.zones, viewer, p);
        let players = self.zones.players().into_iter();
        (self.library(p).to_vec(), players.map(known).collect())
    }

    /// Whether `rules` let `p` cast spells or play lands from the top of their library.
    pub(super) fn looks_at_library_top(rules: &RuleSet, p: PlayerId) -> bool {
        [
            (RuleKind::CastPermission, crate::actions::ACTION_CAST),
            (RuleKind::PlayPermission, crate::actions::ACTION_PLAY_LAND),
        ]
        .into_iter()
        .any(|(kind, action)| {
            rules
                .applying(kind, p)
                .any(|e| e.action() == Some(action) && crate::actions::names_library(e))
        }) || rules.applying(RuleKind::ZoneRule, p).any(|e| {
            matches!(
                e.action(),
                Some("LOOK_AT_TOP" | "REVEAL_TOP" | PLOT_FROM_TOP)
            ) && crate::actions::names_library(e)
        })
    }

    // CR 305.1, 601.3. Materialize candidates in public zones only when
    // there is a matching grant. A face-down exile card stays private.
    fn granted_cards(&self, p: PlayerId, kind: RuleKind, action: &str) -> Vec<(ObjectId, Zone)> {
        let rules = &self.play.rules;
        if !rules.applying(kind, p).any(|e| e.action() == Some(action)) {
            return vec![];
        }
        let registry = crate::keywords::KeywordRegistry::with_all();
        let top = self.library_top_seen(p);
        let every = rules.applying(kind, p).any(super::cost_laws::any_graveyard);
        let others = self.zones.players().into_iter();
        let others = others.filter(|&o| every && o != p).map(ZoneId::Graveyard);
        [ZoneId::Graveyard(p), ZoneId::Exile]
            .into_iter()
            .chain(others)
            .flat_map(|zone| self.zones.contents(zone))
            .chain(top)
            .filter_map(|id| {
                let record = self.zones.object(id)?;
                let hidden = record.face_down;
                if hidden
                    && (record.zone != ZoneId::Exile
                        || self.play.knowledge.can_identify(&self.zones, p, id) != Ok(true))
                {
                    return None;
                }
                let foreign = record.owner != p;
                let zone = super::environment::zone(record.zone.kind());
                crate::actions::scoped_permission(rules, p, kind, action, zone, id, |e| {
                    // CR 601.3. Among the cards of other players, only those in exile that the
                    // permission describes.
                    if hidden
                        && e.modification
                            .params
                            .get("faceDown")
                            .is_none_or(|v| *v != true)
                    {
                        return false;
                    }
                    if !crate::actions::reaches(e, zone)
                        || foreign
                            && (zone != Zone::Exile && !super::cost_laws::any_graveyard(e)
                                || !e.modification.params.contains_key("objects"))
                    {
                        return false;
                    }
                    // The generator rechecks the chosen face and mode.
                    if action != crate::actions::ACTION_CAST {
                        return (0..=1).any(|face| self.permission_covers(e, p, id, face, None));
                    }
                    (0..=1).any(|face| self.permission_covers(e, p, id, face, Some("NORMAL")))
                        // CR 702.37c. It may describe only the spell of an alternative cost.
                        || self
                            .alternative_modes(p,&registry, id, unbound_from(zone))
                            .into_iter()
                            .any(|mode| {
                                let face = u32::from(self.casts_transformed(id, mode));
                                self.permission_covers(e, p, id, face, Some(mode))
                            })
                })
                .map(|_| (id, zone))
            })
            .collect()
    }

    /// CR 601.3. No rule in `rules` prohibits `p` from casting this face of `id` from `zone`.
    pub(super) fn may_cast_face(
        &self,
        rules: &RuleSet,
        p: PlayerId,
        zone: Zone,
        id: ObjectId,
        face: u32,
    ) -> bool {
        self.may_cast_as(rules, p, zone, id, (face, "NORMAL"))
    }

    /// CR 601.3, 712.8c. As [`World::may_cast_face`], for a face index and a cast mode.
    pub(super) fn may_cast_as(
        &self,
        rules: &RuleSet,
        p: PlayerId,
        zone: Zone,
        id: ObjectId,
        (face, mode): (u32, &str),
    ) -> bool {
        self.spell_face(id, face, mode)
            .is_some_and(|f| matches!(mode, "MORPH" | "DISGUISE") || self.cast_window(p, id, f))
            && crate::actions::cast_prohibition(rules, p, zone, id, |e| {
                self.prohibition_covers(e, p, id, Some((face, mode)))
            })
            .is_none()
    }

    // CR 101.2, 601.3, 708.2. A restriction printed on a spell
    // follows the offered face, regardless of payment or permission.
    // A face-down spell has no such printed abilities.
    pub(super) fn cast_window_open(&self, req: &CastRequest) -> bool {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return true;
        };
        super::resolve::face_down_cast(req).is_some()
            || self
                .spell_face(req.object, *face_index, cast_mode)
                .is_none_or(|face| self.cast_window(req.caster, req.object, face))
    }

    fn cast_window(&self, p: PlayerId, source: ObjectId, face: &CardFaceDSL) -> bool {
        use crate::interp::InterpEnv;
        face.abilities.iter().all(|a| {
            let AbilityAST::Static(s) = a else {
                return true;
            };
            s.effects.iter().all(|effect| {
                let StaticEffect::Rule(rule) = effect else {
                    return true;
                };
                if rule.kind != RuleKind::Prohibition {
                    return true;
                }
                // CR 601.3. "But not from anywhere else". The spell itself is on the stack already.
                if let Some(raw) = rule.params.get("castOnlyFrom")
                    && let Some(record) = self.zones.object(source)
                    && record.zone != ZoneId::Stack
                    && raw.as_str().and_then(Zone::from_wire)
                        != Some(super::environment::zone(record.zone.kind()))
                {
                    return false;
                }
                let Some(window) = rule.params.get("castOnly") else {
                    return true;
                };
                let combat = self.events.phase() == Some(Phase::Combat);
                let step = self.events.step();
                let opponent = || {
                    InterpEnv::active_player(self)
                        .is_some_and(|active| InterpEnv::opponents(self, p, active))
                };
                let first = !self.play.first_combat_finished;
                let precombat = matches!(
                    self.events.phase(),
                    Some(Phase::Beginning | Phase::PrecombatMain)
                );
                let before_attackers = combat && step == Some(Step::BeginningOfCombat);
                let before_blockers =
                    before_attackers || combat && step == Some(Step::DeclareAttackers);
                let before_damage =
                    before_blockers || combat && step == Some(Step::DeclareBlockers);
                match window.as_str() {
                    Some("CONDITION") => rule
                        .params
                        .get("castCondition")
                        .and_then(|raw| serde_json::from_value(raw.clone()).ok())
                        .is_some_and(|pred| {
                            self.object(source).is_some_and(|obj| {
                                crate::interp::eval_predicate_object(
                                    self,
                                    &self.linked_context(p, source),
                                    &pred,
                                    &obj,
                                ) == Ok(true)
                            })
                        }),
                    Some("YOUR_COMBAT_BEFORE_BLOCKERS") => {
                        before_blockers && InterpEnv::is_active(self, p)
                    }
                    Some("YOUR_COMBAT") => combat && InterpEnv::is_active(self, p),
                    Some("YOUR_DECLARE_ATTACKERS") => {
                        combat
                            && step == Some(Step::DeclareAttackers)
                            && InterpEnv::is_active(self, p)
                    }
                    Some("YOUR_END_STEP") => {
                        step == Some(Step::End) && InterpEnv::is_active(self, p)
                    }
                    Some("YOUR_UPKEEP") => {
                        step == Some(Step::Upkeep) && InterpEnv::is_active(self, p)
                    }
                    Some("OPPONENT_UPKEEP") => step == Some(Step::Upkeep) && opponent(),
                    Some("OPPONENT_AFTER_UPKEEP") => {
                        opponent()
                            && (step == Some(Step::Draw)
                                || matches!(
                                    self.events.phase(),
                                    Some(
                                        Phase::PrecombatMain
                                            | Phase::Combat
                                            | Phase::PostcombatMain
                                            | Phase::Ending
                                    )
                                ))
                    }
                    Some("OPPONENT_BEFORE_ATTACKERS") => {
                        opponent() && first && (precombat || before_attackers)
                    }
                    Some("PRECOMBAT_OR_BEFORE_BLOCKERS") => (first && precombat) || before_blockers,
                    Some("BEFORE_ATTACKERS") => first && (precombat || before_attackers),
                    Some("BEFORE_BLOCKERS") => first && (precombat || before_blockers),
                    Some("BEFORE_COMBAT_DAMAGE") => first && (precombat || before_damage),
                    Some("AFTER_COMBAT") => !first,
                    Some("ATTACKED_THIS_STEP") => {
                        combat
                            && step == Some(Step::DeclareAttackers)
                            && self.play.combat.attacked_this_step.contains(&p)
                    }
                    Some("DECLARE_ATTACKERS") => combat && step == Some(Step::DeclareAttackers),
                    Some("DECLARE_BLOCKERS") => combat && step == Some(Step::DeclareBlockers),
                    Some("OPPONENT_DECLARE_BLOCKERS") => {
                        combat && step == Some(Step::DeclareBlockers) && opponent()
                    }
                    Some("COMBAT_BEFORE_BLOCKERS") => {
                        combat
                            && matches!(
                                step,
                                Some(Step::BeginningOfCombat | Step::DeclareAttackers)
                            )
                    }
                    Some("COMBAT_AFTER_BLOCKERS") => combat && self.play.combat.blockers_step_begun,
                    Some("OPPONENT_COMBAT") => combat && opponent(),
                    Some("COMBAT") => combat,
                    Some("YOUR_TURN") => InterpEnv::is_active(self, p),
                    Some("OPPONENT_TURN") => opponent(),
                    Some("CAST_ANOTHER") => self.play.cast.iter().any(|(caster, _)| *caster == p),
                    _ => false,
                }
            })
        })
    }

    // CR 734.1. Searching creates a private casting window, with the normal
    // proposal and nested payment transactions. Passing resumes selection.
    pub(super) fn during_search(
        &mut self,
        p: PlayerId,
        ctx: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        use crate::choice::*;
        const LIMIT: usize = 256;
        for round in 1..=LIMIT {
            self.play.rules = self.live_rules()?;
            let actions: Vec<_> = self
                .library(p)
                .into_iter()
                .filter(|&id| {
                    self.may_cast_face(&self.play.rules, p, Zone::Library, id, 0)
                        && self.cost_rules(id, 0).iter().any(|r| {
                            r.kind == fineprint_dsl::ability::RuleKind::CastPermission
                                && r.params.get("duringSearch").is_some_and(|v| v == true)
                                && r.params
                                    .get("from")
                                    .and_then(|v| v.as_array())
                                    .is_some_and(|a| a.iter().any(|z| z == "LIBRARY"))
                        })
                        && self
                            .face(id)
                            .is_some_and(|f| !has_type(f, "Land") && self.spell_supported(p, id, f))
                })
                .map(|object| ChoiceResponse::InitiateCast {
                    object,
                    face_index: 0,
                    cast_mode: "SEARCH".into(),
                })
                .collect();
            if actions.is_empty() {
                return Ok(());
            }
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::PriorityAction,
                reason: ChoiceReason {
                    cr: "CR 734.1".into(),
                    source: None,
                },
                min: 1,
                max: 1,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::PassPriority,
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::PriorityAction {
                    actions,
                    can_pass: true,
                    can_propose_shortcut: false,
                },
            };
            let response = ctx.ask(request.clone())?;
            request.validate(&response).map_err(failure)?;
            if response == ChoiceResponse::PassPriority {
                return Ok(());
            }
            if round == LIMIT {
                // Only passing is still possible.
                return Err(refused(ctx, "search decision limit reached"));
            }
            self.perform(p, &response, ctx)?;
            self.play.reversed = false;
        }
        Ok(())
    }

    // CR 601.2f. Choose a permutation of the reductions before minimums apply.
    pub(super) fn choose_reduction_order(
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        order: Vec<casting::ReductionStep>,
    ) -> Result<Vec<casting::ReductionStep>, Interrupt> {
        use crate::choice::*;
        if order.len() < 2 {
            return Ok(order);
        }
        let n = order.len() as u64;
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: "CR 601.2f".into(),
                source: Some(id),
            },
            min: n,
            max: n,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectModes {
                modes: (0..order.len() as u32).collect(),
            },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: n,
                max: n,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels: order
                    .iter()
                    .map(|r| format!("Reduction {:?}", r.id))
                    .collect(),
                repeats_allowed: false,
                mode_costs: vec![],
            },
        };
        let answer = ctx.ask(request.clone())?;
        request.validate(&answer).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes } = answer else {
            return Err(failure("expected reduction order".into()));
        };
        Ok(modes
            .into_iter()
            .map(|i| order[i as usize].clone())
            .collect())
    }
    pub(super) fn cast(
        &mut self,
        req: &CastRequest,
        ctx: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.cast_with_timing(req, ctx, false)
    }

    pub(super) fn cast_with_timing(
        &mut self,
        req: &CastRequest,
        ctx: &mut ChoiceContext<'_>,
        during_resolution: bool,
    ) -> Result<(), Interrupt> {
        self.reversing(|w| w.cast_reversibly(req, ctx, during_resolution))
    }

    fn cast_reversibly(
        &mut self,
        req: &CastRequest,
        ctx: &mut ChoiceContext<'_>,
        during_resolution: bool,
    ) -> Result<(), Interrupt> {
        if !self.cast_window_open(req) {
            self.play.reversed = true;
            return Ok(());
        }
        let (exile, spend_as) = self.cast_route(req, ctx, during_resolution)?;
        let limited = if during_resolution || exile {
            None
        } else {
            self.limited_cast_route(req, ctx)?
        };
        let spent_grant = match &req.kind {
            CastKind::Spell { .. } if !during_resolution => {
                self.spent_grant(ctx, req.caster, req.object, Some(req))?
            }
            _ => None,
        };
        let tapped = !during_resolution
            && (self.tapped_by_grant(req.caster, req.object, Some(req))
                || limited
                    .as_ref()
                    .is_some_and(|((source, key), _)| self.tapped_by_rule(*source, key)));
        let counters = if during_resolution {
            vec![]
        } else {
            self.permission_counters(req, limited.as_ref().map(|(key, _)| key))
        };
        let exile = exile || !during_resolution && limited.is_none() && self.permission_exiles(req);
        let gained = if during_resolution {
            vec![]
        } else {
            self.permission_keywords(req, limited.as_ref().map(|(key, _)| key))
        };
        let subtypes = if during_resolution {
            vec![]
        } else {
            self.permission_subtypes(req, limited.as_ref().map(|(key, _)| key))
        };
        let prepared = self.prepared_cast_source(req.object, req.caster);
        let mut txn = Transactions::new(self.clone());
        let cp = txn.checkpoint();
        let spending = txn.state().play.spending;
        txn.state_mut().play.spending = Some((req.object, spend_as));
        let price = self.permission_terms(req, during_resolution);
        // The permission ends with the object that it is about, so its terms are read before.
        let to_bottom = !during_resolution && self.granted_with(req, |t| t == TO_LIBRARY_BOTTOM);
        let depends =
            !during_resolution && self.granted_with(req, |t| spared_surcharge(t).is_some());
        let settled = depends.then(|| {
            let (mut other, less) = price.clone();
            if let Some(known) = self.grant_surcharge(req, None)
                && let Some(at) = other.iter().position(|item| *item == known)
            {
                other.remove(at);
            }
            let with = |spared| {
                let mut all = other.clone();
                all.extend(self.grant_surcharge(req, Some(spared)));
                (all, less)
            };
            [with(false), with(true)]
        });
        let previous_price = txn.state_mut().play.permission_price.replace(price);
        let hints = casting::CostHints {
            entwine: self.entwine_cost(req),
            default: Some(World::default_cost),
            additional: Some(World::default_additional),
            symbols: Some(World::default_symbols),
            payable: Some(World::payable_additional),
        };
        let AnnounceOutcome::Announced {
            stack_object,
            proposal,
        } = casting::announce_with(txn.state_mut(), ctx, req, &hints)?
        else {
            // CR 601.2, 734.1. The cast is illegal: it is reversed, not refused.
            txn.state_mut().check_action()?;
            self.play.reversed = true;
            return Ok(());
        };
        txn.state_mut().check_action()?;
        let price_use = self.alternative_usage(req, proposal.costs.alternative);
        let granted = self.granted_cost_ability(req, proposal.costs.alternative);
        if let Some(ability) = granted {
            txn.state_mut()
                .keep_granted_cost(req, stack_object, ability)?;
        }
        if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="SNEAK") {
            txn.state_mut().play.sneak.insert(stack_object, None);
        }
        let spec = txn.state().keyword_cost_spec(req);
        let (alternative, additional) = txn.state().chosen_costs(req, &proposal);
        // CR 118.8a, 118.9a, 601.2b. The typed printed costs are checked by
        // announcement and locked with the others. Only keyword instances
        // belong to the keyword registry's multiplicity checks.
        let keyword_alternative = alternative
            .as_deref()
            .filter(|cost_tag| *cost_tag != "ALTERNATIVE");
        let keyword_additions = additional
            .iter()
            .filter(|p| !p.keyword.starts_with("ADDITIONAL."))
            .cloned()
            .collect::<Vec<_>>();
        let printed =
            matches!(&req.kind, CastKind::Spell{cast_mode,..} if cast_mode=="ALTERNATIVE");
        if ((!spec.alternative_costs.is_empty() || printed) && alternative.is_none())
            || crate::keywords::check_cost_choice(
                &keyword_alternative.into_iter().collect::<Vec<_>>(),
                &keyword_additions,
            )
            .is_err()
        {
            // CR 601.2b, 734.1. The answers do not announce this kind of cast.
            self.play.reversed = true;
            return Ok(());
        }
        txn.state_mut().note_awaken(req, stack_object, &proposal);
        txn.state_mut()
            .note_splice(req, stack_object, &proposal.costs)?;
        // CR 307.5a. Inspect the stack before this spell was put on it.
        // During resolution the caster has no priority, even in a main phase.
        let outside = during_resolution || !self.timing(req.caster).sorcery_timing();
        let timing = if outside { self.own_flash(req) } else { vec![] };
        // CR 601.2b. The cost that was announced, if it is one of several without a keyword.
        let price = match &req.kind {
            CastKind::Spell {
                cast_mode,
                face_index,
            } if outside && cast_mode == "ALTERNATIVE" => {
                let rules = self.announcement_rules(req, *face_index, cast_mode);
                let priced = |r: &RuleModification| Self::prices_mode(r, cast_mode);
                let index = proposal.costs.alternative.unwrap_or(0) as usize;
                rules.into_iter().filter(priced).nth(index)
            }
            _ => None,
        };
        let supplied = timing.iter().any(|rule| {
            if Self::times_itself(rule) {
                return price.as_ref() == Some(rule);
            }
            self.flash_x(req, rule)
                .is_none_or(|most| proposal.costs.x.unwrap_or(0) <= most)
                && rule
                    .params
                    .get("ifAdditional")
                    .is_none_or(|key| additional.iter().any(|p| key == &p.keyword))
                && rule.params.get("ifTargetMatches").is_none_or(|raw| {
                    // CR 601.3e. The announced targets decide whether the permission applies.
                    let ctx = super::environment::context(req.caster, stack_object);
                    proposal
                        .targets
                        .iter()
                        .flatten()
                        .any(|&target| txn.state().target_matches(&ctx, raw, target))
                })
        });
        if outside
            && timing.iter().any(|rule| {
                rule.params
                    .get("sacrificeAtCleanup")
                    .is_some_and(|v| v == true)
            })
        {
            txn.state_mut().play.cleanup_spells.insert(stack_object);
        }
        // CR 702.48a, 608.2g. Require offering only if it supplied timing.
        if !during_resolution
            && let CastKind::Spell {
                cast_mode,
                face_index,
            } = &req.kind
            && outside
            && !supplied
            && cast_mode != "SNEAK"
            && self
                .spell_face(req.object, *face_index, cast_mode)
                .is_some_and(|face| {
                    (!timing.is_empty() || (cast_mode == "NORMAL" && keyword(face, "OFFERING")))
                        && !has_type(face, "Instant")
                        && !keyword(face, "Flash")
                })
            && !self.timing_permission(req.caster, req.object)
            && !additional
                .iter()
                .any(|payment| payment.keyword == "OFFERING")
        {
            self.play.reversed = true;
            return Ok(());
        }
        if additional.iter().any(|payment| payment.keyword == "GIFT") {
            use crate::choice::*;
            let players: Vec<_> = crate::interp::InterpEnv::players(txn.state())
                .into_iter()
                .filter(|&p| crate::casting::CastState::are_opponents(txn.state(), req.caster, p))
                .collect();
            let Some(&player) = players.first() else {
                // CR 601.2b, 734.1. The announced cost can't be paid.
                self.play.reversed = true;
                return Ok(());
            };
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: req.caster,
                choice_type: ChoiceType::ChoosePlayer,
                reason: ChoiceReason {
                    cr: "CR 702.174a".into(),
                    source: Some(stack_object),
                },
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitPlayer { player },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::ChoosePlayer { players },
            };
            let answer = ctx.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitPlayer { player } = answer else {
                return Err(failure("expected gift recipient".into()));
            };
            txn.state_mut()
                .memories
                .get_mut_or_default(stack_object)
                .set_choice("gift", crate::memory::ChoiceValue::Player(player));
        }
        // CR 601.2c, 601.2f. The chosen targets settle what the permission adds to the cost.
        if let Some([dear, cheap]) = settled {
            let ctx = super::environment::context(req.caster, stack_object);
            let own = Self::own_creature_target();
            let mut chosen = proposal.targets.iter().flatten();
            let spared = chosen.any(|&target| txn.state().target_matches(&ctx, &own, target));
            txn.state_mut().play.permission_price = Some(if spared { cheap } else { dear });
        }
        // CR 601.2a, 601.2f. The rules as they are with the spell on the stack.
        let live = txn.state().live_rules()?;
        let before = std::mem::replace(&mut txn.state_mut().play.rules, live);
        let mut stages = txn
            .state()
            .targeted_spell_stages(req, stack_object, &proposal);
        txn.state_mut().play.rules = before;
        txn.state()
            .apply_harmonize_reduction(&mut stages, req.caster, &proposal.costs);
        txn.state_mut().play.costs = stages;
        let live = txn.state();
        let basis = live.cost_basis(req, stack_object, &proposal);
        let order = live.choose_reductions(ctx, req, stack_object, &proposal)?;
        let extra = live.additional_cost_bases(req, stack_object, &proposal);
        let cost = match casting::determine_total_cost(&basis, &extra, live.cost_stages(), &order) {
            Ok(cost) => cost,
            Err(casting::CostError::UnpayableAdditional) => {
                // CR 601.2h, 734.1. The announced cost can't be paid.
                self.play.reversed = true;
                return Ok(());
            }
            Err(e) => return Err(broken(format!("cost: {e:?}"))),
        };
        let history = live.base_history(req, stack_object, &proposal);
        let rules = live.additional_rules(req);
        let teamwork: Vec<_> = proposal
            .costs
            .additional
            .iter()
            .filter_map(|&i| super::payments::additional_at(&rules, i as usize))
            .chain(rules.iter().filter(|rule| {
                super::payments::automatic_payments(rule, proposal.modes.len()) != 0
            }))
            .filter_map(|rule| rule.params.get("minTotalPower")?.as_i64())
            .collect();
        // CR 702.180b. The tap is part of this transaction, so cancellation restores it.
        if let Some(id) = proposal.costs.harmonize {
            let power = crate::interp::InterpEnv::object(live, id)
                .and_then(|o| o.power)
                .unwrap_or(0);
            txn.state_mut()
                .memories
                .get_mut_or_default(stack_object)
                .set_choice(
                    "harmonize.tappedPower",
                    crate::memory::ChoiceValue::Number(power),
                );
            let actor = txn.state().play.hooks.tap_actor;
            txn.state_mut().play.hooks.tap_actor = Some((req.caster, false));
            let tapped = txn.state_mut().execute_one(GameEvent::Tap { object: id });
            txn.state_mut().play.hooks.tap_actor = actor;
            tapped?;
            txn.state_mut().play.hooks.tapped_for_cost.insert(id);
        }
        for power in teamwork {
            if !txn.state().can_pay_teamwork(req.caster, power) {
                // CR 601.2h, 734.1. The announced cost can't be paid.
                self.play.reversed = true;
                return Ok(());
            }
            txn.state_mut()
                .pay_teamwork(ctx, req.caster, stack_object, power)?;
        }
        if cost.life_payment() > 0 {
            txn.state_mut()
                .memories
                .get_mut_or_default(stack_object)
                .set_choice(
                    "lifePayment",
                    crate::memory::ChoiceValue::Number((cost.life_payment() / 2) as i64),
                );
        }
        // CR 601.2c, 601.2i. The payment transaction queues cast
        // triggers before the finalized script is bound. Expose only the
        // announced target groups, keeping any existing X decisions.
        if !proposal.targets.is_empty() {
            txn.state_mut()
                .play
                .proposals
                .entry(stack_object)
                .or_default()
                .targets
                .clone_from(&proposal.targets);
        }
        // CR 107.3a, 601.2b. What the payment may be spent on can depend on the announced X.
        if let Some(x) = proposal.costs.x {
            let proposals = &mut txn.state_mut().play.proposals;
            proposals.entry(stack_object).or_default().costs.x = Some(x);
        }
        txn.state_mut()
            .note_announcement(req, stack_object, &proposal);
        // Only the announced spell on the stack may use this permission.
        // Restore the previous scope before committing or reversing.
        txn.state_mut().play.spending = Some((stack_object, spend_as));
        let previous_kicker = txn.state().play.paying_kicker;
        txn.state_mut().play.paying_kicker =
            crate::keywords::was_cast_with(&history, "kicker").then_some(stack_object);
        let alternative = matches!(&req.kind,
            CastKind::Spell { cast_mode, .. } if cast_mode == "ALTERNATIVE");
        let alternative = alternative.then_some(stack_object);
        let previous_alternative = txn.state().play.paying_alternative;
        txn.state_mut().play.paying_alternative = alternative;
        let helped = txn
            .state_mut()
            .ask_for_assist(ctx, req.caster, stack_object, &cost)?;
        let cost = helped.unwrap_or(cost);
        let result =
            casting::pay_total_cost(&mut txn, cp, ctx, req.caster, stack_object, &cost, history)?;
        txn.state_mut().play.spending = spending;
        txn.state_mut().play.permission_price = previous_price;
        txn.state_mut().play.paying_kicker = previous_kicker;
        txn.state_mut().play.paying_alternative = previous_alternative;
        txn.state_mut()
            .play
            .announced_sacrifices
            .remove(&stack_object);
        *self = txn
            .into_state()
            .map_err(|e| failure(format!("transaction: {e:?}")))?;
        self.play.hooks.tapped_for_cost.clear();
        if matches!(result, PayOutcome::Committed { .. }) {
            self.finish_entry(req, stack_object, &proposal)?;
            if let Some(key) = price_use {
                self.play.used_turn.insert(key, 1);
            }
            let mut then = None;
            if let Some((key, _)) = &limited {
                then = self.follow_up_of(key);
                self.play.use_cast_permission(key);
            }
            self.spend_grant(req.caster, spent_grant);
            if exile || limited.is_some_and(|(_, redirect)| redirect) {
                self.play.stack_grave_exile.insert(stack_object);
            }
            if to_bottom {
                self.memories
                    .get_mut_or_default(stack_object)
                    .set_choice(GRAVE_TO_BOTTOM, crate::memory::ChoiceValue::Number(1));
            }
            if tapped {
                self.play.stack_enters_tapped.insert(stack_object);
            }
            self.enter_with(stack_object, req.caster, counters)?;
            self.gain_until_end_of_turn(ctx, req.caster, stack_object, &gained)?;
            self.keep_subtypes(ctx, req.caster, stack_object, &subtypes)?;
            self.after_limited_play(ctx, then, stack_object)?;
            // CR 601.2i. Keep mana abilities live throughout payment.
            if matches!(req.kind, CastKind::Spell { .. }) {
                self.expire_cast_grants(req.object)?;
            }
            if let Some(source) = prepared
                && self.permanents.get(source).is_some()
            {
                self.permanents
                    .clear_designation(source, crate::layouts::PREPARED_DESIGNATION)
                    .map_err(|e| failure(e.to_string()))?;
            }
        } else {
            self.play.reversed = true;
        }
        Ok(())
    }
}

/// REQ-ING-008. What keeps `castOnlyFrom`, the only zone that a spell can be cast from, from being
/// read: it belongs to a prohibition of casting the object itself.
pub(super) fn cast_zone_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let zone = rule.params.get("castOnlyFrom")?;
    let known = matches!(
        zone.as_str(),
        Some("HAND" | "GRAVEYARD" | "EXILE" | "COMMAND" | "LIBRARY")
    );
    let own = rule.kind == RuleKind::Prohibition
        && rule.params.get("action").is_some_and(|v| v == "CAST")
        && rule.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}))
        && rule.params.keys().all(|k| {
            matches!(
                k.as_str(),
                "action" | "objects" | "castOnlyFrom" | "castOnly" | "castCondition"
            )
        });
    (!known || !own)
        .then(|| "castOnlyFrom needs a zone, in a PROHIBITION of CAST for SELF".to_owned())
}

/// REQ-ING-008. What keeps `entersTapped` of a permission from being read.
pub(super) fn tapped_permission_fault(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<String> {
    let value = rule.params.get("entersTapped")?;
    let read = rule.kind == RuleKind::CastPermission
        && value == true
        && rule.params.get("onceOnYourTurn").is_some_and(|v| v == true);
    (!read).then(|| "entersTapped is true, in a CAST_PERMISSION with onceOnYourTurn".to_owned())
}

/// REQ-ING-008. Why play wouldn't read the limit `oncePerTurn` of a cast permission: it is `EACH`, for
/// casts of the named cards in exile without paying their costs.
pub(super) fn free_exile_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if super::outside::plays_outside(rule) {
        return super::outside::outside_fault(rule);
    }
    if rule.kind == RuleKind::PlayPermission {
        // CR 305.1, 601.3. A permission to cast in the same ability shares this one use.
        let (each, own) = (
            rule.params.get("oncePerTurn"),
            rule.params.get("onceOnYourTurn"),
        );
        if each.is_none() && own.is_none() {
            return None;
        }
        let read = (each.is_none_or(|v| v == "EACH") && own.is_none()
            || each.is_none() && own.is_some_and(|v| v == true))
            && rule
                .params
                .get("zone")
                .is_some_and(|z| z == "EXILE" || z == "GRAVEYARD" || z == "LIBRARY")
            && rule.params.contains_key("objects")
            && !rule.params.contains_key("limit");
        return (!read).then(|| {
            "PLAY_PERMISSION: oncePerTurn EACH or onceOnYourTurn true, with a zone and objects"
                .to_owned()
        });
    }
    let limit = rule.params.get("oncePerTurn")?;
    if rule.kind != RuleKind::CastPermission {
        return None;
    }
    let has = |key: &str, value: &str| rule.params.get(key).is_some_and(|v| v == value);
    let library = has("zone", "LIBRARY")
        && !rule.params.contains_key("onlyMode")
        && rule.cost.is_none()
        && has("action", crate::actions::ACTION_CAST);
    // The same cards for what they cost: each source allows one of them each turn.
    let paid = has("zone", "EXILE")
        && !rule.params.contains_key("onlyMode")
        && rule.cost.is_none()
        && has("action", crate::actions::ACTION_CAST);
    let read = limit == "EACH"
        && (library || paid || has("zone", "EXILE") && has("onlyMode", "WITHOUT_PAYING"))
        && rule.params.contains_key("objects")
        && !rule.params.contains_key("onceOnYourTurn");
    (!read).then(|| {
        "CAST_PERMISSION: oncePerTurn is EACH, with the zone EXILE, objects and onlyMode \
         WITHOUT_PAYING, or with the zone LIBRARY and objects"
            .to_owned()
    })
}

/// REQ-ING-008. What keeps the `limit` of a cast permission from being counted: only a resolved one
/// for one cast of the named cards has it.
pub(super) fn use_limit_fault(
    rule: &fineprint_dsl::ability::RuleModification,
    resolved: bool,
) -> Option<String> {
    let limit = rule.params.get("limit")?;
    if !matches!(
        rule.kind,
        RuleKind::CastPermission | RuleKind::PlayPermission
    ) {
        return None;
    }
    let zone = rule.params.get("zone").and_then(serde_json::Value::as_str);
    let read = resolved
        && *limit == 1
        && matches!(zone, Some("EXILE" | "GRAVEYARD" | "LIBRARY"))
        && rule.params.contains_key("objects")
        && !rule.params.contains_key("onlyMode")
        && rule.cost.is_none();
    (!read).then(|| {
        "limit of a permission is 1, in a resolved effect with a zone and objects".to_owned()
    })
}

/// CR 406.3. Whether `rule` lets a player look at cards in exile, as `ZONE_RULE` with the action
/// `LOOK_AT_EXILED` does without a permission to play them.
fn looks_at_exiled(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == "LOOK_AT_EXILED")
}

/// CR 708.5. Whether the rule lets a player look at face-down permanents.
fn looks_at_permanents(e: &RuleEntry) -> bool {
    e.action() == Some("LOOK_AT_FACE_DOWN")
}

/// REQ-ING-008. What keeps a `LOOK_AT_EXILED` rule from being read: it has players and a LINKED
/// reference, and nothing else.
pub(super) fn exile_look_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let faces = rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == "LOOK_AT_FACE_DOWN");
    if faces {
        let read = rule.params.contains_key("players")
            && rule.cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "objects" | "players"))
            && rule.params.get("objects").is_some_and(|o| {
                serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(o.clone()).is_ok()
            });
        return (!read).then(|| "LOOK_AT_FACE_DOWN needs players and objects".to_owned());
    }
    if !looks_at_exiled(rule) {
        return None;
    }
    // A filter with this reference isn't read.
    let linked = rule
        .params
        .get("objects")
        .and_then(|o| serde_json::from_value(o.clone()).ok())
        .is_some_and(|r| matches!(r, fineprint_dsl::expr::ReferenceAST::Linked { .. }));
    let read = linked
        && rule.params.contains_key("players")
        && rule.cost.is_none()
        && rule
            .params
            .keys()
            .all(|k| matches!(k.as_str(), "action" | "objects" | "players"));
    (!read).then(|| "LOOK_AT_EXILED needs players and a LINKED reference".to_owned())
}

/// Whether `raw` names cards of a link that a player owns: a filter with these two tests alone, which
/// tells nothing about the face of a card.
fn names_owned_links(raw: &serde_json::Value) -> bool {
    let tests = raw.get("conditions").and_then(serde_json::Value::as_array);
    let Some([one, other]) = tests.map(Vec::as_slice) else {
        return false;
    };
    let is = |v: &serde_json::Value, pred: &str| v.get("pred").is_some_and(|p| p == pred);
    let linked =
        |v: &serde_json::Value| is(v, "SAME_AS") && v.get("ref").is_some_and(|r| r == "LINKED");
    raw.get("op").is_some_and(|op| op == "AND")
        && raw.get("count").is_none()
        && (linked(one) && is(other, "OWNED_BY") || linked(other) && is(one, "OWNED_BY"))
}

/// The permission as `player` has it: a link with other cards for each player is that of `player`.
fn entry_for(entry: &RuleEntry, player: PlayerId) -> std::borrow::Cow<'_, RuleEntry> {
    let end = format!("{}\"", crate::interp::OF_PERMITTED);
    let own = (entry.modification.params.get("objects"))
        .map(ToString::to_string)
        .filter(|text| text.contains(&end))
        .map(|text| text.replace(&end, &format!(".player.{}\"", player.get())))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let Some(own) = own else {
        return std::borrow::Cow::Borrowed(entry);
    };
    let mut entry = entry.clone();
    entry.modification.params.insert("objects".into(), own);
    std::borrow::Cow::Owned(entry)
}

/// REQ-ING-008. What keeps a link with other cards for each player from being read: only the
/// `objects` of a permission for cards in exile read one.
pub(super) fn link_of_player_fault(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<String> {
    let end = format!("{}\"", crate::interp::OF_PERMITTED);
    let mut named = (rule.params.iter()).filter(|(_, v)| v.to_string().contains(&end));
    let (name, _) = named.next()?;
    let read = name == "objects" // guard-allow: card-branch (a member of a rule)
        && named.next().is_none()
        && matches!(
            rule.kind,
            RuleKind::CastPermission | RuleKind::PlayPermission
        )
        && rule.params.get("zone").is_some_and(|z| z == "EXILE");
    (!read).then(|| "a link for each player is only for a permission with the zone EXILE".into())
}

/// REQ-ING-008. What keeps `faceDown` of a permission from being read.
pub(super) fn look_permission_fault(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<String> {
    let value = rule.params.get("faceDown")?;
    if !matches!(
        rule.kind,
        RuleKind::CastPermission | RuleKind::PlayPermission
    ) {
        return None;
    }
    let linked = rule
        .params
        .get("objects")
        .is_some_and(|o| o.get("ref").is_some_and(|r| r == "LINKED") || names_owned_links(o));
    let read = *value == true && linked && rule.params.get("zone").is_some_and(|z| z == "EXILE");
    (!read).then(|| "faceDown is true, with the zone EXILE and a LINKED reference".to_owned())
}

/// The member of a permission for one play each turn with what happens to the object that is played.
const THEN: &str = "then";

/// REQ-ING-008. What keeps [`THEN`] of a permission, or the limit of a permission for lands, from
/// being read.
pub(super) fn follow_up_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if super::outside::plays_outside(rule) {
        return super::outside::outside_fault(rule);
    }
    let once = rule.params.get("onceOnYourTurn").is_some_and(|v| v == true);
    // The limit of each turn, whoever's it is.
    let each = rule.params.get("oncePerTurn").is_some_and(|v| v == "EACH");
    let limited = match rule.kind {
        RuleKind::CastPermission => once || each,
        RuleKind::PlayPermission => {
            let zone = rule.params.get("zone").and_then(|z| z.as_str());
            (once || each)
                && matches!(zone, Some("GRAVEYARD" | "EXILE" | "LIBRARY"))
                && rule.params.contains_key("objects")
        }
        _ => return None,
    };
    // One use each turn that lands and spells of the library share.
    let shared = matches!(
        rule.kind,
        RuleKind::CastPermission | RuleKind::PlayPermission
    ) && rule.params.get("oncePerTurn").is_some_and(|v| v == "EACH")
        && rule.params.get("zone").is_some_and(|z| z == "LIBRARY");
    if let Some(steps) = rule.params.get(THEN) {
        let steps =
            serde_json::from_value::<Vec<fineprint_dsl::effect::Instruction>>(steps.clone());
        if !(limited || shared) || !steps.is_ok_and(|steps| !steps.is_empty()) {
            return Some(
                "then: instructions, in a permission with onceOnYourTurn, oncePerTurn EACH or for the library each turn"
                    .into(),
            );
        }
    }
    (rule.kind == RuleKind::PlayPermission
        && rule.params.contains_key("onceOnYourTurn")
        && !limited)
        .then(|| {
            "PLAY_PERMISSION: onceOnYourTurn needs objects and the zone GRAVEYARD, EXILE or LIBRARY"
                .to_owned()
        })
}

/// After the colon of an `alsoAs`: the spell has undaunted (CR 702.125a).
const UNDAUNTED: &str = "UNDAUNTED";
/// After the colon of an `alsoAs`: the spell has affinity for artifacts (CR 702.41a).
const AFFINITY_FOR_ARTIFACTS: &str = "AFFINITY_ARTIFACT";
/// After the colon of an `alsoAs`: the permission is for a creature spell only.
const IF_CREATURE: &str = "IF_CREATURE";
/// After the colon of an `alsoAs`: the permission lasts only while the card stays on top of its
/// library.
const WHILE_ON_TOP: &str = "WHILE_ON_TOP";

/// The generic mana by which `LESS_n` after the colon of an `alsoAs` reduces the cost.
fn lessened(terms: &str) -> Option<u64> {
    let digits = terms.strip_prefix("LESS_")?;
    let n = digits
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=99).contains(n))?;
    (n.to_string() == digits).then_some(n)
}

/// The generic mana that a spell cast by a grant costs more, as `MORE_n` after the colon of an
/// `alsoAs` says.
fn surcharge(terms: &str) -> Option<u64> {
    lessened(&format!("LESS_{}", terms.strip_prefix("MORE_")?))
}

/// The generic mana that a spell cast by a grant costs more unless it targets a creature that its
/// caster controls, as `MORE_n_UNLESS_OWN_CREATURE_TARGET` after the colon of an `alsoAs` says.
fn spared_surcharge(terms: &str) -> Option<u64> {
    surcharge(terms.strip_suffix("_UNLESS_OWN_CREATURE_TARGET")?)
}

/// After the colon of an `alsoAs`: the spell goes on the bottom of its owner's library if it would
/// be put into a graveyard.
const TO_LIBRARY_BOTTOM: &str = "TO_LIBRARY_BOTTOM";
/// The key under which a spell on the stack keeps [`TO_LIBRARY_BOTTOM`].
pub(super) const GRAVE_TO_BOTTOM: &str = "cast.graveyardToLibraryBottom";

/// What the `alsoAs` of a grant says after the colon.
fn grant_suffix(grant: &crate::effects::PlayPermission) -> Option<&str> {
    Some(grant.also_as.as_deref()?.split_once(':')?.1)
}

/// REQ-ING-008. Why the `alsoAs` of a grant says how to play the cards in a way that isn't known.
pub(super) fn grant_mode_fault(mode: &str) -> Option<String> {
    let known = match mode.split_once(':') {
        Some((base, spending)) => {
            matches!(
                base,
                "PLAY" | "CAST_ONLY" | "PLAY_DURING_NEXT_TURN" | "CAST_DURING_NEXT_TURN"
            ) && (matches!(
                spending,
                "ANY_TYPE" | "ANY_COLOR" | "COLORLESS_AS_ANY_COLOR" | "SNOW_AS_ANY_COLOR"
            ) || matches!(base, "PLAY" | "CAST_ONLY")
                && matches!(
                    spending,
                    UNDAUNTED | AFFINITY_FOR_ARTIFACTS | IF_CREATURE | TO_LIBRARY_BOTTOM
                )
                || matches!(base, "PLAY" | "CAST_ONLY")
                    && (lessened(spending).is_some()
                        || surcharge(spending).is_some()
                        || spared_surcharge(spending).is_some()))
                && (base, spending) != ("PLAY", IF_CREATURE)
                || (base, spending) == ("CAST_WITHOUT_PAYING", TO_LIBRARY_BOTTOM)
                || (base, spending) == ("PLAY_WITHOUT_PAYING", WHILE_ON_TOP)
        }
        None => {
            matches!(
                mode,
                "CAST_ONLY"
                    | "CAST_DURING_NEXT_TURN"
                    | "PLAY_DURING_NEXT_TURN"
                    | "CAST_WITHOUT_PAYING"
                    | "PLAY_WITHOUT_PAYING"
                    | "CAST_FREE_DURING_NEXT_TURN"
                    | "PLAY_FREE_DURING_NEXT_TURN"
                    | "CAST_PAYING_LIFE"
                    | "PLAY_PAYING_LIFE"
                    | "CAST_AS_ADVENTURE"
                    | "CAST_WATERBENDING"
            ) || !(mode.starts_with("CAST_") || mode.starts_with("PLAY_"))
        }
    };
    (!known).then(|| format!("PLAY_PERMISSION_GRANT: alsoAs {mode} is unknown"))
}

/// REQ-ING-008. Why the `objects` of a `PLAY_LAND` prohibition would never describe a land that could
/// be played: they are a selector of cards where they are played from.
pub(super) fn land_ban_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if rule.kind != RuleKind::Prohibition
        || rule.params.get("action")?.as_str() != Some(crate::actions::ACTION_PLAY_LAND)
    {
        return None;
    }
    let raw = rule.params.get("objects")?;
    let read = match serde_json::from_value(raw.clone()) {
        Ok(ObjectSelectorAST::Ref(_)) => true,
        Ok(ObjectSelectorAST::Filter(f)) => {
            let from = |z: &Zone| {
                matches!(
                    z,
                    Zone::Hand | Zone::Library | Zone::Graveyard | Zone::Exile | Zone::Command
                )
            };
            f.count.is_none() && f.zones.is_some_and(|zones| zones.iter().any(from))
        }
        _ => false,
    };
    (!read).then(|| "PLAY_LAND: objects need the zones that the lands are played from".to_owned())
}

/// The action of a `ZONE_RULE` that lets its players plot the `objects` that are on top of their
/// library, which they may also look at.
const PLOT_FROM_TOP: &str = "PLOT_FROM_TOP";

/// REQ-ING-008. Why play would never read a rule about plotting from the library.
pub(super) fn plot_rule_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if rule.kind != RuleKind::ZoneRule || *rule.params.get("action")? != PLOT_FROM_TOP {
        return None;
    }
    let objects = rule.params.get("objects");
    let objects = objects.and_then(|raw| serde_json::from_value(raw.clone()).ok());
    let of_library = matches!(objects, Some(ObjectSelectorAST::Filter(f))
        if f.count.is_none() && f.zones.as_deref() == Some(&[Zone::Library]));
    let known = |key: &String| matches!(key.as_str(), "action" | "zone" | "objects" | "players");
    let sound = of_library
        && rule
            .params
            .get("zone")
            .is_some_and(|zone| zone == "LIBRARY")
        && rule.params.keys().all(known);
    (!sound).then(|| format!("{PLOT_FROM_TOP}: zone LIBRARY and objects of that zone"))
}

/// The permission source and ability, plus its exile-on-graveyard rider.
type LimitedCastRoute = ((ObjectId, String), bool);

impl World {
    /// CR 118.14. Retain both the timing and spell/land restrictions
    /// on permissions with a spending qualifier.
    fn grant_terms(
        grant: &crate::effects::PlayPermission,
    ) -> (Option<&str>, Option<fineprint_dsl::effect::SpendAs>) {
        use fineprint_dsl::effect::SpendAs;
        let mode = grant.also_as.as_deref();
        if let Some((base, permission)) = mode.and_then(|m| m.split_once(':'))
            && matches!(
                base,
                "PLAY"
                    | "CAST_ONLY"
                    | "PLAY_DURING_NEXT_TURN"
                    | "CAST_DURING_NEXT_TURN"
                    | "CAST_WITHOUT_PAYING"
                    | "PLAY_WITHOUT_PAYING"
            )
        {
            let spending = match permission {
                "ANY_TYPE" => Some(SpendAs::AnyType),
                "ANY_COLOR" => Some(SpendAs::AnyColor),
                "COLORLESS_AS_ANY_COLOR" => Some(SpendAs::ColorlessAsAnyColor),
                "SNOW_AS_ANY_COLOR" => Some(SpendAs::SnowAsAnyColor),
                _ => None,
            };
            return (Some(base), spending);
        }
        (mode, None)
    }

    fn grant_supports_mode(
        &self,
        req: &CastRequest,
        grant: &crate::effects::PlayPermission,
        expiry: &crate::effects::ExpiryHook,
    ) -> bool {
        if grant.object != req.object
            || grant.who != req.caster
            || !self.may_use_play_grant(grant, expiry, false)
        {
            return false;
        }
        let CastKind::Spell {
            cast_mode,
            face_index,
        } = &req.kind
        else {
            return false;
        };
        if grant.also_as.as_deref() == Some("CAST_AS_ADVENTURE") {
            return cast_mode == "NORMAL" && self.is_adventure_half(req.object, *face_index);
        }
        if grant_suffix(grant) == Some(IF_CREATURE)
            && !self.is_creature_spell(req.caster, req.object, *face_index, cast_mode)
        {
            return false;
        }
        if let Some(mode) = Self::priced_mode(grant) {
            return cast_mode == mode;
        }
        if cast_mode == "NORMAL" {
            return true;
        }
        // A zone-specific alternative cost provides a different route.
        let Some(record) = self.zones.object(req.object) else {
            return false;
        };
        let zone = super::environment::zone(record.zone.kind());
        let registry = crate::keywords::KeywordRegistry::with_all();
        self.alternative_modes(req.caster, &registry, req.object, unbound_from(zone))
            .contains(&cast_mode.as_str())
    }

    /// Whether this face of `object` would be a creature spell if `p` cast it in this way.
    fn is_creature_spell(&self, p: PlayerId, object: ObjectId, face: u32, mode: &str) -> bool {
        self.proposed_view(p, object, face, mode)
            .is_some_and(|v| v.characteristics.card_types.contains("Creature"))
    }

    /// CR 601.2f. What `req` costs more (life for a tax included) and how much generic mana less,
    /// by the permission that it is cast with.
    pub(super) fn permission_terms(
        &self,
        req: &CastRequest,
        during_resolution: bool,
    ) -> (Vec<CostAST>, u64) {
        let (mut price, less) = if during_resolution {
            (vec![], 0)
        } else {
            (self.permission_price(req), self.grant_discount(req))
        };
        if !during_resolution {
            price.extend(self.grant_surcharge(req, None));
        }
        price.extend(self.command_tax_in_life(req.object));
        if let Some((_, more)) = (self.play.nested_price.as_ref()).filter(|(o, _)| *o == req.object)
        {
            price.extend(more.iter().cloned());
        }
        (price, less)
    }

    /// CR 118.8, 601.2f. The generic mana that every resolved permission for `req` adds to its cost:
    /// the least of them, and nothing if one adds nothing. `spared` says whether the spell targets a
    /// creature that its caster controls; before the targets are known, whether it could.
    fn grant_surcharge(&self, req: &CastRequest, spared: Option<bool>) -> Option<CostAST> {
        let grants = self.play.hooks.grants.iter();
        let more = |grant| {
            let terms = grant_suffix(grant)?;
            let unless = || {
                let spared = spared
                    .unwrap_or_else(|| self.has_matching_target(req, &Self::own_creature_target()));
                spared_surcharge(terms).map(|n| if spared { 0 } else { n })
            };
            surcharge(terms).or_else(unless)
        };
        if !grants.clone().any(|(grant, _)| more(grant).is_some()) {
            return None;
        }
        let least = grants
            .filter(|(grant, expiry)| self.grant_supports_mode(req, grant, expiry))
            .map(|(grant, _)| more(grant).unwrap_or(0))
            .min()
            .filter(|n| *n > 0)?;
        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{least}}}")).ok()?;
        Some(CostAST::PayMana { mana })
    }

    /// The selector of the targets that [`spared_surcharge`] is about.
    fn own_creature_target() -> serde_json::Value {
        serde_json::json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]})
    }

    /// Whether the permission that `req` is cast with says `terms` after the colon.
    fn granted_with(&self, req: &CastRequest, terms: impl Fn(&str) -> bool) -> bool {
        self.play.hooks.grants.iter().any(|(grant, expiry)| {
            grant_suffix(grant).is_some_and(&terms) && self.grant_supports_mode(req, grant, expiry)
        })
    }

    /// CR 601.2f. The most generic mana by which a resolved permission for `req` reduces its cost.
    fn grant_discount(&self, req: &CastRequest) -> u64 {
        use crate::interp::InterpEnv;
        let p = req.caster;
        let grants = self.play.hooks.grants.iter();
        grants
            .filter_map(|(grant, expiry)| {
                let terms = grant_suffix(grant)?;
                let count = match terms {
                    UNDAUNTED => {
                        let mut all = self.players();
                        all.retain(|&other| InterpEnv::opponents(self, p, other));
                        all.len() as u64
                    }
                    AFFINITY_FOR_ARTIFACTS => {
                        let mut all = self.zones.contents(ZoneId::Battlefield);
                        all.retain(|&id| {
                            self.live_controller(id) == Some(p)
                                && InterpEnv::object(self, id).is_some_and(|v| {
                                    v.characteristics.card_types.contains("Artifact")
                                })
                        });
                        all.len() as u64
                    }
                    other => lessened(other)?,
                };
                self.grant_supports_mode(req, grant, expiry)
                    .then_some(count)
            })
            .max()
            .unwrap_or(0)
    }

    /// CR 715.2. Whether this face of `object` is its Adventure.
    fn is_adventure_half(&self, object: ObjectId, face_index: u32) -> bool {
        self.face_at(object, face_index)
            .is_some_and(|f| f.face_kind == fineprint_dsl::card::FaceKind::Adventure)
    }

    /// The only cast mode of a grant that comes with a price of its own (CR 118.9a).
    fn priced_mode(grant: &crate::effects::PlayPermission) -> Option<&'static str> {
        if Self::free_grant(grant) {
            return Some("WITHOUT_PAYING");
        }
        if grant.also_as.as_deref() == Some("CAST_WATERBENDING") {
            return Some(super::payments::WATERBENDING);
        }
        matches!(
            Self::grant_terms(grant).0,
            Some("CAST_PAYING_LIFE" | "PLAY_PAYING_LIFE")
        )
        .then_some(super::payments::PAYING_LIFE)
    }

    /// CR 611.2b. A permission for a card that stays on top of its library ends once another is there.
    fn end_grants_off_the_top(&mut self) {
        let bound = |g: &crate::effects::PlayPermission| grant_suffix(g) == Some(WHILE_ON_TOP);
        if !self.play.hooks.grants.iter().any(|(g, _)| bound(g)) {
            return;
        }
        let players = self.zones.players().into_iter();
        let tops: Vec<_> = players
            .filter_map(|p| self.library(p).first().copied())
            .collect();
        (self.play.hooks.grants).retain(|(g, _)| !bound(g) || tops.contains(&g.object));
    }

    fn free_grant(grant: &crate::effects::PlayPermission) -> bool {
        matches!(
            Self::grant_terms(grant).0,
            Some(
                "CAST_WITHOUT_PAYING"
                    | "PLAY_WITHOUT_PAYING"
                    | "CAST_FREE_DURING_NEXT_TURN"
                    | "PLAY_FREE_DURING_NEXT_TURN"
            )
        )
    }

    /// CR 601.3. The limited permission that `p` uses to play the land `object`, or to cast it as
    /// `cast` says: the oldest one, and none if something else allows the same play.
    fn spent_grant(
        &self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        object: ObjectId,
        cast: Option<&CastRequest>,
    ) -> Result<Option<u64>, Interrupt> {
        let mut groups = Vec::new();
        for (g, expiry) in &self.play.hooks.grants {
            let covers = match cast {
                Some(req) => self.grant_supports_mode(req, g, expiry),
                None => {
                    g.who == p && g.object == object && self.may_use_play_grant(g, expiry, true)
                }
            };
            if let Some((group, _)) = g.limit.filter(|_| covers)
                && !groups.contains(&group)
            {
                groups.push(group);
            }
        }
        let Some(&oldest) = groups.first() else {
            return Ok(None);
        };
        let mut other = self.clone();
        other.play.hooks.grants.retain(|(g, _)| g.limit.is_none());
        if other.play_allowed(p, object, cast) {
            return Ok(None);
        }
        if groups.len() == 1 {
            return Ok(Some(oldest));
        }
        // CR 601.2b. Several of them allow this play, and only the one that the player names is
        // used up.
        let labels: Vec<String> = (groups.iter().enumerate())
            .map(|(i, group)| self.grant_label(i + 1, *group, object))
            .collect();
        let word = replacement::text(choices, p, object, "ANCHOR_WORD", labels.clone())?;
        let at = labels.iter().position(|l| *l == word);
        Ok(at.and_then(|at| groups.get(at).copied()))
    }

    /// The words for the permission `group` among several for `object`: what else it is for. A card
    /// that is face down is only counted.
    fn grant_label(&self, number: usize, group: u64, object: ObjectId) -> String {
        let mut others = BTreeSet::new();
        for (g, _) in &self.play.hooks.grants {
            if g.object != object && g.limit.is_some_and(|(id, _)| id == group) {
                others.insert(g.object);
            }
        }
        let mut names = Vec::new();
        let mut hidden = 0_usize;
        for id in others {
            let open = self.zones.object(id).is_some_and(|o| {
                matches!(o.zone, ZoneId::Exile | ZoneId::Graveyard(_)) && !o.face_down
            });
            match crate::interp::InterpEnv::object(self, id).filter(|_| open) {
                Some(view) => names.extend(view.characteristics.names),
                None => hidden += 1,
            }
        }
        if hidden > 0 {
            names.push(format!("{hidden} hidden"));
        }
        let names = names.join(", ").replace(char::is_control, " ");
        format!("Permission {number} ({names})")
    }

    /// Whether `p` may play the land `object`, or cast it as `cast` says.
    pub(super) fn play_allowed(
        &self,
        p: PlayerId,
        object: ObjectId,
        cast: Option<&CastRequest>,
    ) -> bool {
        match cast.map(|req| &req.kind) {
            Some(CastKind::Spell {
                face_index,
                cast_mode,
            }) => self.cast_candidates(p).iter().any(|c| {
                c.object == object && c.face_index == *face_index && c.cast_mode == *cast_mode
            }),
            _ => self.land_candidates(p).iter().any(|c| c.object == object),
        }
    }

    /// CR 601.3, 614.1c. Whether only a permission after which the permanent enters tapped allows
    /// this play.
    fn tapped_by_grant(&self, p: PlayerId, object: ObjectId, cast: Option<&CastRequest>) -> bool {
        let gives = |g: &crate::effects::PlayPermission| {
            g.enters_tapped && g.who == p && g.object == object
        };
        if !self.play.hooks.grants.iter().any(|(g, _)| gives(g)) {
            return false;
        }
        let mut other = self.clone();
        other.play.hooks.grants.retain(|(g, _)| !gives(g));
        !other.play_allowed(p, object, cast)
    }

    /// Whether the limited permission of `source` under `key` says that the permanent enters
    /// tapped.
    fn tapped_by_rule(&self, source: ObjectId, key: &str) -> bool {
        let rules = self.play.rules.entries(RuleKind::CastPermission);
        rules.iter().any(|entry| {
            let params = &entry.modification.params;
            entry.source == Some(source)
                && params.get("usageKey").is_some_and(|k| k == key)
                && params.get("entersTapped").is_some_and(|v| v == true)
        })
    }

    /// CR 609.4. Whether a permission lets `p` treat the card of another player as one in their own
    /// graveyard.
    fn counts_as_own_grave(&self, p: PlayerId, object: ObjectId) -> bool {
        let rules = self.play.rules.applying(RuleKind::CastPermission, p);
        self.zones.object(object).is_some_and(|o| o.owner != p)
            && rules
                .filter(|e| super::cost_laws::as_yours(e))
                .any(|e| (0..=1).any(|f| self.permission_covers(e, p, object, f, Some("NORMAL"))))
    }

    /// The permission of a permanent for one land each turn that `p` needs to play `object`, if no
    /// other permission allows it. The oldest permanent serves first.
    fn limited_land(&self, p: PlayerId, object: ObjectId) -> Option<(ObjectId, String)> {
        let keys = |w: &World| -> Vec<(ObjectId, String)> {
            let rules = w.play.rules.applying(RuleKind::PlayPermission, p);
            rules
                .filter_map(|entry| {
                    let key = entry.modification.params.get("usageKey")?.as_str()?;
                    Some((entry.source?, key.to_owned()))
                })
                .collect()
        };
        let mut other = self.clone();
        let mut last = None;
        for key in keys(self) {
            if !other.play_allowed(p, object, None) {
                break;
            }
            other.play.use_cast_permission(&key);
            other.refresh_rules().ok()?;
            last = Some(key);
        }
        last.filter(|_| !other.play_allowed(p, object, None))
    }

    /// CR 608.2c. Carries out `steps` of a limited permission for `played`, the spell that was cast
    /// or the land that was played with it. They were read before the play.
    fn after_limited_play(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        steps: Option<(ObjectId, PlayerId, serde_json::Value)>,
        played: ObjectId,
    ) -> Result<(), Interrupt> {
        let Some((source, controller, steps)) = steps else {
            return Ok(());
        };
        let steps: Vec<fineprint_dsl::effect::Instruction> =
            serde_json::from_value(steps).map_err(broken)?;
        let mut ctx = super::environment::context(controller, source);
        ctx.bindings.insert(
            "$played".into(),
            vec![crate::interp::Referent::Object(played)],
        );
        for step in &steps {
            self.instruction(choices, &ctx, step)?;
        }
        Ok(())
    }

    /// The instructions of [`THEN`] of the limited permission `key`, with its source and controller.
    fn follow_up_of(
        &self,
        key: &(ObjectId, String),
    ) -> Option<(ObjectId, PlayerId, serde_json::Value)> {
        let of = |kind| self.play.rules.entries(kind).iter();
        let mut entries = of(RuleKind::CastPermission).chain(of(RuleKind::PlayPermission));
        entries.find_map(|entry| {
            let params = &entry.modification.params;
            let own = entry.source == Some(key.0)
                && params.get("usageKey").and_then(|k| k.as_str()) == Some(&key.1);
            Some((
                key.0,
                entry.controller,
                params.get(THEN).filter(|_| own)?.clone(),
            ))
        })
    }

    /// Takes one play of `p` from the limited permission `group`, which ends with the last one.
    fn spend_grant(&mut self, p: PlayerId, group: Option<u64>) {
        let Some(group) = group else { return };
        self.play
            .hooks
            .grants
            .retain_mut(|(g, _)| match &mut g.limit {
                Some((of, left)) if *of == group && g.who == p => {
                    *left = left.saturating_sub(1);
                    *left > 0
                }
                _ => true,
            });
    }

    // CR 601.3. Spending a permission is distinct from casting the
    // same card by another route. Choose before announcement, record
    // after a committed payment. Nested casts have their own permission.
    fn limited_cast_route(
        &self,
        req: &CastRequest,
        ctx: &mut ChoiceContext<'_>,
    ) -> Result<Option<LimitedCastRoute>, Interrupt> {
        use crate::choice::*;
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return Ok(None);
        };
        let zone = match self.zones.object(req.object).map(|card| card.zone) {
            // Whether a permission reaches the graveyards of others is up to `permission_covers`.
            Some(ZoneId::Graveyard(_)) => "GRAVEYARD",
            Some(ZoneId::Hand(p)) if p == req.caster && cast_mode == "WITHOUT_PAYING" => "HAND",
            Some(ZoneId::Library(p))
                if p == req.caster && self.library_top_seen(p) == Some(req.object) =>
            {
                "LIBRARY"
            }
            Some(ZoneId::Exile) => "EXILE",
            _ => return Ok(None),
        };
        let routes: Vec<_> = self
            .play
            .rules
            .applying(RuleKind::CastPermission, req.caster)
            .filter_map(|entry| {
                let params = &entry.modification.params;
                let key = params.get("usageKey")?.as_str()?;
                let source = entry.source?;
                (key.starts_with("turn.accepted.cast.")
                    && params.get("zone").is_some_and(|z| z == zone)
                    && entry.action() == Some(crate::actions::ACTION_CAST)
                    && self.permission_covers(
                        entry,
                        req.caster,
                        req.object,
                        *face_index,
                        Some(cast_mode),
                    ))
                .then(|| {
                    (
                        (source, key.to_owned()),
                        params.get("exileOnGraveyard").is_some_and(|v| v == true),
                    )
                })
            })
            .collect();
        if routes.is_empty() {
            return Ok(None);
        }
        let from = match zone {
            "GRAVEYARD" => Some(Zone::Graveyard),
            "LIBRARY" if cast_mode != "WITHOUT_PAYING" => Some(Zone::Library),
            "EXILE" if cast_mode != "WITHOUT_PAYING" => Some(Zone::Exile),
            _ => None,
        };
        if let Some(from) = from
            && cast_mode != "NORMAL"
            && !self
                .alternative_modes(
                    req.caster,
                    &crate::keywords::KeywordRegistry::with_all(),
                    req.object,
                    unbound_from(from),
                )
                .contains(&cast_mode.as_str())
        {
            return Ok(None);
        }
        // Reuse ordinary permission discovery, including self-casts,
        // flashback, face choices and active grants from resolution.
        let mut ordinary = self.clone();
        for (key, _) in &routes {
            ordinary.play.use_cast_permission(key);
        }
        ordinary
            .play
            .hooks
            .grants
            .retain(|(g, _)| !g.exile_on_graveyard);
        ordinary.refresh_rules()?;
        let plain = crate::actions::priority_actions(&ordinary, req.caster).contains(
            &ChoiceResponse::InitiateCast {
                object: req.object,
                face_index: *face_index,
                cast_mode: cast_mode.clone(),
            },
        );
        if routes.len() == 1 && !plain {
            return Ok(routes.into_iter().next());
        }
        let mut labels = Vec::new();
        if plain {
            labels.push("Cast without using a limited permission".to_owned());
        }
        for (ordinal, ((source, _), redirect)) in routes.iter().enumerate() {
            let rider = if *redirect {
                " and exile instead of the graveyard"
            } else {
                ""
            };
            labels.push(format!(
                "Use permission {} from permanent {}{rider}",
                ordinal + 1,
                source.get()
            ));
        }
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: req.caster,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: "CR 601.3".into(),
                source: Some(req.object),
            },
            min: 1,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectModes { modes: vec![0] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels,
                repeats_allowed: false,
                mode_costs: vec![],
            },
        };
        let response = ctx.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes } = response else {
            return Err(failure("expected a permission".into()));
        };
        match modes.as_slice() {
            [0] if plain => Ok(None),
            [index] => routes
                .get(*index as usize - usize::from(plain))
                .cloned()
                .map(Some)
                .ok_or_else(|| failure("invalid permission".into())),
            _ => Err(failure("expected a single permission".into())),
        }
    }

    /// CR 118.14, 601.3, 614.1a. A different permission may allow the
    /// same spell without the exile replacement. Do not charge one
    /// permission's price while using another's spending benefit.
    fn cast_route(
        &self,
        req: &CastRequest,
        ctx: &mut ChoiceContext<'_>,
        nested: bool,
    ) -> Result<(bool, Option<fineprint_dsl::effect::SpendAs>), Interrupt> {
        use crate::choice::*;
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return Ok((false, None));
        };
        if nested
            || !self
                .play
                .hooks
                .grants
                .iter()
                .any(|(g, d)| g.exile_on_graveyard && self.grant_supports_mode(req, g, d))
        {
            return Ok((false, self.cast_spending(req)));
        }
        let mut ordinary = self.clone();
        ordinary
            .play
            .hooks
            .grants
            .retain(|(g, _)| !g.exile_on_graveyard);
        let plain = ordinary.cast_candidates(req.caster).iter().any(|c| {
            c.object == req.object && c.face_index == *face_index && c.cast_mode == *cast_mode
        });
        let mut marked = self.clone();
        marked
            .play
            .hooks
            .grants
            .retain(|(g, _)| g.exile_on_graveyard);
        if !plain {
            return Ok((true, marked.cast_spending(req)));
        }
        if marked
            .spell_face(req.object, *face_index, cast_mode)
            .is_none_or(|f| !marked.castable(req, f))
        {
            return Ok((false, ordinary.cast_spending(req)));
        }
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: req.caster,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: "CR 601.3".into(),
                source: Some(req.object),
            },
            min: 1,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectModes { modes: vec![0] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels: vec![
                    "Cast without the exile replacement".into(),
                    "Cast with exile instead of the graveyard".into(),
                ],
                repeats_allowed: false,
                mode_costs: vec![],
            },
        };
        let response = ctx.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes } = response else {
            return Err(failure("expected a casting permission".into()));
        };
        Ok(if modes.first() == Some(&1) {
            (true, marked.cast_spending(req))
        } else {
            (false, ordinary.cast_spending(req))
        })
    }

    pub(super) fn cast_spending(
        &self,
        req: &CastRequest,
    ) -> Option<fineprint_dsl::effect::SpendAs> {
        use fineprint_dsl::effect::SpendAs;
        if !matches!(req.kind, CastKind::Spell { .. }) {
            return None;
        }
        if let Some((id, spending)) = self.play.spending
            && id == req.object
        {
            return spending;
        }
        let mut best = None;
        for (grant, expiry) in &self.play.hooks.grants {
            if let Some(spending) = Self::grant_terms(grant).1
                && self.grant_supports_mode(req, grant, expiry)
            {
                // CR 609.4b. The widest of several permissions.
                if best != Some(SpendAs::AnyColor) || spending == SpendAs::AnyType {
                    best = Some(spending);
                }
                if spending == SpendAs::AnyType {
                    break;
                }
            }
        }
        if best != Some(SpendAs::AnyType)
            && let Some(spending) = self.permission_spending(req)
        {
            best = Some(best.unwrap_or(spending)).map(|b| {
                if spending == SpendAs::AnyType
                    || matches!(b, SpendAs::ColorlessAsAnyColor | SpendAs::SnowAsAnyColor)
                {
                    spending
                } else {
                    b
                }
            });
        }
        best
    }

    // CR 305.1, 601.2a, 701.18b. A permission to cast a spell
    // doesn't also authorize playing a land face. "During" delays
    // the start of a permission until the next actual turn of the
    // named player, including extra and shared turns.
    fn may_use_play_grant(
        &self,
        grant: &crate::effects::PlayPermission,
        expiry: &crate::effects::ExpiryHook,
        land: bool,
    ) -> bool {
        // CR 406.3. Do not leak an unknown face through a list of
        // available lands or spells after a face-down pile is shuffled.
        if self
            .zones
            .object(grant.object)
            .is_some_and(|o| o.face_down && o.zone == ZoneId::Exile)
            && self
                .play
                .knowledge
                .can_identify(&self.zones, grant.who, grant.object)
                != Ok(true)
        {
            return false;
        }
        // CR 601.3. A permission with a condition holds whenever the condition does.
        if let Some(condition) = &grant.only_if {
            let mut ctx = crate::interp::EvalContext::new(grant.who);
            ctx.source = grant.source;
            if !crate::interp::eval_predicate_player(self, &ctx, condition, grant.who)
                .unwrap_or(false)
            {
                return false;
            }
        }
        let mode = Self::grant_terms(grant).0;
        if land
            && matches!(
                mode,
                Some(
                    "CAST_ONLY"
                        | "CAST_DURING_NEXT_TURN"
                        | "CAST_WITHOUT_PAYING"
                        | "CAST_FREE_DURING_NEXT_TURN"
                        | "CAST_PAYING_LIFE"
                        | "CAST_AS_ADVENTURE"
                        | "CAST_WATERBENDING"
                )
            )
        {
            return false;
        }
        if !matches!(
            mode,
            Some(
                "CAST_DURING_NEXT_TURN"
                    | "PLAY_DURING_NEXT_TURN"
                    | "CAST_FREE_DURING_NEXT_TURN"
                    | "PLAY_FREE_DURING_NEXT_TURN"
            )
        ) {
            return true;
        }
        let crate::effects::ExpiryHook::CleanupOfNextTurnOf { player, after_turn } = expiry else {
            return false;
        };
        let turn = self.game.turn();
        turn.turn_number() > *after_turn
            && turn
                .active_player()
                .is_some_and(|active| crate::format::paired::allied(&self.game, active, *player))
    }
}

impl ActionHost for World {
    fn activation_has_tap(&self, c: &AbilityCandidate) -> bool {
        self.activation(c.object, &c.ability_id)
            .map_or(c.is_mana_ability && c.requires_tap_symbol, |a| {
                a.cost.contains(&CostAST::TapSource)
            })
    }
    fn activation_is_kind(&self, c: &AbilityCandidate, kind: &str) -> bool {
        self.is_kind_of_activation(c.object, &c.ability_id, kind)
    }
    fn rule_set(&self) -> &RuleSet {
        &self.play.rules
    }
    fn permission_covers(
        &self,
        entry: &RuleEntry,
        player: PlayerId,
        object: ObjectId,
        face_index: u32,
        cast_mode: Option<&str>,
    ) -> bool {
        let entry = &*entry_for(entry, player);
        if entry.modification.kind == RuleKind::CastPermission
            && entry
                .modification
                .params
                .get("onlyMode")
                .is_some_and(|mode| mode.as_str() != cast_mode)
        {
            return false;
        }
        // CR 118.9. A permission with a price covers only the cast for that price.
        if super::payments::library_price(entry).is_some() && cast_mode != Some("ALTERNATIVE") {
            return false;
        }
        // CR 601.3. Cards of other players only if it says so, and the top card (CR 404.2).
        if let Some(ZoneId::Graveyard(owner)) = self.zones.object(object).map(|o| o.zone)
            && (owner != player && !super::cost_laws::any_graveyard(entry)
                || super::cost_laws::top_only(entry)
                    && self.zones.contents(ZoneId::Graveyard(owner)).first() != Some(&object))
        {
            return false;
        }
        if !entry.modification.params.contains_key("objects") {
            return true;
        }
        let mode = cast_mode.unwrap_or("NORMAL");
        let Some(mut view) = self.proposed_view(player, object, face_index, mode) else {
            return false;
        };
        // "Spells" are on the stack; a grant may instead describe the card where it is.
        if cast_mode.is_some() && self.covers(entry, &view) {
            return true;
        }
        // CR 601.2a. A proposed spell is already on the stack: then it is where it was cast from.
        self.cast_from(object).is_some_and(|from| {
            view.zone = super::environment::zone(from.kind());
            self.covers(entry, &view)
        })
    }
    fn prohibition_covers(
        &self,
        entry: &RuleEntry,
        player: PlayerId,
        object: ObjectId,
        spell: Option<(u32, &str)>,
    ) -> bool {
        use crate::interp::InterpEnv;
        // CR 307.5, 601.3. "Only any time they could cast a sorcery" prohibits casting at every
        // other time. A malformed value prohibits nothing (R12).
        if let Some(window) = entry.modification.params.get("exceptTiming")
            && (window != "SORCERY" || self.timing(player).sorcery_timing())
        {
            return false;
        }
        // CR 107.3a. A rule about X only bounds what is announced.
        if super::symbols::states_x(&entry.modification) {
            return false;
        }
        if !crate::actions::describes_objects(entry) {
            return true;
        }
        match spell {
            Some((face, mode)) => self.permission_covers(entry, player, object, face, Some(mode)),
            None => InterpEnv::object(self, object)
                .or_else(|| InterpEnv::lki(self, object))
                .is_some_and(|view| self.covers(entry, &view)),
        }
    }
    fn timing(&self, player: PlayerId) -> TimingContext {
        TimingContext {
            player,
            active_player: self.game.turn().active_player().map(|active| {
                if crate::format::paired::allied(&self.game, active, player) {
                    player
                } else {
                    active
                }
            }),
            phase: self.events.phase(),
            step: self.events.step(),
            stack_empty: self.stack_is_empty(),
        }
    }
    fn lands_played_this_turn(&self, p: PlayerId) -> i64 {
        self.play.lands.get(&p).copied().unwrap_or_default()
    }
    fn land_candidates(&self, p: PlayerId) -> Vec<LandCandidate> {
        let hand = self
            .zones
            .contents(ZoneId::Hand(p))
            .into_iter()
            .map(|id| (id, Zone::Hand, None));
        let grants = self.play.hooks.grants.iter().filter_map(|(grant, expiry)| {
            let zone = self.zones.object(grant.object)?.zone;
            (grant.who == p
                && zone != ZoneId::Hand(p)
                && self.may_use_play_grant(grant, expiry, true))
            .then(|| {
                (
                    grant.object,
                    super::environment::zone(zone.kind()),
                    Some("PLAY_PERMISSION".to_owned()),
                )
            })
        });
        let mut out = vec![];
        let discarded = self
            .play
            .discarded
            .iter()
            .copied()
            .filter(|&object| {
                self.zones
                    .object(object)
                    .is_some_and(|o| o.zone == ZoneId::Graveyard(p))
                    && self.cost_rules(object, 0).iter().any(|r| {
                        r.kind == fineprint_dsl::ability::RuleKind::PlayPermission
                            && r.params.get("keyword").is_some_and(|k| k == "MAYHEM")
                    })
            })
            .map(|object| (object, Zone::Graveyard, Some("MAYHEM".to_owned())));
        let static_grants = self
            .granted_cards(
                p,
                RuleKind::PlayPermission,
                crate::actions::ACTION_PLAY_LAND,
            )
            .into_iter()
            .map(|(id, zone)| (id, zone, None));
        for (object, zone, permission) in hand.chain(grants).chain(discarded).chain(static_grants) {
            for face_index in 0..=1 {
                if self
                    .face_at(object, face_index)
                    .is_some_and(|f| has_type(f, "Land"))
                {
                    out.push(LandCandidate {
                        object,
                        zone,
                        face_index,
                        own_permission: permission.clone(),
                    });
                }
            }
        }
        out
    }
    fn cast_candidates(&self, p: PlayerId) -> Vec<CastCandidate> {
        let mut origins: Vec<_> = self
            .zones
            .contents(ZoneId::Hand(p))
            .into_iter()
            .map(|o| (o, Zone::Hand, "NORMAL", None))
            .collect();
        let registry = crate::keywords::KeywordRegistry::with_all();
        for id in self.zones.contents(ZoneId::Command) {
            if self.can_cast_command(id, p) {
                origins.push((id, Zone::Command, "NORMAL", Some("COMMAND".into())))
            }
        }
        // CR 601.2b, 702.180a. An alternative with a zone restriction grants
        // permission only from that zone. The others apply wherever the card
        // may be cast, the command zone included (CR 118.9, 702.37c, 903.8).
        for (object, zone, _, permission) in origins.clone() {
            let from = if zone == Zone::Hand {
                "HAND"
            } else {
                "COMMAND"
            };
            for mode in self.alternative_modes(p, &registry, object, Some(from)) {
                origins.push((object, zone, mode, permission.clone()));
            }
        }
        // CR 113.6, 601.3. A source-specific permission is distinct
        // from a resolved grant and cannot apply to a second card.
        let mut self_cast = Vec::new();
        for object in self.zones.contents(ZoneId::Graveyard(p)) {
            let rules = self.cost_rules(object, 0);
            for rule in &rules {
                if Self::own_cast_permission(rule, "GRAVEYARD") {
                    if let Some(mode) = rule.params.get("onlyMode") {
                        // CR 118.8, 118.9. The attached price belongs
                        // only to this permission, never to other casts.
                        if let Some(price) = match mode.as_str() {
                            Some("GRAVEYARD_ALTERNATIVE") => Some("GRAVEYARD_ALTERNATIVE"),
                            Some("GRAVEYARD_ADDITIONAL")
                                if self.face(object).is_some_and(|f| f.mana_cost.is_some()) =>
                            {
                                Some("GRAVEYARD_ADDITIONAL")
                            }
                            _ => None,
                        } && rule.cost.as_ref().is_some_and(|cost| !cost.is_empty())
                            && rules
                                .iter()
                                .filter(|r| {
                                    Self::own_cast_permission(r, "GRAVEYARD")
                                        && r.params.get("onlyMode") == Some(mode)
                                })
                                .count()
                                == 1
                        {
                            origins.push((
                                object,
                                Zone::Graveyard,
                                price,
                                Some("OWN_GRAVEYARD".into()),
                            ));
                            continue;
                        }
                        // An explicit permission can name an otherwise
                        // zone-bound alternative cost. Do not offer the
                        // normal cost or a keyword the card lacks.
                        if let Some(mode) = match mode.as_str() {
                            Some("WARP") => Some("WARP"),
                            Some("BLITZ") => Some("BLITZ"),
                            Some("MUTATE") => Some("MUTATE"),
                            Some("BESTOW") => Some("BESTOW"),
                            _ => None,
                        } && rules.iter().any(|r| {
                            r.kind == RuleKind::AltCostGrant
                                && r.params.get("keyword").is_some_and(|v| v == mode)
                        }) {
                            origins.push((
                                object,
                                Zone::Graveyard,
                                mode,
                                Some("OWN_GRAVEYARD".into()),
                            ));
                        }
                    } else {
                        self_cast.push((
                            object,
                            Zone::Graveyard,
                            "NORMAL",
                            Some("OWN_GRAVEYARD".into()),
                        ));
                    }
                }
                if rule.kind == fineprint_dsl::ability::RuleKind::PlayPermission
                    && rule.params.get("keyword").is_some_and(|k| k == "MAYHEM")
                {
                    origins.push((object, Zone::Graveyard, "NORMAL", Some("MAYHEM".into())));
                }
                if rule.kind == fineprint_dsl::ability::RuleKind::CastPermission
                    && rule
                        .params
                        .get("keyword")
                        .is_some_and(|v| v == "JUMP_START")
                    && self
                        .face(object)
                        .is_some_and(|f| has_type(f, "Instant") || has_type(f, "Sorcery"))
                    && !self.zones.is_empty(ZoneId::Hand(p))
                {
                    origins.push((
                        object,
                        Zone::Graveyard,
                        "JUMP_START",
                        Some("JUMP_START".into()),
                    ));
                }
                if rule.kind == fineprint_dsl::ability::RuleKind::AltCostGrant
                    && rule
                        .params
                        .get("from")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| a.iter().any(|z| z == "GRAVEYARD"))
                    && let Some(name) = rule.params.get("keyword").and_then(|v| v.as_str())
                    && crate::keywords::cost_kind(name)
                        == Some(crate::keywords::CostKind::Alternative)
                    && let Some(mode) = registry.get(name).map(|m| m.id)
                {
                    origins.push((object, Zone::Graveyard, mode, Some(mode.into())));
                }
            }
        }
        for object in self.zones.contents(ZoneId::Exile) {
            if self
                .zones
                .object(object)
                .is_some_and(|o| o.owner == p && !o.face_down)
                && self.cost_rules(object, 0).iter().any(|r| {
                    Self::own_cast_permission(r, "EXILE") && !r.params.contains_key("onlyMode")
                })
            {
                self_cast.push((object, Zone::Exile, "NORMAL", Some("OWN_EXILE".into())));
            }
            // CR 118.9, 601.3. The rule of another object names the zone and the cost.
            if self
                .zones
                .object(object)
                .is_some_and(|o| o.owner == p && !o.face_down)
            {
                for name in self.stated_exile_costs(object) {
                    if let Some(mode) = registry.get(&name).map(|m| m.id) {
                        origins.push((object, Zone::Exile, mode, Some(mode.into())));
                    }
                }
            }
            if self.prepared_cast_source(object, p).is_some() {
                origins.push((object, Zone::Exile, "NORMAL", Some("PREPARED".into())));
            }
        }
        // CR 601.3. Permissions to cast the card, whatever its cost.
        let mut general = vec![];
        let mut sides = vec![];
        let mut creatures = vec![];
        for (&object, (player, turn, kind)) in &self.play.exiled {
            if kind == "ADVENTURE" {
                if *player == p
                    && self
                        .zones
                        .object(object)
                        .is_some_and(|o| o.zone == ZoneId::Exile)
                {
                    general.push((object, Zone::Exile, "NORMAL", Some(kind.clone())));
                }
                continue;
            }
            // CR 702.143a. A foretold card is cast for a foretell cost that it has now. A granted
            // one may not have followed it to exile (CR 400.7).
            if kind == "FORETELL" && !self.has_cost_for(object, kind) {
                continue;
            }
            if *player == p
                && (kind == "AIRBEND" || self.game.turn().turn_number() > *turn)
                && self
                    .zones
                    .object(object)
                    .is_some_and(|o| o.zone == ZoneId::Exile)
            {
                // CR 702.185a, 118.9. Warp leaves a permission without a cost of its own.
                let list = if kind == "WARPED" {
                    &mut general
                } else {
                    &mut origins
                };
                list.push((object, Zone::Exile, kind.as_str(), Some(kind.clone())));
            }
        }
        for (grant, expiry) in &self.play.hooks.grants {
            if grant.who == p
                && self.may_use_play_grant(grant, expiry, false)
                && let Some(o) = self.zones.object(grant.object)
            {
                // CR 118.9a. A granted alternative price can't be
                // combined with another one. Other permissions for
                // this object may independently allow normal casting.
                let priced = Self::priced_mode(grant);
                let side = grant.also_as.as_deref() == Some("CAST_AS_ADVENTURE");
                let creature = grant_suffix(grant) == Some(IF_CREATURE);
                let list = if side {
                    &mut sides
                } else if creature {
                    &mut creatures
                } else if priced.is_some() {
                    &mut origins
                } else {
                    &mut general
                };
                list.push((
                    grant.object,
                    super::environment::zone(o.zone.kind()),
                    priced.unwrap_or("NORMAL"),
                    Some(
                        if side {
                            "AS_ADVENTURE"
                        } else if creature {
                            "CREATURE_SPELL"
                        } else {
                            "PLAY_PERMISSION"
                        }
                        .into(),
                    ),
                ));
            }
        }
        // CR 118.9a. A free cast from the hand or library is not an
        // unrestricted permission to cast another face at normal cost.
        for entry in self.play.rules.applying(RuleKind::CastPermission, p) {
            let params = &entry.modification.params;
            if !params
                .get("onlyMode")
                .is_some_and(|m| m == "WITHOUT_PAYING")
                || !params.contains_key("usageKey")
            {
                continue;
            }
            let zone = match params.get("zone").and_then(serde_json::Value::as_str) {
                Some("HAND") => Zone::Hand,
                Some("LIBRARY") => Zone::Library,
                Some("EXILE") => Zone::Exile,
                _ => continue,
            };
            let cards = match zone {
                Zone::Hand => self.zones.contents(ZoneId::Hand(p)),
                Zone::Exile => {
                    let mut cards = self.zones.contents(ZoneId::Exile);
                    cards.retain(|&id| self.zones.object(id).is_some_and(|o| !o.face_down));
                    cards
                }
                _ => self.library_top_seen(p).into_iter().collect(),
            };
            for object in cards {
                origins.push((object, zone, "WITHOUT_PAYING", Some("LIMITED_FREE".into())));
            }
        }
        general.extend(
            self.granted_cards(p, RuleKind::CastPermission, crate::actions::ACTION_CAST)
                .into_iter()
                .map(|(object, zone)| (object, zone, "NORMAL", None)),
        );
        // CR 118.9, 702.37c. A permission to cast the card allows its alternative
        // costs too, except one bound to a zone, which has its own permission.
        general.extend(self_cast);
        // A permission for creature spells comes after the ones for every spell.
        general.extend(creatures);
        for (object, zone, normal, permission) in general {
            origins.push((object, zone, normal, permission.clone()));
            for mode in self.alternative_modes(p, &registry, object, unbound_from(zone)) {
                origins.push((object, zone, mode, permission.clone()));
            }
            // CR 609.4. As though the card were in their own graveyard.
            if zone == Zone::Graveyard && self.counts_as_own_grave(p, object) {
                for mode in self.alternative_modes(p, &registry, object, Some("GRAVEYARD")) {
                    origins.push((object, zone, mode, permission.clone()));
                }
            }
        }
        // A permission for one half comes after the ones for the whole card.
        origins.extend(sides);
        // Alternate costs are chosen by index during announcement. Repeated
        // instances share one cast action for each mode.
        let mut seen = std::collections::BTreeSet::new();
        origins
            .into_iter()
            .filter(|(object, _, mode, _)| seen.insert((*object, *mode)))
            .flat_map(|(object, zone, mode, permission)| {
                (0..=1).map(move |index| (object, zone, mode, permission.clone(), index))
            })
            .filter_map(|(object, zone, mode, own_permission, face_index)| {
                if face_index != 0
                    && matches!(
                        own_permission.as_deref(),
                        Some("ADVENTURE" | "OWN_GRAVEYARD" | "OWN_EXILE")
                    )
                {
                    return None;
                }
                // CR 715.3a. "As an Adventure" allows the other half alone.
                if own_permission.as_deref() == Some("AS_ADVENTURE")
                    && !self.is_adventure_half(object, face_index)
                {
                    return None;
                }
                if own_permission.as_deref() == Some("CREATURE_SPELL")
                    && !self.is_creature_spell(p, object, face_index, mode)
                {
                    return None;
                }
                if own_permission.as_deref() == Some("LIMITED_FREE")
                    && !self
                        .play
                        .rules
                        .applying(RuleKind::CastPermission, p)
                        .any(|entry| {
                            let params = &entry.modification.params;
                            params.contains_key("usageKey")
                                && params.get("onlyMode").is_some_and(|m| m == mode)
                                && params.get("zone").is_some_and(|z| {
                                    z == match zone {
                                        Zone::Hand => "HAND",
                                        Zone::Exile => "EXILE",
                                        _ => "LIBRARY",
                                    }
                                })
                                && self.permission_covers(entry, p, object, face_index, Some(mode))
                        })
                {
                    return None;
                }
                // CR 712.8c. A transformed cast is judged by the back face alone.
                if mode == "ALTERNATIVE"
                    && !self
                        .cost_rules(object, face_index)
                        .iter()
                        .any(Self::printed_alternative)
                    && self.granted_alternatives(p, object, face_index).is_empty()
                {
                    return None;
                }
                let f = self.spell_face(object, face_index, mode)?;
                if f.abilities.iter().any(
                    |a| matches!(a,AbilityAST::Activated(a) if super::carnival::augment(&a.effect)),
                ) {
                    return None;
                }
                if f.face_kind == fineprint_dsl::card::FaceKind::PrepareSpell
                    && own_permission.as_deref() != Some("PREPARED")
                {
                    return None;
                }
                if mode == "SNEAK"
                    && (self.events.step() != Some(Step::DeclareBlockers)
                        || self.game.turn().active_player() != Some(p)
                        || !self.permanents.ids().into_iter().any(|id| {
                            self.live_controller(id) == Some(p) && self.sneak_target(id).is_some()
                        }))
                {
                    return None;
                }
                if mode == "BEAM_ME_UP" && !has_type(f, "Instant") && !has_type(f, "Sorcery") {
                    return None;
                }
                let face_down = matches!(mode, "MORPH" | "DISGUISE");
                if (face_down && face_index != 0) || (!face_down && has_type(f, "Land")) {
                    return None;
                }
                let req = CastRequest {
                    caster: p,
                    object,
                    kind: CastKind::Spell {
                        face_index,
                        cast_mode: mode.into(),
                    },
                };
                if !self.castable(&req, f) {
                    return None;
                }
                Some(CastCandidate {
                    object,
                    face_index,
                    zone,
                    cast_mode: mode.into(),
                    is_land: false,
                    instant_timing: !face_down
                        && mode != "PLOT"
                        && (mode == "SNEAK"
                            || (mode == "NORMAL"
                                && keyword(f, "OFFERING")
                                && self.has_offering(&req))
                            || has_type(f, "Instant")
                            || keyword(f, "Flash")
                            || self.own_flash(&req).iter().any(|rule| {
                                rule.params.get("ifAdditional").is_none_or(|key| {
                                    key.as_str().is_some_and(|k| {
                                        self.offered_with_payment(&req, f, true, Some(k))
                                    })
                                }) && rule
                                    .params
                                    .get("ifTargetMatches")
                                    .is_none_or(|raw| self.has_matching_target(&req, raw))
                            })),
                    own_permission,
                })
            })
            .collect()
    }
    fn ability_candidates(&self, p: PlayerId) -> Vec<AbilityCandidate> {
        let mut out = vec![];
        for (object, ability_id) in self.mana_abilities(p) {
            out.push(AbilityCandidate {
                object,
                requires_tap_symbol: self
                    .activation(object, &ability_id)
                    .is_none_or(|a| a.cost.contains(&CostAST::TapSource)),
                ability_id,
                zone: self.zones.object(object).map_or(Zone::Battlefield, |o| {
                    super::environment::zone(o.zone.kind())
                }),
                timing: None,
                limits: None,
                uses_this_turn: 0,
                uses_this_game: 0,
                is_mana_ability: true,
                summoning_sick: false,
                only_if_met: true,
            });
        }
        for object in self
            .permanents
            .ids()
            .into_iter()
            .chain(self.zones.contents(ZoneId::Command))
            .chain(self.zones.contents(ZoneId::Hand(p)))
            .chain(self.zones.contents(ZoneId::Graveyard(p)))
            .chain(self.zones.contents(ZoneId::Exile))
            .chain(self.zones.contents(ZoneId::Stack))
        {
            // CR 113.6b, 113.6p, 602.2. Outside the battlefield an explicit
            // zone is required except for the variant command-zone objects.
            let perm = self.permanents.get(object);
            let (zone, default_active) = if let Some(perm) = perm {
                if perm.status().phased_out
                    || perm.status().face_down && !self.abilities_modified(object)
                {
                    continue;
                }
                (Zone::Battlefield, true)
            } else {
                let Some(record) = self.zones.object(object) else {
                    continue;
                };
                // CR 901.6, 902.6, 905.5. An active plane can belong to a
                // different player than the one whose turn it is.
                let controller = self
                    .play
                    .variants
                    .planar()
                    .filter(|&(plane, _)| plane == object)
                    .map_or(record.owner, |(_, seat)| seat);
                // CR 602.2. A spell has a controller, and its ability can be for every player.
                if controller != p && record.zone != ZoneId::Stack || record.face_down {
                    continue;
                }
                let zone = super::environment::zone(record.zone.kind());
                let variant = zone == Zone::Command
                    && self.defs.get(&record.card).is_some_and(|d| {
                        matches!(
                            d.layout,
                            fineprint_dsl::card::LayoutBehavior::Persona
                                | fineprint_dsl::card::LayoutBehavior::Intrigue
                                | fineprint_dsl::card::LayoutBehavior::Planar
                                | fineprint_dsl::card::LayoutBehavior::Scheme
                        )
                    });
                (zone, variant)
            };
            // CR 602.2. Only a public battlefield ability can provide
            // explicit permission to another player. Check before costs.
            let controlled = match zone {
                Zone::Stack => self.spell_controller(object) == Some(p),
                _ => perm.is_none() || self.live_controller(object) == Some(p),
            };
            for a in self.activated_abilities(object, None) {
                if !controlled && a.activators.is_none() {
                    continue;
                }
                if super::carnival::augment(&a.effect) {
                    if zone != Zone::Hand
                        || !crate::format::ext_carnival::enabled(&self.format)
                        || !a.targets.as_deref().is_some_and(|s| {
                            s.len() == 1 && s[0].slot == 0 && s[0].min == 1 && s[0].max == 1
                        })
                    {
                        continue;
                    }
                } else if !default_active && a.base.functions_in.is_none() {
                    continue;
                }
                let facts = self.facts(p, object, &a);
                let req = CastRequest {
                    caster: p,
                    object,
                    kind: CastKind::Ability {
                        ability_id: a.base.ability_id.clone(),
                    },
                };
                if a.base.is_mana_ability == Some(true)
                    || casting::check_activation(&req, &facts).is_some()
                {
                    continue;
                }
                // CR 107.5, 107.6, 118.3. Only a {Q} of the cost can untap a source for its {T}, and
                // only a permanent can pay either. Everything else the search for a payment decides.
                let own = casting::OwnSymbols::of(object, &a.cost);
                if own.is_due() && perm.is_none_or(|p| p.status().tapped && !own.untaps()) {
                    continue;
                }
                if !self.activatable(&req) {
                    continue;
                }
                out.push(AbilityCandidate {
                    object,
                    ability_id: a.base.ability_id.clone(),
                    zone,
                    timing: facts.timing,
                    limits: facts.limits,
                    uses_this_turn: facts.uses_this_turn,
                    uses_this_game: facts.uses_this_game,
                    is_mana_ability: false,
                    requires_tap_symbol: facts.requires_tap_symbol,
                    summoning_sick: false,
                    only_if_met: true,
                });
            }
        }
        out
    }
    fn turn_face_up_candidates(&self, player: PlayerId) -> Vec<TurnFaceUpCandidate> {
        use crate::effects::StateHost;
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|object| {
                let p = self.permanents.get(object)?;
                if self.live_controller(object) != Some(player)
                    || !p.status().face_down
                    || self.banned_for(&self.play.rules, "TURN_FACE_UP", object)
                {
                    return None;
                }
                let origin = self
                    .payable_routes(player, object, "TURN_FACE_UP")
                    .first()?
                    .origin();
                Some(TurnFaceUpCandidate {
                    object,
                    on_battlefield: true,
                    merged_instant_or_sorcery: self.face_down_is_instant_or_sorcery(object),
                    origin,
                })
            })
            .collect()
    }
    fn special_candidates(&self, p: PlayerId) -> Vec<SpecialCandidate> {
        self.specials(p)
    }
}

impl World {
    // Alternative-cost actions take no stack slot.
    pub(super) fn special_cost(&self, id: ObjectId, action_kind: &str) -> Option<ManaCostDSL> {
        if let Some(half) = crate::layouts::actions::parse_unlock_kind(action_kind) {
            let def = self.defs.get(&self.zones.object(id)?.card)?;
            return crate::layouts::actions::unlock_cost(def, half)
                .ok()
                .flatten();
        }
        if action_kind == "TURN_FACE_UP" {
            let face = self.face(id)?;
            return has_type(face, "Creature")
                .then(|| face.mana_cost.clone())
                .flatten();
        }
        let a = self.face(id)?.abilities.iter().find_map(|a| match a {
            AbilityAST::Keyword(k) if k.keyword.eq_ignore_ascii_case(action_kind) => Some(k),
            _ => None,
        })?;
        let a = crate::keywords::normalized(a);
        let v = a.params.as_ref()?.get("cost")?;
        if let Some(s) = v.as_str() {
            return ManaCostDSL::parse(s).ok();
        }
        let nodes: Vec<CostAST> = serde_json::from_value(v.clone()).ok()?;
        match nodes.as_slice() {
            [CostAST::PayMana { mana }] => Some(mana.clone()),
            _ => None,
        }
    }
    fn specials(&self, p: PlayerId) -> Vec<SpecialCandidate> {
        let mut out = vec![];
        for object in self
            .end_routes(p)
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
        {
            if !self.payable_routes(p, object, "END_EFFECT").is_empty() {
                out.push(SpecialCandidate {
                    kind: "END_EFFECT".into(),
                    object,
                    could_begin_to_cast: false,
                    available: true,
                });
            }
        }
        let ignoring = super::specials::IGNORE;
        let sources = self.ignore_routes(p).into_iter().map(|(id, _)| id);
        for object in sources.collect::<BTreeSet<_>>() {
            if !self.payable_routes(p, object, ignoring).is_empty() {
                out.push(SpecialCandidate {
                    kind: ignoring.into(),
                    object,
                    could_begin_to_cast: false,
                    available: true,
                });
            }
        }
        let offered = self.offered_payments(p).into_iter().map(|(id, _)| id);
        for object in offered.collect::<BTreeSet<_>>() {
            if !(self.payable_routes(p, object, super::offers::PAY_COST)).is_empty() {
                out.push(SpecialCandidate {
                    kind: super::offers::PAY_COST.into(),
                    object,
                    could_begin_to_cast: false,
                    available: true,
                });
            }
        }
        if let Some(&(object, _)) = self.play.companions.get(&p)
            && !self.payable_routes(p, object, "COMPANION").is_empty()
        {
            out.push(SpecialCandidate {
                kind: "COMPANION".into(),
                object,
                could_begin_to_cast: false,
                available: true,
            });
        }
        out.extend(
            self.outside_offers(p)
                .into_iter()
                .map(|object| SpecialCandidate {
                    kind: super::outside::PLAY_KIND.into(),
                    object,
                    could_begin_to_cast: false,
                    available: true,
                }),
        );
        if let Some(object) = self.play.variants.plane
            && !self.payable_routes(p, object, "ROLL_PLANAR_DIE").is_empty()
        {
            out.push(SpecialCandidate {
                kind: "ROLL_PLANAR_DIE".into(),
                object,
                could_begin_to_cast: false,
                available: true,
            });
        }
        for object in self.zones.contents(ZoneId::Command) {
            if self.agenda(object, p) {
                out.push(SpecialCandidate {
                    kind: "TURN_INTRIGUE_FACE_UP".into(),
                    object,
                    could_begin_to_cast: false,
                    available: true,
                });
            }
        }
        let top = self.plottable_top(p);
        for object in self.zones.contents(ZoneId::Hand(p)).into_iter().chain(top) {
            for kind in ["FORETELL", "PLOT", "SUSPEND"] {
                if !self.payable_routes(p, object, kind).is_empty() {
                    out.push(SpecialCandidate {
                        kind: kind.into(),
                        object,
                        could_begin_to_cast: kind == "SUSPEND",
                        available: true,
                    });
                }
            }
        }
        for object in self.permanents.ids() {
            use crate::objects::SplitHalf;
            for half in [SplitHalf::Left, SplitHalf::Right] {
                let kind = crate::layouts::actions::unlock_kind(half);
                if self.may_unlock(object, p, half)
                    && !self.payable_routes(p, object, kind).is_empty()
                {
                    out.push(SpecialCandidate {
                        kind: kind.into(),
                        object,
                        could_begin_to_cast: false,
                        available: true,
                    });
                }
            }
        }
        out
    }
    fn special(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        action_kind: &str,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if action_kind == "TURN_INTRIGUE_FACE_UP" {
            return self.turn_agenda(id, p);
        }
        if action_kind == super::outside::PLAY_KIND {
            return self.play_outside(p, id, choices);
        }
        let Some(route) = self.pay_special(p, id, action_kind, choices)? else {
            return Ok(());
        };
        if self.ignore_paid(p, id, &route)? {
            return Ok(());
        }
        if let Some(stamp) = route.end_group {
            return self.end_resolved_group(id, p, stamp);
        }
        if action_kind == super::specials::IGNORE {
            return self.ignore_named(p, id, route);
        }
        if let Some(offer) = &route.offer {
            return self.payment_made(choices, p, offer);
        }
        if action_kind == "COMPANION" {
            return self.take_companion(p, id);
        }
        if action_kind == "ROLL_PLANAR_DIE" {
            return self.roll_planar(p, id);
        }
        if action_kind == "TURN_FACE_UP" {
            self.execute_one(GameEvent::TurnFaceUp { object: id })?;
            self.face_up_counters(choices, id)?;
            if route.mega {
                // CR 614.16, 702.37b.
                crate::effects::EffectHost::emit(
                    self,
                    choices,
                    EventBatch::from_events(vec![GameEvent::AddCounters {
                        target: crate::events::CounterTarget::Object(id),
                        kind: "+1/+1".into(),
                        amount: 1,
                    }]),
                )?;
            }
            return Ok(());
        }
        if let Some(half) = crate::layouts::actions::parse_unlock_kind(action_kind) {
            return self.unlock_door(id, half);
        }
        let card = self
            .zones
            .object(id)
            .ok_or_else(|| failure("missing special action object".into()))?
            .card;
        // CR 702.143a. The foretell cost of a given ability is paid once the card is in exile.
        let given = if action_kind == "FORETELL" {
            self.granted_keywords(id, &["FORETELL"])
        } else {
            vec![]
        };
        crate::effects::EffectHost::emit(
            self,
            choices,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: id,
                request: MoveRequest {
                    face_down: action_kind == "FORETELL",
                    ..MoveRequest::new(ZoneKind::Exile)
                },
                cause: ZoneChangeCause::Exile,
            }]),
        )?;
        // A redirected move confers no permission to play the card from exile.
        let Some(new) = self.zones.object_of_card(card).filter(|&o| {
            self.zones
                .object(o)
                .is_some_and(|r| r.zone == ZoneId::Exile)
        }) else {
            return Ok(());
        };
        if let Some(amount) = route.counters {
            self.execute_one(GameEvent::AddCounters {
                target: crate::events::CounterTarget::Object(new),
                kind: "time".into(),
                amount,
            })?;
            return self.special_action_taken(p, id, new, action_kind);
        }
        self.keep_granted_abilities(new, p, given)?;
        if action_kind == "FORETELL" {
            self.play
                .knowledge
                .grant_look(&self.zones, new, p)
                .map_err(|e| failure(format!("{e:?}")))?;
        }
        if action_kind == "PLOT" {
            self.plotted(p, new)?;
            return self.special_action_taken(p, id, new, action_kind);
        }
        self.play.exiled.insert(
            new,
            (p, self.game.turn().turn_number(), action_kind.to_owned()),
        );
        if action_kind == "FORETELL" {
            self.note_foretold(p, new);
            self.record_foretold(new);
            return self.special_action_taken(p, id, new, action_kind);
        }
        Ok(())
    }
    /// CR 702.170a, 116.2k. The top card of the library of `p`, if they know it and a rule
    /// ([`PLOT_FROM_TOP`]) lets them plot it from there.
    pub(super) fn plottable_top(&self, p: PlayerId) -> Option<ObjectId> {
        let top = self.library_top_seen(p)?;
        let mut rules = self.play.rules.applying(RuleKind::ZoneRule, p);
        rules
            .any(|e| e.action() == Some(PLOT_FROM_TOP) && self.combat_selects(e, "objects", top))
            .then_some(top)
    }

    /// CR 702.170, 702.170d. The exiled card `id` becomes plotted: on a later turn `p` can cast it
    /// without paying its mana cost.
    pub(super) fn plotted(&mut self, p: PlayerId, id: ObjectId) -> Result<(), Interrupt> {
        self.play
            .exiled
            .insert(id, (p, self.game.turn().turn_number(), "PLOT".into()));
        self.detect_events(&[crate::triggers::TriggerEvent::new(vec![
            fineprint_dsl::ability::EventKind::Plotted,
        ])
        .with_player(p)
        .with_object(Some(id), Some(id))])
    }
    pub(super) fn alternative_cost(
        &self,
        object: ObjectId,
        mode: &str,
        face_index: u32,
    ) -> Option<ManaCostDSL> {
        match mode {
            "PLOT" => ManaCostDSL::parse("{0}").ok(),
            "AIRBEND" => ManaCostDSL::parse("{2}").ok(),
            "WARPED" => self.face_at(object, face_index)?.mana_cost.clone(),
            name if crate::keywords::cost_kind(name).is_some() => self.special_cost(object, mode),
            _ => self.spell_face(object, face_index, mode)?.mana_cost.clone(),
        }
    }
    pub(super) fn pregame(&self, p: PlayerId) -> Vec<ObjectId> {
        self.zones
            .contents(ZoneId::Hand(p))
            .into_iter()
            .filter(|&id| self.opening_eligible(p, id))
            .collect()
    }
    pub(super) fn pregame_action(
        &mut self,
        p: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let first = choices.next_request_id();
        let mut revealed = std::collections::BTreeSet::new();
        let mut exiled = false;
        for &object in cards {
            if !self.pregame(p).contains(&object) {
                if !exiled && choices.next_request_id() == first {
                    return Err(refused(
                        choices,
                        &format!("{UNSUPPORTED}ineligible pregame action"),
                    ));
                }
                // No answer to a later question could make this one legal, so it is left out.
                continue;
            }
            if self
                .face(object)
                .is_some_and(|f| keyword(f, "BEGIN_ON_BATTLEFIELD"))
            {
                exiled |= self.begin_on_battlefield(choices, p, object)?;
            } else {
                // CR 103.6b. The card stays in the hand and may be
                // selected only once. The delayed trigger keeps the
                // original player even if the card later moves.
                if !revealed.insert(object) {
                    return Err(refused(
                        choices,
                        "an opening card can be revealed only once",
                    ));
                }
                self.play
                    .knowledge
                    .reveal_to_all(&self.zones, object)
                    .map_err(|e| failure(format!("{e:?}")))?;
                self.publish(Domain::CardRevealed { object });
                self.opening_triggers(p, object).map_err(failure)?;
            }
        }
        Ok(())
    }
}
