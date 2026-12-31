// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! State-rooted AI search (REQ-API-004). Never clone a parent session into a search.
use super::*;
use crate::fork::{
    ForkComponents, ForkContext, ForkRequest, UnknownCardPrior, fork_assignments, identifies_card,
    physical_cards,
};
use fineprint_base::ids::{CardId, ObjectId};
use fineprint_base::prng::Pcg64Dxsm;
use std::collections::BTreeSet;

#[path = "fork/action.rs"]
mod action;
#[path = "fork/supplements.rs"]
mod supplements;

use crate::api::host::veil::{Link, Told};
use crate::rename::Rename;
use action::{Action, Rerun};

/// A sampled game, the answers that lead to its question, and the new ids of its cards.
type SampledGame = (World, Vec<ChoiceResponse>, BTreeMap<CardId, CardId>);

/// How many samples are drawn to find one that shows the viewer the same cards as the match. Only
/// a random result of the unfinished resolution can take more than one.
const SHOWN_ATTEMPTS: u32 = 16;

/// Sets the generator of the secret picks of a sample apart from the one of its game.
const PICKS: u64 = 0x7069_636b;
/// The stream that decides which sideboard cards were brought into the game unseen.
const BROUGHT: u64 = 0x6272_6f75;

/// Options of `forkMatch`. Default is a plain copy, with no resampling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForkOptions {
    /// Sample the unknown cards and library positions of this viewer.
    pub determinize_for: Option<PlayerId>,
    /// The salt used to derive the search PRNG. Defaults to zero.
    pub fork_salt: Option<u64>,
    /// Host estimates for opponents in closed-list formats. An opponent's face-down card in the
    /// command zone needs an entry with a secretly chosen name (CR 702.106a). Entries for
    /// planes, phenomena, schemes, venues and devices describe the supplementary deck; without
    /// enough of them its hidden cards have no definition in the fork.
    pub unknown_card_prior: UnknownCardPrior,
}

/// Immutable, engine-local save point. Only resampled state enters the root store.
pub(super) struct Root {
    pub(super) key: String,
    pub(super) version: u64,
    // Only decisions within the unfinished action, replayed against sampled state.
    // They are not new match actions and do not increment the facade version.
    pub(super) prefix: Vec<ChoiceResponse>,
    parents: Vec<(World, Vec<ChoiceResponse>)>,
    sandboxed: bool,
    shortcut: Option<crate::loops::ShortcutRound>,
    excluded: Option<ChoiceResponse>,
    world: World,
    /// Of everything that decides how the sample goes on, told by its checkpoint or not.
    whole: Digest,
}

impl Root {
    fn origin(&self) -> Origin {
        Origin {
            format: (*self.world.format).clone(),
            decks: Vec::new(),
            starting_player: None,
            seed: 0,
            cards: Arc::clone(&self.world.catalog),
        }
    }

    pub(super) fn open(self: &Arc<Self>, origin: Origin) -> Result<Session, ApiError> {
        if !origin.decks.is_empty()
            || origin.seed != 0
            || origin.starting_player.is_some()
            || origin.format != *self.world.format
            || self
                .world
                .catalog
                .iter()
                .any(|(k, v)| origin.cards.get(k) != Some(v))
        {
            return Err(ApiError::CorruptState("inconsistent search root".into()));
        }
        let mut child = Session::from_world(origin, self.world.clone(), Some(Arc::clone(self)))?;
        for (base, answers) in &self.parents {
            // REQ-API-004. From the sampled game, never from the real one.
            let (chunk, _) = suspended_parent(base, answers)?;
            // Not its own checkpoint, because the sample can still tell more of the real game.
            let checkpoint = sha256(b"fineprint-sampled-parent");
            child.parents.push(Parent { chunk, checkpoint });
        }
        child.shortcut.clone_from(&self.shortcut);
        child.excluded.clone_from(&self.excluded);
        if self.sandboxed {
            child.sandbox.latch();
        }
        Ok(child)
    }
}

impl RulesEngine {
    pub(super) fn branch(
        &mut self,
        id: MatchSessionId,
        opts: ForkOptions,
    ) -> Result<MatchSessionId, ApiError> {
        let parent = self.session(id)?;
        let Some(viewer) = opts.determinize_for else {
            let copy = self
                .restore(&self.serialize_state(id)?)
                .map_err(ApiError::CorruptState)?;
            return self.insert(copy);
        };
        parent.check_player(viewer)?;
        let sandboxed = parent.sandbox.sandboxed();
        let version = parent.state_version();
        // First carry only observed physical identities up the chain. Then
        // sample from the outside in: each child inherits its enclosing
        // game's assignments instead of drawing again from the same prior.
        let suspended = parent
            .parents
            .iter()
            .map(|Parent { chunk, .. }| {
                suspended_parent(chunk.base(), chunk.answers()).map(|(_, world)| world)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let chunks = parent.parents.iter().map(|p| Some(&p.chunk));
        let chunks: Vec<_> = chunks.chain([parent.chunk.as_ref()]).collect();
        let games: Vec<&World> = suspended.iter().chain([&parent.live]).collect();
        // Per game what its own open action showed, and per game the cards that a deeper one
        // tells the viewer.
        let actions = games
            .iter()
            .zip(&chunks)
            .map(|(live, chunk)| Action::of(live, *chunk, viewer))
            .collect::<Result<Vec<_>, _>>()?;
        let mut linked = vec![Assignments::new(); games.len()];
        let mut order = vec![BTreeMap::<CardId, Link>::new(); games.len()];
        for at in (1..games.len()).rev() {
            let (Some(live), Some(outer)) = (games.get(at), at.checked_sub(1)) else {
                continue;
            };
            // A child also shows cards that its unfinished resolution brought out.
            let mut deeper = linked.get(at).cloned().unwrap_or_default();
            let pending = chunks.get(at).copied().flatten().and_then(Chunk::pending);
            deeper.extend(match actions.get(at) {
                Some(Some(action)) => action.learned.clone(),
                _ => Shown::of(live, pending, viewer).definitions(),
            });
            if let Some(links) = linked.get_mut(outer) {
                *links = observed_links(live, viewer, &deeper)?;
                let inner = order.get(at).cloned().unwrap_or_default();
                let pairs = live.play.parent_cards.iter();
                let pairs = pairs.filter(|(_, source)| links.contains_key(source));
                let ranks = pairs.map(|(&card, &source)| {
                    (source, inner.get(&card).copied().unwrap_or((at, card)))
                });
                if let Some(outer) = order.get_mut(outer) {
                    *outer = ranks.collect();
                }
            }
        }
        let excluded = known_exclusion(parent, viewer);
        let mut parents = Vec::with_capacity(suspended.len());
        let mut keys = Vec::new();
        let mut enclosing: Option<(World, BTreeMap<CardId, CardId>)> = None;
        let mut last = None;
        for (at, live) in games.iter().enumerate() {
            let game = Game {
                live,
                chunk: chunks.get(at).copied().flatten(),
                action: actions.get(at).and_then(Option::as_ref),
                linked: linked.get(at).ok_or_else(inconsistent_links)?,
                order: order.get(at).ok_or_else(inconsistent_links)?,
                parent: enclosing.as_ref().and_then(|(sampled, names)| {
                    let real = *games.get(at.checked_sub(1)?)?;
                    Some(Enclosing {
                        real,
                        sampled,
                        names,
                    })
                }),
                seed: (live.game.turn().turn_number(), at),
            };
            let (mut base, answers, names) = self.sample_game(&game, viewer, &opts)?;
            base.play.begin_sample(viewer);
            let key = root_key(&base, parent, &answers, excluded)?;
            if at == suspended.len() {
                last = Some((base, answers, key));
                break;
            }
            let (_, resumed) = suspended_parent(&base, &answers)?;
            verify_hands(live, &resumed, viewer)?;
            key.encode_canonical(&mut keys);
            enclosing = Some((resumed, names));
            parents.push((base, answers));
        }
        let (world, prefix, mut key) = last.ok_or(ApiError::NoPendingChoice)?;
        if !keys.is_empty() {
            key.encode_canonical(&mut keys);
            key = sha256(&keys).to_hex();
        }
        // Two samples can differ only in what their checkpoints don't tell (CR-098). Each keeps
        // a save of its own.
        let whole = whole_digest(&key, &parents, (&world, &prefix));
        if self.roots.get(&key).is_some_and(|root| root.whole != whole) {
            key = whole.to_hex();
        }
        let root = Arc::new(Root {
            key: key.clone(),
            version,
            prefix,
            parents,
            sandboxed,
            shortcut: parent.shortcut.clone(),
            excluded: excluded.cloned(),
            world,
            whole,
        });
        let child = root.open(root.origin())?;
        verify_hands(&parent.live, &child.live, viewer)?;
        let child_id = self.insert(child)?;
        self.roots.insert(key, root);
        Ok(child_id)
    }

    /// A sample of one game of the chain, with the answers that lead to its question and the new
    /// ids of its cards.
    ///
    /// The cards that the viewer can't identify first get ids that don't tell which they are.
    /// Whatever the sample does with a card after that doesn't depend on the match.
    fn sample_game(
        &self,
        game: &Game<'_>,
        viewer: PlayerId,
        opts: &ForkOptions,
    ) -> Result<SampledGame, ApiError> {
        let Game { live, chunk, .. } = *game;
        // Nothing depends on the state of the generator, which no player knows.
        let mut seed = b"fineprint-sample".to_vec();
        viewer.encode_canonical(&mut seed);
        game.seed.0.encode_canonical(&mut seed);
        (game.seed.1 as u64).encode_canonical(&mut seed);
        if game.action.is_none() && !resumes(live, chunk) {
            // The deal: only the recorded world can be sampled. The libraries aren't shuffled yet.
            let mut live = live.clone();
            *live.game.prng_mut() = sample_prng(&seed);
            let kept = |(world, answers)| (world, answers, BTreeMap::new());
            let Some(parent) = &game.parent else {
                let sample = self.sample_world(&live, chunk, viewer, opts, game.linked);
                return sample.map(kept);
            };
            let shown = Shown::of(&live, chunk.and_then(Chunk::pending), viewer);
            let mut known: BTreeSet<CardId> = shown.definitions().into_keys().collect();
            known.extend(game.linked.keys());
            pair_again(&mut live, parent, viewer, &known);
            let links = inherited_links(&live, parent.sampled)?;
            let sample = self.sample_world(&live, chunk, viewer, opts, &links);
            return sample.map(kept);
        }
        let nothing = Shown::default();
        let (mut world, shown, named) = match game.action {
            Some(action) => (action.start.clone(), &action.shown, action.named.clone()),
            None => {
                let named = chunk
                    .and_then(Chunk::pending)
                    .filter(|r| {
                        let control = &live.play.control;
                        control.viewing_players(viewer).contains(&r.chooser)
                    })
                    .map(offered)
                    .unwrap_or_default();
                (live.clone(), &nothing, named)
            }
        };
        let mut known: BTreeSet<CardId> = shown.definitions().into_keys().collect();
        // A secret pick isn't among them: the sample makes another one.
        let answers: Vec<ChoiceResponse> = match (game.action, chunk) {
            (Some(action), Some(_)) => {
                let all = action.answers.iter();
                let open = all.zip(&action.picks).filter(|(_, pick)| pick.is_none());
                open.map(|(answer, _)| answer.clone()).collect()
            }
            _ => vec![],
        };
        *world.game.prng_mut() = sample_prng(&seed);
        opts.fork_salt
            .unwrap_or_default()
            .encode_canonical(&mut seed);
        let told = Told {
            cards: known.clone(),
            linked: game.order.clone(),
            objects: named,
            answers: &answers,
        };
        let veil = world.veil(viewer, &told, &mut sample_prng(&seed));
        let names = veil.clone().into_cards();
        let named = |card: &CardId| names.get(card).copied().unwrap_or(*card);
        let linked = game.linked.iter();
        let mut links: Assignments = linked.map(|(c, def)| (named(c), def.clone())).collect();
        known.extend(links.keys());
        links.extend(hidden_leaders(&world));
        if let Some(parent) = &game.parent {
            pair_again(&mut world, parent, viewer, &known);
            links.extend(inherited_links(&world, parent.sampled)?);
        }
        let waiting = match game.action {
            Some(_) => None,
            None => chunk.and_then(Chunk::pending),
        };
        let mut shown = shown.clone();
        shown
            .objects
            .values_mut()
            .for_each(|id| id.rename(&mut veil.clone()));
        let drawn = self.draw(&world, &shown, waiting, viewer, opts, &links)?;
        let (world, answers) = match (game.action, chunk) {
            (Some(action), Some(chunk)) => action.carry_out(
                chunk,
                live,
                drawn.world,
                viewer,
                game.linked,
                (&shown, veil),
            )?,
            _ => (drawn.world, vec![]),
        };
        Ok((world, answers, names))
    }

    fn sample_world(
        &self,
        live: &World,
        chunk: Option<&Chunk>,
        viewer: PlayerId,
        opts: &ForkOptions,
        linked: &Assignments,
    ) -> Result<(World, Vec<ChoiceResponse>), ApiError> {
        let pending = chunk.and_then(Chunk::pending);
        let shown = Shown::of(live, pending, viewer);
        let Drawn {
            world,
            hidden,
            decks,
            names,
        } = self.draw(live, &shown, pending, viewer, opts, linked)?;
        continuation(chunk, world, viewer, &hidden, &decks, &names, &shown)
    }

    /// Draws the unknown cards of `live`. `waiting` is the question at which it stands.
    fn draw(
        &self,
        live: &World,
        shown: &Shown,
        waiting: Option<&PendingChoiceRequest>,
        viewer: PlayerId,
        opts: &ForkOptions,
        linked: &Assignments,
    ) -> Result<Drawn, ApiError> {
        let parts = ForkComponents {
            game: live.game.clone(),
            zones: live.zones.clone(),
            ids: live.ids.clone(),
            permanents: live.permanents.clone(),
            memories: live.memories.clone(),
            lki: live.lki.clone(),
            events: live.events.clone(),
            knowledge: live.play.knowledge.clone(),
            defs: (*live.defs).clone(),
        };
        let mut context = ForkContext {
            deck_lists_open: live.format.deck_lists_open,
            prior: opts.unknown_card_prior.clone(),
            ..ForkContext::default()
        };
        let brought = brought_cards(live, viewer, opts.fork_salt.unwrap_or_default());
        // Count physical main-deck cards, never sideboards or tokens. This also
        // works for a search of a search whose origin has no submitted decks.
        for id in live.zones.all_object_ids() {
            let Some(o) = live.zones.object(id) else {
                continue;
            };
            if !context.deck_lists_open && o.owner != viewer {
                continue;
            }
            for card in physical_cards(o, &live.permanents) {
                if live.events.markers().is_token(card) {
                    continue;
                }
                let printed = live.printed_card(card);
                if let Some(def) = brought.get(&card).or(printed) {
                    *context
                        .deck_lists
                        .entry(o.owner)
                        .or_default()
                        .entry(def.card_def_id.clone())
                        .or_default() += 1;
                    context.catalog.insert(def.card_def_id.clone(), def.clone());
                }
            }
        }
        for name in context.prior.lists.values().flat_map(|list| list.keys()) {
            if let Some(def) = self.cards.get(name) {
                context
                    .catalog
                    .entry(name.clone())
                    .or_insert_with(|| def.clone());
            }
        }
        let supplementary = supplements::split_prior(&live.format, &mut context);
        let mut linked = linked.clone();
        linked.extend(shown.definitions());
        let linked = &linked;
        let request = ForkRequest {
            determinize_for: Some(viewer),
            fork_salt: opts.fork_salt.unwrap_or_default(),
        };
        let (sampled, mut hidden) =
            fork_assignments(&parts, &request, &context, &live.play.control, linked)
                .map_err(fork_error)?;
        let residences = residences(live);
        for (&card, def) in linked {
            // A card already identified in this game cannot be reassigned.
            if !residences.contains_key(&card)
                || (!hidden.contains(&card) && live.printed_card(card) != Some(def))
            {
                return Err(inconsistent_links());
            }
        }
        hidden.retain(|card| !shown.holds(*card));
        let mut world = live.clone();
        world.game = sampled.game;
        world.zones = sampled.zones;
        world.ids = sampled.ids;
        world.lki = sampled.lki;
        world.play.knowledge = sampled.knowledge;
        world.defs = Arc::new(sampled.defs);
        shown.keep_positions(&mut world, live)?;
        let decks = supplements::sample(
            &mut world,
            live,
            viewer,
            &supplementary,
            &context,
            &shown.decks,
        );
        let names = SecretNames::sample(&mut world, live, waiting, viewer, &hidden)?;
        prune_departed(&mut world, viewer);
        sample_returned(&mut world, &hidden, linked);
        world.prune_digital(&hidden);
        world.play.domain.clear();
        world.play.checkpoints.clear();
        world.play.resume = None;
        if world.scheduler.is_some()
            && let Some(r) = waiting
        {
            world.play.suspended = Some(r.choice_type);
        }
        let mut cards: BTreeMap<_, _> = world
            .defs
            .keys()
            .filter_map(|&card| world.printed_card(card))
            .map(|d| (d.card_def_id.clone(), d.clone()))
            .collect();
        // Hand visibility does not confer access to another player's sideboard.
        world.play.lessons.retain(|&owner, _| owner == viewer);
        world.play.brought.retain(|_, (owner, _)| *owner == viewer);
        for name in world.play.lessons.values().flatten() {
            let def = live
                .catalog
                .get(name)
                .ok_or_else(|| ApiError::UnknownCard(name.clone()))?;
            cards.insert(name.clone(), def.clone());
        }
        for name in world
            .play
            .companion_options
            .values()
            .flat_map(|o| o.values())
        {
            if let Some(def) = live.catalog.get(name) {
                cards.insert(name.clone(), def.clone());
            }
        }
        World::include_tokens(&mut cards, &self.cards);
        // CR 201.4, 702.106a. The names a player may choose are the same for every player and
        // don't depend on the decks.
        if live.format.format_id == "intrigue" {
            cards.extend(live.catalog.iter().map(|(k, d)| (k.clone(), d.clone())));
        }
        world.catalog = Arc::new(cards);
        Ok(Drawn {
            world,
            hidden,
            decks,
            names,
        })
    }
}

/// One game of the chain of a match and its child games, for a sample of it.
struct Game<'a> {
    /// The recorded world and the chunk that led to it.
    live: &'a World,
    chunk: Option<&'a Chunk>,
    action: Option<&'a Action>,
    /// Cards that a deeper game tells the viewer.
    linked: &'a Assignments,
    /// What orders them.
    order: &'a BTreeMap<CardId, Link>,
    parent: Option<Enclosing<'a>>,
    /// The turn number and the depth of the game. The state version would tell how many secret
    /// questions were answered.
    seed: (u64, usize),
}

/// The game around a child game, where that one began.
struct Enclosing<'a> {
    real: &'a World,
    sampled: &'a World,
    /// The ids in the sample of the cards that have another one there.
    names: &'a BTreeMap<CardId, CardId>,
}

/// A sampled world, with what else was drawn for it.
struct Drawn {
    world: World,
    /// The cards that were drawn.
    hidden: BTreeSet<CardId>,
    decks: supplements::Decks,
    names: SecretNames,
}

/// The leaders in a library or a hand. Everybody knows which card is one and what it is
/// (CR 903.3), but not where it is.
fn hidden_leaders(world: &World) -> Assignments {
    let cards = world.leading_cards().into_iter();
    cards
        .filter_map(|card| {
            let id = world.zones.object_of_card(card)?;
            let hidden = !world.zones.object(id)?.zone.kind().is_public();
            Some((card, world.printed_card(card).filter(|_| hidden)?.clone()))
        })
        .collect()
}

/// Another choice for each card that was brought into the game from a sideboard and that `viewer`
/// can't identify, out of what its owner could have taken. With open deck lists the names in the
/// hidden zones would otherwise tell which card it was.
fn brought_cards(
    live: &World,
    viewer: PlayerId,
    salt: u64,
) -> BTreeMap<CardId, fineprint_dsl::card::CardDefinitionDSL> {
    let viewers = live.play.control.viewing_players(viewer);
    let partner = crate::format::paired::partner(&live.game, viewer);
    let secret = |card: &CardId| {
        let object = live.zones.object_of_card(*card);
        let Some(o) = object.and_then(|id| live.zones.object(id)) else {
            return false;
        };
        let (knowledge, permanents) = (&live.play.knowledge, &live.permanents);
        partner.is_none_or(|p| o.zone != crate::zones::ZoneId::Hand(p))
            && !crate::fork::identifies_card(knowledge, permanents, *o, *card, &viewers)
    };
    let cards: Vec<_> = live
        .play
        .brought
        .iter()
        .filter(|(c, _)| secret(c))
        .collect();
    // What the owner has left and what they took secretly: together these are public.
    let mut pools = live.play.lessons.clone();
    for (card, (owner, _)) in &cards {
        if let Some(def) = live.printed_card(**card) {
            pools
                .entry(*owner)
                .or_default()
                .push(def.card_def_id.clone());
        }
    }
    pools.values_mut().for_each(|names| names.sort_unstable());
    let mut prng = live.game.prng().fork(BROUGHT ^ salt);
    let mut out = BTreeMap::new();
    for (card, (owner, choosable)) in cards {
        let Some(pool) = pools.get_mut(owner) else {
            continue;
        };
        let mut open: Vec<usize> = (0..pool.len()).collect();
        open.retain(|&at| pool.get(at).is_some_and(|name| choosable.contains(name)));
        prng.shuffle(&mut open);
        if let Some(&at) = open.first()
            && let Some(def) = live.catalog.get(&pool.remove(at))
        {
            out.insert(*card, def.clone());
        }
    }
    out
}

/// A generator that depends on `seed` only.
fn sample_prng(seed: &[u8]) -> Pcg64Dxsm {
    let digest = sha256(seed).to_hex();
    let head = digest.get(..16).unwrap_or_default();
    Pcg64Dxsm::from_u64_seed(u64::from_str_radix(head, 16).unwrap_or_default())
}

/// A digest of the whole state of a sample and its enclosing games.
fn whole_digest(
    key: &str,
    parents: &[(World, Vec<ChoiceResponse>)],
    last: (&World, &Vec<ChoiceResponse>),
) -> Digest {
    use crate::txn::Transactional;
    let mut bytes = b"fineprint-whole-sample".to_vec();
    key.to_owned().encode_canonical(&mut bytes);
    let parents = parents.iter().map(|(world, answers)| (world, answers));
    for (world, answers) in parents.chain([last]) {
        world.state_hash().encode_canonical(&mut bytes);
        answers.encode_canonical(&mut bytes);
    }
    sha256(&bytes)
}

/// Pairs the unknown cards of the child game `child` again with the library cards of the sample of
/// the enclosing game: which card is which there follows from no order of
/// the match. A child card that the viewer knows, or that is in `known`, keeps its card.
fn pair_again(
    child: &mut World,
    parent: &Enclosing<'_>,
    viewer: PlayerId,
    known: &BTreeSet<CardId>,
) {
    let Enclosing {
        real,
        sampled,
        names,
    } = *parent;
    let subjects = child.play.control.viewing_players(viewer);
    let partner = crate::format::paired::partner(&child.game, viewer);
    let residences = residences(child);
    let identified = |card: CardId| {
        residences.get(&card).is_some_and(|&record| {
            partner.is_some_and(|p| record.zone == crate::zones::ZoneId::Hand(p))
                || identifies_card(
                    &child.play.knowledge,
                    &child.permanents,
                    record,
                    card,
                    &subjects,
                )
        })
    };
    let mut pairs = BTreeMap::new();
    let mut open = BTreeMap::<PlayerId, Vec<CardId>>::new();
    for (&card, &source) in &child.play.parent_cards {
        let place = real.zones.object_of_card(source);
        let library = place.and_then(|id| real.zones.object(id));
        match library.map(|o| o.zone) {
            Some(crate::zones::ZoneId::Library(owner))
                if !known.contains(&card) && !identified(card) =>
            {
                open.entry(owner).or_default().push(card);
            }
            _ => {
                pairs.insert(card, names.get(&source).copied().unwrap_or(source));
            }
        }
    }
    let used: BTreeSet<CardId> = pairs.values().copied().collect();
    for (owner, cards) in open {
        let library = sampled.zones.contents(crate::zones::ZoneId::Library(owner));
        let mut sources: Vec<CardId> = library
            .into_iter()
            .filter_map(|id| Some(sampled.zones.object(id)?.card))
            .filter(|card| !used.contains(card))
            .collect();
        sources.sort_unstable();
        pairs.extend(cards.into_iter().zip(sources));
    }
    child.play.parent_cards = pairs;
}

/// Whether a game goes on directly from its recorded world `live`: nothing of an open action has
/// to be carried out again.
fn resumes(live: &World, chunk: Option<&Chunk>) -> bool {
    let Some(chunk) = chunk else {
        return true;
    };
    (live.scheduler.is_none()
        && !unfinished_deal(live)
        && live.play.child_seed.is_none()
        && chunk.base().play.interventions.is_empty())
        || live.game_over.is_some()
        || chunk.pending().is_some_and(|r| boundary(live, r))
}

/// Per face-down command object the viewer cannot identify, the names that replace those its
/// owner chose secretly (CR 702.106a). Their number follows the sampled card, so it doesn't
/// tell how many were chosen (CR 702.106f).
///
/// With them, the values that stand in for those chosen in secret as a permanent entered
/// (REQ-CORE-004), by object and key.
///
/// Last, for each player who was asked for a companion or whose sideboard the viewer knows, the
/// names of the companions that the sample still offers them (CR 103.2b).
struct SecretNames(
    BTreeMap<ObjectId, Vec<String>>,
    BTreeMap<(ObjectId, String), crate::memory::ChoiceValue>,
    BTreeMap<PlayerId, BTreeSet<String>>,
);

impl SecretNames {
    /// Draws distinct names with the forked PRNG and stores them in `world`, the sampled copy
    /// of `live`. Objects ascending; draws nothing if there is no such object.
    fn sample(
        world: &mut World,
        live: &World,
        waiting: Option<&PendingChoiceRequest>,
        viewer: PlayerId,
        hidden: &BTreeSet<CardId>,
    ) -> Result<SecretNames, ApiError> {
        let mut objects = live.zones.contents(crate::zones::ZoneId::Command);
        objects.retain(|&id| {
            live.zones
                .object(id)
                .is_some_and(|o| o.face_down && hidden.contains(&o.card))
        });
        objects.sort_unstable();
        let mut names = BTreeMap::new();
        if !objects.is_empty() {
            let legal: Vec<_> = live.agenda_names().into_iter().collect();
            for id in objects {
                let count = world
                    .zones
                    .object(id)
                    .and_then(|o| world.defs.get(&o.card))
                    .map_or(0, crate::format::persona_intrigue::secret_names);
                let mut pool = legal.clone();
                let mut chosen = Vec::new();
                for _ in 0..count {
                    let index = world
                        .game
                        .prng_mut()
                        .next_bounded(pool.len() as u64)
                        .and_then(|i| usize::try_from(i).ok());
                    chosen.extend(index.map(|i| pool.remove(i)));
                }
                names.insert(id, chosen);
            }
        }
        let types = Self::sample_types(world, live, viewer);
        let names = SecretNames(names, types, Self::companions(live, waiting, viewer));
        names.apply(world)?;
        Ok(names)
    }

    /// The companions that stay on offer. A revealed one is public. What another player could
    /// reveal tells of a hidden sideboard, and so does that they are still to be asked.
    fn companions(
        live: &World,
        waiting: Option<&PendingChoiceRequest>,
        viewer: PlayerId,
    ) -> BTreeMap<PlayerId, BTreeSet<String>> {
        let subjects = live.play.control.viewing_players(viewer);
        let mut kept = BTreeMap::new();
        for p in live.zones.players() {
            let options = live.play.companion_options.get(&p);
            let known = live.format.deck_lists_open || subjects.contains(&p);
            let now = waiting
                .is_some_and(|r| r.chooser == p && r.choice_type == ChoiceType::PregameAction);
            if options.is_some() && !known && !now {
                continue;
            }
            let options = options.filter(|_| known).into_iter();
            let mut names: BTreeSet<_> = options.flat_map(|o| o.values().cloned()).collect();
            let revealed = live.game.player(p).and_then(|p| p.designation("companion"));
            if let Some(crate::state::DesignationValue::Text(name)) = revealed {
                names.insert(name.clone());
            }
            kept.insert(p, names);
        }
        kept
    }

    /// A random value for each choice that the viewer doesn't know, objects and keys ascending,
    /// those of objects that left the battlefield included. It is of the kind of the real one,
    /// which the card tells, and is drawn from what could have been chosen.
    fn sample_types(
        world: &mut World,
        live: &World,
        viewer: PlayerId,
    ) -> BTreeMap<(ObjectId, String), crate::memory::ChoiceValue> {
        use crate::memory::ChoiceValue as V;
        let subjects = live.play.control.viewing_players(viewer);
        let mut unknown = BTreeMap::new();
        let left = live.lki.ids().into_iter();
        let left = left.filter_map(|id| Some((id, live.lki.get(id)?.memory())));
        let here = live.memories.ids().into_iter();
        let here = here.filter_map(|id| Some((id, live.memories.get(id)?)));
        for (id, memory) in here.chain(left) {
            for (key, known_to) in memory.private_choices() {
                if known_to.is_disjoint(&subjects)
                    && let Some(value) = memory.choice(key)
                {
                    let domain = Self::domain(live, key, value);
                    unknown.insert((id, key.to_owned()), domain);
                }
            }
        }
        let types: Vec<_> = live
            .vocabulary
            .subtypes_of("Creature")
            .map(|t| V::CreatureType(t.to_owned()))
            .collect();
        let mut sampled = BTreeMap::new();
        for (at, domain) in unknown {
            let domain = domain.as_ref().unwrap_or(&types);
            let index = world.game.prng_mut().next_bounded(domain.len() as u64);
            if let Some(value) = index
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| domain.get(i))
            {
                sampled.insert(at, value.clone());
            }
        }
        sampled
    }

    /// What could have been chosen under `key` where `value` was, or `None` for a creature type.
    fn domain(
        live: &World,
        key: &str,
        value: &crate::memory::ChoiceValue,
    ) -> Option<Vec<crate::memory::ChoiceValue>> {
        use crate::memory::ChoiceValue as V;
        use fineprint_dsl::ability::ReplacementOp;
        use fineprint_dsl::card::AbilityAST;
        use fineprint_dsl::choice::ChoiceCandidates;
        Some(match value {
            V::Player(_) => live
                .game
                .turn_order()
                .iter()
                .map(|&p| V::Player(p))
                .collect(),
            V::Number(_) => (0..=20).map(V::Number).collect(),
            V::Color(_) => fineprint_dsl::mana::Color::ALL
                .into_iter()
                .map(|c| V::Color(c.letter().to_string()))
                .collect(),
            // The words of the card stand together in one list, whichever of them it was.
            V::Anchor(word) => live
                .defs
                .values()
                .flat_map(|d| &d.faces)
                .flat_map(|f| &f.abilities)
                .find_map(|a| {
                    let AbilityAST::Replacement(a) = a else {
                        return None;
                    };
                    a.replace_with.iter().find_map(|op| match op {
                        ReplacementOp::Choose { choice, store } if store == key => {
                            match &choice.candidates {
                                Some(ChoiceCandidates::Enum(list)) if list.contains(word) => {
                                    Some(list.iter().cloned().map(V::Anchor).collect())
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    })
                })
                .unwrap_or_else(|| vec![V::Anchor("-".to_owned())]),
            V::CardName(_) => (live.registered_face_names(None).into_iter())
                .map(V::CardName)
                .collect(),
            V::CreatureType(_) | V::CardType(_) | V::Mode(_) | V::Object(_) => return None,
        })
    }

    /// Replaces the Memory of every such object `world` has. The viewer can see none of it.
    fn apply(&self, world: &mut World) -> Result<(), ApiError> {
        world.play.companion_options.retain(|p, options| {
            self.2.get(p).is_some_and(|names| {
                options.retain(|_, name| names.contains(name));
                true
            })
        });
        let mut changed = false;
        for ((id, key), value) in &self.1 {
            if world.memories.get(*id).is_some() {
                let memory = world.memories.get_mut_or_default(*id);
                changed |= memory.resample_private(key, value);
            }
            world.lki.resample_private(*id, key, value);
        }
        if changed {
            // The static effects are bound to the chosen type (CR 607.2d).
            world.rebuild_statics().map_err(internal)?;
        }
        for (&id, names) in &self.0 {
            if world.memories.get(id).is_none() {
                continue;
            }
            let mut memory = crate::memory::Memory::new();
            for (key, name) in crate::format::persona_intrigue::SECRET_NAME_KEYS
                .into_iter()
                .zip(names)
            {
                memory.set_choice(key, crate::memory::ChoiceValue::CardName(name.clone()));
            }
            *world.memories.get_mut_or_default(id) = memory;
        }
        Ok(())
    }
}

type Assignments = BTreeMap<CardId, CardDefinitionDSL>;

/// The question before each search and the search itself (CR 701.23a, CR 734.1): the chooser
/// looks at the library cards that it offers.
const SEARCHES: [&str; 2] = ["CR 701.23a", "CR 734.1"];

/// What an unfinished resolution showed the viewer that the recorded world, which is the one
/// before the resolution, still hides (REQ-API-004). A sample keeps these cards as they are, so
/// that the replay shows them again.
#[derive(Clone, Default)]
struct Shown {
    /// Cards that were in a zone, with their definition and the zone they are in now.
    cards: BTreeMap<CardId, (CardDefinitionDSL, crate::zones::ZoneId)>,
    /// Cards that were in a supplementary deck.
    decks: BTreeSet<CardId>,
    /// The object that each of `cards` is now.
    objects: BTreeMap<CardId, ObjectId>,
    /// Every card that the open action showed at some question.
    earlier: Assignments,
    /// Those of which the viewer doesn't know where they were in the library.
    anywhere: BTreeSet<CardId>,
    /// Library cards that are dealt to another index than the one they had.
    indices: BTreeMap<CardId, usize>,
    /// Library cards that the viewer was offered without seeing what they are. They were chosen by
    /// their place, so they stay in it.
    placed: BTreeSet<ObjectId>,
    /// Whether `cards` are those of the recorded world, not of an unfinished resolution.
    recorded: bool,
}

impl Shown {
    fn of(live: &World, pending: Option<&PendingChoiceRequest>, viewer: PlayerId) -> Shown {
        let mut shown = Shown::default();
        let Some((request, now)) = pending
            .and_then(|r| Some((r, live.unfinished(r)?)))
            // A restart gave every card another id (CR 728.2).
            .filter(|(_, now)| now.restarts == live.play.restarts)
        else {
            return shown;
        };
        let subjects = live.play.control.viewing_players(viewer);
        let partner = crate::format::paired::partner(&live.game, viewer);
        let knows = |knowledge, permanents, record: crate::zones::ObjectRecord, card| {
            partner.is_some_and(|p| record.zone == crate::zones::ZoneId::Hand(p))
                || identifies_card(knowledge, permanents, record, card, &subjects)
        };
        let offered = if subjects.contains(&request.chooser)
            && SEARCHES.contains(&request.reason.cr.as_str())
        {
            offered(request)
        } else {
            BTreeSet::new()
        };
        let before = residences(live);
        for (card, record) in residences_in(&now.zones, &now.permanents) {
            if !offered.contains(&record.id)
                && !knows(&now.knowledge, &now.permanents, record, card)
            {
                continue;
            }
            match before.get(&card) {
                Some(&old) => {
                    if !knows(&live.play.knowledge, &live.permanents, old, card)
                        && let Some(def) = live.printed_card(card)
                    {
                        shown.cards.insert(card, (def.clone(), record.zone));
                        shown.objects.insert(card, record.id);
                    }
                }
                None => {
                    if live
                        .play
                        .variants
                        .decks
                        .values()
                        .flatten()
                        .any(|&c| c == card)
                    {
                        shown.decks.insert(card);
                    }
                }
            }
        }
        shown
    }

    fn definitions(&self) -> Assignments {
        let mut all = self.earlier.clone();
        let cards = self.cards.iter();
        all.extend(cards.map(|(&card, (def, _))| (card, def.clone())));
        all
    }

    fn holds(&self, card: CardId) -> bool {
        self.cards.contains_key(&card) || self.earlier.contains_key(&card)
    }

    /// Puts the library cards among them back at the index they have in `live`. The card that
    /// was sampled there takes the place of the shown one, so known positions don't move.
    fn keep_positions(&self, world: &mut World, live: &World) -> Result<(), ApiError> {
        for owner in live.zones.players() {
            let library = crate::zones::ZoneId::Library(owner);
            let mut order = world.zones.contents(library);
            let sampled = order.clone();
            for (index, id) in live.zones.contents(library).into_iter().enumerate() {
                let Some(card) = live.zones.object(id).map(|o| o.card) else {
                    continue;
                };
                let index = self.indices.get(&card).copied().unwrap_or(index);
                if (self.holds(card) && !self.anywhere.contains(&card) || self.placed.contains(&id))
                    && index < order.len()
                    && let Some(at) = order.iter().position(|&o| o == id)
                {
                    order.swap(index, at);
                }
            }
            if order != sampled {
                set_order(world, order)?;
            }
        }
        Ok(())
    }

    /// Whether `answer` picked cards from a hidden zone of `anchor` that are shown by now.
    fn brought_out(&self, anchor: &World, answer: &ChoiceResponse) -> bool {
        let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
            return false;
        };
        let card = |id: ObjectId| {
            let o = anchor.zones.object(id)?;
            (!o.zone.kind().is_public() && self.cards.contains_key(&o.card)).then_some(o.card)
        };
        let still = |card: CardId| self.objects.get(&card).copied();
        // A card that is seen where it was tells nothing, unless the reveal showed the pick alone.
        let in_place: BTreeSet<ObjectId> = self
            .objects
            .iter()
            .filter(|&(&card, &id)| anchor.zones.object_of_card(card) == Some(id))
            .map(|(_, &id)| id)
            .collect();
        let picked: BTreeSet<ObjectId> = objects.iter().copied().collect();
        !objects.is_empty()
            && (in_place == picked
                || objects
                    .iter()
                    .all(|&id| card(id).is_some_and(|c| still(c) != Some(id))))
    }

    /// Whether the resolution that `world` leaves unfinished at `pending` shows the same cards.
    fn reached(&self, world: &World, pending: Option<&PendingChoiceRequest>) -> bool {
        if self.cards.is_empty() {
            return true;
        }
        let as_seen = |zones: BTreeMap<CardId, crate::zones::ObjectRecord>| {
            let mut cards = self.cards.iter();
            cards.all(|(card, (_, zone))| zones.get(card).map(|o| o.zone) == Some(*zone))
        };
        if self.recorded {
            return as_seen(residences(world));
        }
        let Some(now) = pending.and_then(|r| world.unfinished(r)) else {
            return false;
        };
        as_seen(residences_in(&now.zones, &now.permanents))
    }
}

/// The objects a priority window or a selection offers.
fn offered(request: &PendingChoiceRequest) -> BTreeSet<ObjectId> {
    use crate::choice::ChoicePayload;
    match &request.payload {
        ChoicePayload::PriorityAction { actions, .. } => actions
            .iter()
            .filter_map(|a| match a {
                ChoiceResponse::InitiateCast { object, .. } => Some(*object),
                _ => None,
            })
            .collect(),
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.iter().copied().collect(),
        ChoicePayload::OrderCards { cards, .. } => cards.iter().copied().collect(),
        _ => BTreeSet::new(),
    }
}

/// Rebuilds a library in `order`, top first. No object changes zones.
fn set_order(world: &mut World, order: Vec<ObjectId>) -> Result<(), ApiError> {
    for id in order {
        let request = crate::zones::MoveRequest {
            position: crate::zones::Position::Bottom,
            face_down: world.zones.object(id).is_some_and(|o| o.face_down),
            ..crate::zones::MoveRequest::new(crate::zones::ZoneKind::Library)
        };
        world
            .zones
            .move_object(&mut world.ids, id, request)
            .map_err(internal)?;
    }
    Ok(())
}

/// Every card in a zone with the object it represents, components included (CR 731.2).
fn residences(world: &World) -> BTreeMap<CardId, crate::zones::ObjectRecord> {
    residences_in(&world.zones, &world.permanents)
}

fn residences_in(
    zones: &Zones,
    permanents: &Permanents,
) -> BTreeMap<CardId, crate::zones::ObjectRecord> {
    zones
        .all_object_ids()
        .into_iter()
        .filter_map(|id| zones.object(id).copied())
        .flat_map(|record| {
            physical_cards(&record, permanents)
                .into_iter()
                .map(move |card| (card, record))
        })
        .collect()
}

fn inconsistent_links() -> ApiError {
    ApiError::IllegalResponse("inconsistent subgame card evidence".into())
}

/// This pass must not consult the original definition of any unknown
/// object. A deeper child can constrain a card hidden in this game.
fn observed_links(
    child: &World,
    viewer: PlayerId,
    deeper: &Assignments,
) -> Result<Assignments, ApiError> {
    let subjects = child.play.control.viewing_players(viewer);
    let partner = crate::format::paired::partner(&child.game, viewer);
    let mut links = Assignments::new();
    let residences = residences(child);
    for (&card, &parent) in &child.play.parent_cards {
        let Some(&record) = residences.get(&card) else {
            continue;
        };
        let known = partner.is_some_and(|p| record.zone == crate::zones::ZoneId::Hand(p))
            || identifies_card(
                &child.play.knowledge,
                &child.permanents,
                record,
                card,
                &subjects,
            );
        let definition = if known {
            let visible = child.printed_card(card).ok_or_else(inconsistent_links)?;
            if deeper
                .get(&card)
                .is_some_and(|required| required != visible)
            {
                return Err(inconsistent_links());
            }
            visible
        } else if let Some(def) = deeper.get(&card) {
            def
        } else {
            continue;
        };
        links.insert(parent, definition.clone());
    }
    Ok(links)
}

/// Take identity from the sampled parent only. Child-local edits are not
/// imported across the boundary, nor are hidden edits used as evidence.
fn inherited_links(child: &World, parent: &World) -> Result<Assignments, ApiError> {
    let residences = residences(child);
    child
        .play
        .parent_cards
        .iter()
        .filter(|(card, _)| residences.contains_key(card))
        .map(|(&card, &source)| {
            let def = parent.printed_card(source).ok_or_else(inconsistent_links)?;
            Ok((card, def.clone()))
        })
        .collect()
}

fn fork_error(error: crate::fork::ForkError) -> ApiError {
    match error {
        crate::fork::ForkError::Internal(message) => ApiError::Internal(message),
        other => ApiError::IllegalResponse(other.to_string()),
    }
}

fn suspended_parent(base: &World, answers: &[ChoiceResponse]) -> Result<(Chunk, World), ApiError> {
    let tap = Arc::new(Mutex::new(None));
    let chunk = ChoiceSession::replay(base.clone(), procedure(Arc::clone(&tap)), answers)
        .map_err(internal)?;
    let live = read_tap(&tap)
        .filter(|w| w.play.child_seed.is_some())
        .ok_or_else(|| ApiError::IllegalResponse("sample cannot resume parent".into()))?;
    Ok((chunk, live))
}

/// A random effect before a choice (e.g. Seek) may draw a different
/// card on replay. Compare physical assignments, not only prompt shape.
fn verify_hands(live: &World, resumed: &World, viewer: PlayerId) -> Result<(), ApiError> {
    let mut subjects = live.play.control.viewing_players(viewer);
    subjects.extend(crate::format::paired::partner(&live.game, viewer));
    for player in subjects {
        let zone = crate::zones::ZoneId::Hand(player);
        let hand = live.zones.contents(zone);
        if hand != resumed.zones.contents(zone)
            || hand.iter().any(|&id| {
                let Some(card) = live.zones.object(id).map(|o| o.card) else {
                    return true;
                };
                resumed.zones.object(id).map(|o| o.card) != Some(card)
                    || live.defs.get(&card) != resumed.defs.get(&card)
            })
        {
            return Err(ApiError::IllegalResponse(
                "sample changed an observed hand".into(),
            ));
        }
    }
    Ok(())
}

fn prune_departed(world: &mut World, viewer: PlayerId) {
    use crate::zones::ZoneId;
    let subjects = world.play.control.viewing_players(viewer);
    let partner = crate::format::paired::partner(&world.game, viewer);
    let mut retained = BTreeSet::new();
    // Components have no zone record of their own, and hidden ones were resampled.
    retained.extend(residences(world).into_keys());
    // So were the supplementary decks: only defined cards the fork may use are left.
    retained.extend(world.play.variants.decks.values().flatten());
    // CR 400.2, 407.2. Ante cards are public and have no zone record.
    retained.extend(world.play.ante.cards());
    // Public cards outside the game remain actionable after a fork.
    for player in world.zones.players() {
        // A sideboard is known to its owner, and to everyone only with open lists.
        retained.extend(
            world
                .zones
                .outside_cards(player, crate::zones::OutsidePool::Sideboard)
                .into_iter()
                .filter(|&card| {
                    player == viewer
                        || world.format.deck_lists_open
                        || !world.play.knowledge.known_set(card).is_disjoint(&subjects)
                }),
        );
        for pool in [
            crate::zones::OutsidePool::Companion,
            crate::zones::OutsidePool::Dungeon,
        ] {
            retained.extend(world.zones.outside_cards(player, pool));
        }
    }
    world.lki.retain(|r| {
        if world.zones.object_of_card(r.card()).is_some() {
            return true;
        }
        let known = (r.zone().kind().is_public() && !r.face_down())
            || matches!(r.zone(), ZoneId::Hand(p) if subjects.contains(&p) || partner == Some(p))
            || (matches!(r.zone(), ZoneId::Stack | ZoneId::Battlefield)
                && r.controller().is_some_and(|p| subjects.contains(&p)))
            || !world
                .play
                .knowledge
                .known_set(r.card())
                .is_disjoint(&subjects);
        if known {
            retained.insert(r.card());
        }
        known
    });
    Arc::make_mut(&mut world.defs).retain(|card, _| retained.contains(card));
}

/// Whether `request`, asked in the recorded world `world`, is an ordinary decision: one that
/// started from the recorded world. Every other question belongs to an unfinished action or
/// resolution, whatever its type is.
pub(super) fn ordinary(world: &World, request: &PendingChoiceRequest) -> bool {
    world.play.decision == Some(request.request_id.get())
}

// These are the boundaries that have a direct resume adapter. In particular
// a priority window inside a resolving spell is not a grant of priority.
pub(super) fn boundary(world: &World, request: &PendingChoiceRequest) -> bool {
    ordinary(world, request)
        && (matches!(
            request.choice_type,
            ChoiceType::PriorityAction | ChoiceType::DeclareAttackers | ChoiceType::DeclareBlockers
        ) || (request.choice_type == ChoiceType::SelectObjectsFromZone
            && request.reason.cr == "CR 514.1"))
}

// Recover the procedure immediately before the unfinished action. Never keep
// prior turn answers, earlier edits, or the undo history in a sampled root.
pub(super) fn before_action(chunk: &Chunk) -> Result<(World, usize), ApiError> {
    let answers = chunk.answers();
    for (index, answer) in answers.iter().enumerate().rev() {
        if !matches!(
            answer.choice_type(),
            ChoiceType::PriorityAction
                | ChoiceType::DeclareAttackers
                | ChoiceType::DeclareBlockers
                | ChoiceType::SelectObjectsFromZone
        ) {
            continue;
        }
        let tap = Arc::new(Mutex::new(None));
        let previous = ChoiceSession::replay(
            chunk.base().clone(),
            procedure(Arc::clone(&tap)),
            &answers[..index],
        )
        .map_err(internal)?;
        let mut anchor = read_tap(&tap).ok_or(ApiError::NoPendingChoice)?;
        if let Some(request) = previous.pending().filter(|r| boundary(&anchor, r)) {
            // The new run counts its questions from here.
            for (at, _) in &mut anchor.play.nested_departures {
                *at = at.saturating_sub(request.request_id.get());
            }
            anchor.play.suspended = Some(request.choice_type);
            anchor.play.checkpoints.clear();
            return Ok((anchor, index));
        }
    }
    Ok((chunk.base().clone(), 0))
}

fn continuation(
    chunk: Option<&Chunk>,
    sampled: World,
    viewer: PlayerId,
    hidden: &BTreeSet<CardId>,
    decks: &supplements::Decks,
    names: &SecretNames,
    shown: &Shown,
) -> Result<(World, Vec<ChoiceResponse>), ApiError> {
    let Some(chunk) = chunk else {
        return Ok((sampled, vec![]));
    };
    // The choices before the opening hands have no cursor to resume from (CR 905.4). The deal
    // starts again from the beginning, with the answers given so far.
    let setup = unfinished_deal(&sampled);
    if resumes(&sampled, Some(chunk)) {
        return Ok((sampled, vec![]));
    }
    let (mut anchor, index) = before_action(chunk)?;
    let asked = chunk
        .pending()
        .map(|r| (r.chooser, r.choice_type, ordinary(&sampled, r)));
    let mut source = anchor.clone();
    anchor.play.checkpoints.clear();
    anchor.play.resume = None;
    anchor.play.domain.clear();
    decks.apply(&mut anchor);
    names.apply(&mut anchor)?;
    if setup {
        // CR 103.1. Everyone already knows who plays first.
        anchor.start.starting_player = sampled.starting_player;
    }
    // Those of the same resolution, which are the last ones.
    let returned = sampled.play.returned_children;
    let earlier = anchor.play.returned_children.len();
    let earlier = earlier.saturating_sub(returned.len());
    anchor.play.returned_children.truncate(earlier);
    anchor.play.returned_children.extend(returned);
    anchor.play.child_losers.truncate(earlier);
    let losers = sampled.play.child_losers;
    anchor.play.child_losers.extend(losers);
    anchor.play.parent_cards = sampled.play.parent_cards;
    anchor.defs = sampled.defs;
    anchor.catalog = sampled.catalog;
    anchor.prune_digital(hidden);
    anchor.lki.retain(|r| sampled.lki.get(r.object()).is_some());
    *anchor.game.prng_mut() = sampled.game.prng().clone();
    // Reorder all surviving library slots. Keep cards already consumed by
    // this action at their original indices so its draws replay exactly.
    for owner in anchor.zones.players() {
        let library = crate::zones::ZoneId::Library(owner);
        let target = sampled.zones.contents(library);
        let mut order = target
            .iter()
            .filter(|&&id| anchor.zones.object(id).is_some_and(|o| o.zone == library))
            .copied()
            .collect::<Vec<_>>()
            .into_iter();
        let mut slots = anchor.zones.contents(library);
        for id in &mut slots {
            if target.contains(id) {
                *id = order.next().ok_or(ApiError::NoPendingChoice)?;
            }
        }
        set_order(&mut anchor, slots)?;
    }
    // The replay from the anchor makes the reveals that began after it (CR 701.20a) again.
    let mut knowledge = sampled.play.knowledge;
    knowledge.copy_reveals(&anchor.play.knowledge);
    anchor.play.knowledge = knowledge;
    source.play.interventions.clear();
    for mut edit in std::mem::take(&mut anchor.play.interventions) {
        let original = edit.clone();
        if !edit.answers.is_empty() {
            let prefix = if setup {
                setup_prefix(&anchor, &source, viewer, &edit.answers, names)?
            } else {
                let run = Rerun {
                    source: &source,
                    viewer,
                    answers: &edit.answers,
                    renamed: &edit.answers,
                    shown,
                    picks: &[],
                };
                sampled_prefix(&mut anchor, &run)?
            };
            edit.answers = prefix.chunk.answers().to_vec();
            edit.given = prefix.decided;
        }
        source.play.interventions.push(original);
        anchor.play.interventions.push(edit);
    }
    if setup {
        let prefix = setup_prefix(&anchor, &source, viewer, chunk.answers(), names)?;
        anchor.play.given = prefix.decided;
        return Ok((anchor, prefix.chunk.answers().to_vec()));
    }
    let run = Rerun {
        source: &source,
        viewer,
        answers: chunk.answers().get(index..).unwrap_or_default(),
        renamed: chunk.answers().get(index..).unwrap_or_default(),
        shown,
        picks: &[],
    };
    run.until(anchor, chunk.pending(), asked)
}

/// Whether the game start waits for a choice made before the opening hands were dealt.
fn unfinished_deal(world: &World) -> bool {
    world.scheduler.is_none()
        && world.play.opening.is_none()
        && world.play.child_seed.is_none()
        && world.game_over.is_none()
}

/// The answers of an unfinished action, given again in the sample.
struct Prefix {
    chunk: Chunk,
    /// Who decided each of them in the match.
    decided: Vec<crate::choice::Decided>,
    /// The world recorded at the question after them.
    world: World,
}

/// The answers that bring `anchor`, the sampled start of the deal, to the choice at which
/// `answers` leave `source`, the true one. A sampled card can ask for another number of names
/// than the card it replaces, so the secret choices of other seats are answered from `names`
/// and never matched one to one (CR 702.106f).
fn setup_prefix(
    anchor: &World,
    source: &World,
    viewer: PlayerId,
    answers: &[ChoiceResponse],
    names: &SecretNames,
) -> Result<Prefix, ApiError> {
    let invalid = || ApiError::IllegalResponse("sample cannot resume this action".into());
    let subjects = BTreeSet::from([viewer]);
    let private = |r: &PendingChoiceRequest| private(r, &subjects);
    let secret =
        |r: &PendingChoiceRequest| r.choice_type == ChoiceType::ChooseCardName && private(r);
    let decision = |r: &PendingChoiceRequest| (r.chooser, r.choice_type, r.reason.source);
    let tap: Tap = Arc::new(Mutex::new(None));
    let start = |world: &World, tap: &Tap| {
        ChoiceSession::start(world.clone(), procedure(Arc::clone(tap))).map_err(|_| invalid())
    };
    let mut original = start(source, &Arc::new(Mutex::new(None)))?;
    let mut kept = std::collections::VecDeque::new();
    for answer in answers {
        let r = original.pending().ok_or_else(invalid)?;
        if !secret(r) {
            kept.push_back(answer.clone());
        }
        let id = r.request_id;
        original.submit(id, answer.clone()).map_err(|_| invalid())?;
    }
    let target = original.pending().map(decision).ok_or_else(invalid)?;
    let mut probe = start(anchor, &tap)?;
    let mut decided = Vec::new();
    let mut asked = BTreeMap::<ObjectId, usize>::new();
    loop {
        let r = probe.pending().ok_or_else(invalid)?;
        if kept.is_empty() && decision(r) == target {
            return Ok(Prefix {
                chunk: probe,
                decided,
                world: read_tap(&tap).ok_or_else(invalid)?,
            });
        }
        let answer = if secret(r) {
            let name = r.reason.source.and_then(|id| {
                let n = asked.entry(id).or_default();
                *n += 1;
                names.0.get(&id)?.get(*n - 1).cloned()
            });
            name.map_or_else(
                || r.default_on_timeout.clone(),
                |name| ChoiceResponse::SubmitCardName { name },
            )
        } else {
            let answer = kept.pop_front().ok_or_else(invalid)?;
            // CR 103.2b. A companion that was chosen is public.
            if private(r) && r.reason.cr != "103.2b" {
                r.default_on_timeout.clone()
            } else {
                answer
            }
        };
        let id = r.request_id;
        decided.push(super::decided(&tap, r.chooser));
        probe.submit(id, answer).map_err(|_| invalid())?;
    }
}

/// Whether `r` is the window of CR 734.1 of another player: only the searcher learns whether the
/// library holds a card that can be cast now.
fn hidden_window(r: &PendingChoiceRequest, subjects: &BTreeSet<PlayerId>) -> bool {
    r.choice_type == ChoiceType::PriorityAction && r.reason.cr == "CR 734.1" && private(r, subjects)
}

/// Whether a viewer who sees what `subjects` see doesn't see `r`.
fn private(r: &PendingChoiceRequest, subjects: &BTreeSet<PlayerId>) -> bool {
    r.hidden && !subjects.contains(&r.chooser) && r.reveal_to.iter().all(|p| !subjects.contains(p))
}

/// Re-derives the unfinished action in the sampled world: from `anchor`, the sampled copy of
/// `source`, to the question at which `answers` leave `source`. A priority declaration has to
/// occur on its new menu. Other private selections of another seat are regenerated from the
/// sampled request.
fn sampled_prefix(anchor: &mut World, run: &Rerun<'_>) -> Result<Prefix, ApiError> {
    let &Rerun {
        source,
        viewer,
        answers,
        renamed,
        shown,
        ..
    } = run;
    let mut prng = anchor.game.prng().fork(PICKS);
    let invalid = || ApiError::IllegalResponse("sample cannot resume this action".into());
    let tap = Arc::new(Mutex::new(None));
    let open = |world: &World, answers: &[ChoiceResponse], tap: &Tap| {
        ChoiceSession::replay(world.clone(), procedure(Arc::clone(tap)), answers)
            .map_err(|_| invalid())
    };
    let mut original = open(source, &[], &Arc::new(Mutex::new(None)))?;
    let mut probe = open(anchor, &[], &tap)?;
    let mut decided = Vec::new();
    let subjects = source.play.control.viewing_players(viewer);
    let window = |r: &PendingChoiceRequest| hidden_window(r, &subjects);
    // The sample can have a window more or less than the match. Every later departure then
    // happens at another question id.
    let shift = |anchor: &mut World, probe: Chunk, from: u64, more: bool| {
        let mut moved = false;
        let departures = anchor.play.nested_departures.iter_mut();
        for (at, _) in departures.filter(|d| d.0 >= from) {
            *at = if more { *at + 1 } else { *at - 1 };
            moved = true;
        }
        if moved {
            open(anchor, probe.answers(), &tap)
        } else {
            Ok(probe)
        }
    };
    for (at, input) in answers.iter().map(Some).chain([None]).enumerate() {
        let asked = original.pending().ok_or_else(invalid)?.clone();
        if let Some(input) = input {
            original
                .submit(asked.request_id, input.clone())
                .map_err(|_| invalid())?;
        }
        let pass = matches!(input, Some(ChoiceResponse::PassPriority));
        // Pass every window that only the sample has.
        while let Some((id, chooser)) = probe
            .pending()
            .filter(|r| window(r) && !(window(&asked) && (pass || r.chooser == asked.chooser)))
            .map(|r| (r.request_id, r.chooser))
        {
            decided.push(super::decided(&tap, chooser));
            probe = shift(anchor, probe, id.get(), true)?;
            probe
                .submit(id, ChoiceResponse::PassPriority)
                .map_err(|_| invalid())?;
        }
        // From here on, only under the names of the sample.
        let Some(input) = input.and(renamed.get(at)) else {
            break;
        };
        let r = probe.pending().ok_or_else(invalid)?;
        if window(&asked) && !(window(r) && r.chooser == asked.chooser) {
            if !pass {
                return Err(invalid());
            }
            let id = r.request_id.get();
            probe = shift(anchor, probe, id + 1, false)?;
            continue;
        }
        let answer = if pass {
            // Passing is represented by can_pass, outside the action list.
            ChoiceResponse::PassPriority
        } else if let crate::choice::ChoicePayload::PriorityAction { actions, .. } = &r.payload {
            actions
                .iter()
                .find(|candidate| *candidate == input)
                .ok_or_else(invalid)?
                .clone()
        } else if r.reason.cr == "CR 702.94a"
            && *input == ChoiceResponse::Yes
            && r.validate(input).is_ok()
        {
            // A card that was revealed as it was drawn is public.
            ChoiceResponse::Yes
        } else if let Some(answer) = run.picked(at, r, &mut prng) {
            answer
        } else if private(r, &subjects) {
            if shown.brought_out(anchor, input) && r.validate(input).is_ok() {
                input.clone()
            } else {
                r.default_on_timeout.clone()
            }
        } else {
            input.clone()
        };
        decided.push(super::decided(&tap, r.chooser));
        probe.submit(r.request_id, answer).map_err(|_| invalid())?;
    }
    Ok(Prefix {
        chunk: probe,
        decided,
        world: read_tap(&tap).ok_or_else(invalid)?,
    })
}

/// The action that a shortened shortcut takes from the player with priority (CR 733.2c), if the
/// viewer knows that it applies. For the menu of another player it applies only if the action is
/// on the menu, which can depend on hidden cards (REQ-API-004). Passing always is.
fn known_exclusion(session: &Session, viewer: PlayerId) -> Option<&ChoiceResponse> {
    // An open action can ask another player.
    let chooser = session.live.game.turn().priority_player()?;
    let subjects = session.live.play.control.viewing_players(viewer);
    session
        .excluded
        .as_ref()
        .filter(|&a| *a == ChoiceResponse::PassPriority || subjects.contains(&chooser))
}

/// CR 730.5. The library cards that don't return from a child game which ended in the unfinished
/// resolution. In place of those that the viewer can't identify, `world` gets as many of the
/// same owner from the top of its sampled library: which cards of the match they were depends on
/// its hidden order (REQ-API-004). `hidden` are the resampled cards.
fn sample_returned(world: &mut World, hidden: &BTreeSet<CardId>, linked: &Assignments) {
    let sampled = |card: &CardId| hidden.contains(card) && !linked.contains_key(card);
    let mut used = BTreeSet::new();
    let mut children = std::mem::take(&mut world.play.returned_children);
    for excluded in &mut children {
        for player in world.zones.players() {
            let of = |zone| -> Vec<CardId> {
                let ids = world.zones.contents(zone).into_iter();
                ids.filter_map(|id| world.zones.object(id).map(|o| o.card))
                    .filter(&sampled)
                    .collect()
            };
            let cards = of(crate::zones::ZoneId::Library(player));
            // One of them can have been in the hand when the action began.
            let hand = of(crate::zones::ZoneId::Hand(player));
            let all = cards.iter().chain(&hand);
            let count = all.filter(|c| excluded.remove(c)).count();
            let new: Vec<_> = cards
                .iter()
                .filter(|c| !used.contains(*c))
                .take(count)
                .collect();
            used.extend(new.iter().copied().copied());
            excluded.extend(new.into_iter().copied());
        }
    }
    world.play.returned_children = children;
}

/// A local save key, separate from the network state hash. Include private
/// sampled assignments and the continuation, even if the board has not moved.
///
/// The key tells no more of the abilities on the stack than the checkpoint does (REQ-API-004,
/// CR-098). So two samples can share this digest and go on differently; `branch` then gives the
/// later one another key. But it has all that the checkpoint depends on: if it is equal, the
/// checkpoints are equal, and the samples are for the same players.
pub(super) fn root_key(
    world: &World,
    parent: &Session,
    prefix: &[ChoiceResponse],
    excluded: Option<&ChoiceResponse>,
) -> Result<String, ApiError> {
    let mut bytes = Vec::new();
    prefix.encode_canonical(&mut bytes);
    if !world.play.parent_cards.is_empty() {
        world.play.parent_cards.encode_canonical(&mut bytes);
    }
    world.play.injections.encode_canonical(&mut bytes);
    if !world.play.variants.seen.is_empty() {
        world.play.variants.seen.encode_canonical(&mut bytes);
    }
    if world.play.reveal_offers {
        bytes.extend_from_slice(b"reveal-offers");
    }
    world.replacements.encode_canonical(&mut bytes);
    for edit in &world.play.interventions {
        serde_json::to_vec(&edit.movement)
            .map_err(internal)?
            .encode_canonical(&mut bytes);
        edit.settle.encode_canonical(&mut bytes);
        edit.answers.encode_canonical(&mut bytes);
    }
    parent.state_version().encode_canonical(&mut bytes);
    parent.sandbox.sandboxed().encode_canonical(&mut bytes);
    // Only the shared shortcut proposal is public. Never hash a private priority menu.
    if parent.shortcut.is_some()
        && let Some(proposal) = parent.pending()
    {
        proposal.digest().encode_canonical(&mut bytes);
    }
    excluded.cloned().encode_canonical(&mut bytes);
    world.play.encode_sample(&mut bytes);
    world.checkpoint_hash().encode_canonical(&mut bytes);
    world.lki.encode_canonical(&mut bytes);
    world.memories.encode_canonical(&mut bytes);
    world.starting_player.encode_canonical(&mut bytes);
    world.play.opening.encode_canonical(&mut bytes);
    world.play.suspended.encode_canonical(&mut bytes);
    if unfinished_deal(world) {
        // Not part of the state until the deal reaches it.
        world.start.starting_player.encode_canonical(&mut bytes);
    }
    u64::try_from(world.turn_state.heartbeat().pass_count())
        .map_err(internal)?
        .encode_canonical(&mut bytes);
    if let Some(over) = &world.game_over {
        over.losers.encode_canonical(&mut bytes);
        over.winners.encode_canonical(&mut bytes);
        (over.reason as u8).encode_canonical(&mut bytes);
    }
    format_hash(&world.format)
        .map_err(internal)?
        .encode_canonical(&mut bytes);
    for (card, def) in world.defs.iter() {
        card.encode_canonical(&mut bytes);
        def.definition_hash.encode_canonical(&mut bytes);
    }
    Ok(sha256(&bytes).to_hex())
}

#[cfg(test)]
#[path = "fork_resolution_tests.rs"]
mod resolution_tests;

#[cfg(test)]
#[path = "fork/twin_tests.rs"]
mod twin_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::zones::ZoneId;

    /// REQ-API-002, REQ-NET-002: unset, explicitly neither, day and night are distinct.
    #[test]
    fn req_net_002_live_day_night_views() {
        use crate::designations::{DayNight, DesignationHost};
        let (mut e, parent) = started(TimeoutPolicy::AutoPass, 123);
        for (designation, expected) in [
            (None, None),
            (Some(DayNight::Neither), Some("NEITHER")),
            (Some(DayNight::Day), Some("DAY")),
            (Some(DayNight::Night), Some("NIGHT")),
        ] {
            if let Some(value) = designation {
                e.session_mut(parent).unwrap().live.set_day_night(value);
            }
            for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
                assert_eq!(
                    e.get_player_view(parent, viewer)
                        .unwrap()
                        .turn_info
                        .day_night
                        .as_deref(),
                    expected
                );
            }
            assert_eq!(
                e.get_omniscient_state(parent)
                    .unwrap()
                    .turn_info
                    .day_night
                    .as_deref(),
                expected
            );
        }
    }

    fn opts(salt: Option<u64>) -> ForkOptions {
        ForkOptions {
            determinize_for: Some(P1),
            fork_salt: salt,
            unknown_card_prior: UnknownCardPrior {
                lists: BTreeMap::from([(P2, BTreeMap::from([(BLUE.into(), 5)]))]),
            },
        }
    }

    fn same_projection(engine: &RulesEngine, source: MatchSessionId, target: MatchSessionId) {
        let mut a = engine.get_player_view(source, Viewer::Player(P1)).unwrap();
        let b = engine.get_player_view(target, Viewer::Player(P1)).unwrap();
        // Transport identifiers are specific to a session and its PRNG (REQ-NET-001).
        a.match_id.clone_from(&b.match_id);
        a.state_hash.clone_from(&b.state_hash);
        assert_eq!(a, b);
    }

    #[test]
    fn req_api_004_linked_subgame_assignments() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 53);
        play(&mut e, id, 2);
        let parent = &e.session(id).unwrap().live;
        let mut child = child_world(parent, 42).unwrap();
        let ids = child.zones.contents(ZoneId::Library(P2));
        assert!(ids.len() >= 2);
        let seen = child.zones.object(ids[0]).unwrap().card;
        let unseen = child.zones.object(ids[1]).unwrap().card;
        let source = child.play.parent_cards[&seen];
        child
            .play
            .knowledge
            .add_known(&child.zones, ids[0], P1)
            .unwrap();
        let constraints = observed_links(&child, P1, &Assignments::new()).unwrap();
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[&source].card_def_id, RED);
        let (sampled, _) = e
            .sample_world(parent, None, P1, &opts(None), &constraints)
            .unwrap();
        let links = inherited_links(&child, &sampled).unwrap();
        assert_eq!(links[&seen].card_def_id, RED);
        assert_eq!(links[&unseen].card_def_id, BLUE);
        // Neither a different prior nor a different true hidden assignment
        // can make this child sample the same physical cards a second time.
        let mut different = opts(None);
        different
            .unknown_card_prior
            .lists
            .insert(P2, BTreeMap::from([(BLACK.into(), 5)]));
        for name in [RED, BLACK] {
            Arc::make_mut(&mut child.defs).insert(unseen, e.cards[name].clone());
            let (fork, _) = e
                .sample_world(&child, None, P1, &different, &links)
                .unwrap();
            assert_eq!(fork.defs[&unseen].card_def_id, BLUE);
            assert!(
                !fork
                    .play
                    .knowledge
                    .can_identify(&fork.zones, P1, ids[1])
                    .unwrap()
            );
        }
        let mut conflict = links;
        conflict.insert(seen, e.cards[BLUE].clone());
        assert!(matches!(
            e.sample_world(&child, None, P1, &different, &conflict),
            Err(ApiError::IllegalResponse(_))
        ));
    }

    #[test]
    fn req_api_004_departed_hidden_definitions() {
        let mut e = engine();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.players.max = 3;
        cfg.decks.push(deck_of(BLACK, 5));
        let id = e.create_match(cfg, 33).unwrap();
        play(&mut e, id, 6);
        e.concede(id, PlayerId::new(3)).unwrap();
        let child = e.fork_match(id, opts(None)).unwrap();
        let wire = SessionWire::from_bytes(&e.serialize_state(child).unwrap()).unwrap();
        assert!(wire.cards.iter().all(|json| !json.contains(BLACK)));
        assert!(
            e.session(child)
                .unwrap()
                .live
                .defs
                .values()
                .all(|d| d.card_def_id != BLACK)
        );
    }

    #[test]
    fn req_api_004_hand_replay_guard() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 123);
        play(&mut e, id, 3);
        let live = &e.session(id).unwrap().live;
        let mut changed = live.clone();
        let id = live.zones.contents(ZoneId::Hand(P1))[0];
        let card = live.zones.object(id).unwrap().card;
        Arc::make_mut(&mut changed.defs)
            .get_mut(&card)
            .unwrap()
            .card_def_id
            .push_str(".different");
        assert!(verify_hands(live, &changed, P1).is_err());
        assert!(verify_hands(live, &changed, P2).is_ok());
    }

    #[test]
    fn req_api_004_host_closed_lists_noninterference() {
        let (mut e, parent) = started(TimeoutPolicy::AutoPass, 123);
        let mut other = config(TimeoutPolicy::AutoPass);
        other.decks[1] = deck_of(BLACK, 5);
        let alternate = e.create_match(other, 123).unwrap();
        for steps in [0, 1, 1, 1, 5, 12] {
            for id in [parent, alternate] {
                play(&mut e, id, steps);
            }
            let parent_save = e.serialize_state(parent).unwrap();
            let child = e.fork_match(parent, opts(None)).unwrap();
            same_projection(&e, parent, child);
            let saved = e.serialize_state(child).unwrap();
            let wire = SessionWire::from_bytes(&saved).unwrap();
            assert!(wire.decks.is_empty() && wire.answers.is_empty() && wire.edits.is_empty());
            assert_eq!(wire.seed, 0);
            assert!(wire.cards.iter().all(|json| !json.contains(RED)));
            assert!(matches!(
                e.export_replay_log(child),
                Err(ReplayError::NotRecorded)
            ));
            for source in [parent, alternate] {
                let second = e.fork_match(source, opts(Some(0))).unwrap();
                assert_eq!(saved, e.serialize_state(second).unwrap());
            }
            let diff = e.fork_match(parent, opts(Some(1))).unwrap();
            assert_ne!(saved, e.serialize_state(diff).unwrap());
            let hand = &e.get_omniscient_state(child).unwrap().zones.hands["PLAYER_2"];
            assert!(hand.iter().all(|c| c.card_def_id.as_deref() == Some(BLUE)));
            play(&mut e, child, 2);
            assert_eq!(parent_save, e.serialize_state(parent).unwrap());
            let restored = e.deserialize_state(&saved).unwrap();
            play(&mut e, restored, 2);
            assert_eq!(
                e.serialize_state(child).unwrap(),
                e.serialize_state(restored).unwrap()
            );
        }
    }

    /// REQ-API-004, REQ-CORE-004: controlling a seat makes its hand visible, without
    /// adding the controller to the stored knowledge of each card.
    #[test]
    fn req_api_004_host_controlled_hand_survives_sampling() {
        for open in [false, true] {
            let mut e = engine();
            let mut cfg = config(TimeoutPolicy::AutoPass);
            cfg.format.deck_lists_open = open;
            if open {
                cfg.decks[1] = mixed_deck();
            }
            let parent = e.create_match(cfg, 73).unwrap();
            play(&mut e, parent, 3);
            let w = &mut e.session_mut(parent).unwrap().live;
            w.play.control.add_control_effect(P2, P1);
            w.play.control.begin_turn(P2);
            let hand = w.zones.contents(ZoneId::Hand(P2))[0];
            let before = e.live_cards(parent, P2);
            for salt in [0, 17, 42] {
                let child = e.fork_match(parent, opts(Some(salt))).unwrap();
                same_projection(&e, parent, child);
                let (library, sampled) = e.live_cards(child, P2);
                assert_eq!(sampled, before.1);
                if !open {
                    assert!(!library.is_empty() && library.iter().all(|d| d == BLUE));
                }
                let world = &e.session(child).unwrap().live;
                assert!(
                    !world
                        .play
                        .knowledge
                        .can_identify(&world.zones, P1, hand)
                        .unwrap()
                );
                let repeated = e.fork_match(parent, opts(Some(salt))).unwrap();
                assert_eq!(
                    e.serialize_state(child).unwrap(),
                    e.serialize_state(repeated).unwrap()
                );
                assert_eq!(e.live_cards(parent, P2), before);
            }
        }
    }

    #[test]
    fn req_api_004_host_tracks_positions_and_resumes_without_parent() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 73);
        play(&mut e, id, 3);
        let w = &mut e.session_mut(id).unwrap().live;
        let hand = w.zones.contents(ZoneId::Hand(P2))[0];
        let top = w.zones.contents(ZoneId::Library(P2))[0];
        w.play.knowledge.add_known(&w.zones, hand, P1).unwrap();
        w.play
            .knowledge
            .set_position_known(&w.zones, P1, P2, 0, top)
            .unwrap();
        let f = e.fork_match(id, opts(Some(8))).unwrap();
        same_projection(&e, id, f);
        let omni = e.get_omniscient_state(f).unwrap();
        assert_eq!(
            omni.zones.libraries["PLAYER_2"][0].card_def_id.as_deref(),
            Some(RED)
        );
        assert_eq!(
            omni.zones.hands["PLAYER_2"]
                .iter()
                .filter(|v| v.card_def_id.as_deref() == Some(RED))
                .count(),
            1
        );
        let saved = e.serialize_state(f).unwrap();
        assert!(engine().deserialize_state(&saved).is_err());
        e.sessions.clear();
        let restored = e.deserialize_state(&saved).unwrap();
        play_out(&mut e, restored);
        let done = e.fork_match(restored, opts(None)).unwrap();
        assert!(e.game_over(done).unwrap().is_some());
        same_projection(&e, restored, done);
    }

    #[test]
    fn req_api_004_host_prior_errors_plain_and_open_forks() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 33);
        let saved = e.serialize_state(id).unwrap();
        let plain = e.fork_match(id, ForkOptions::default()).unwrap();
        assert_eq!(saved, e.serialize_state(plain).unwrap());
        let mut missing = ForkOptions {
            determinize_for: Some(P1),
            ..ForkOptions::default()
        };
        assert!(matches!(
            e.fork_match(id, missing.clone()),
            Err(ApiError::IllegalResponse(_))
        ));
        assert_eq!(
            fork_error(crate::fork::ForkError::Internal("invalid slot".into())),
            ApiError::Internal("invalid slot".into())
        );
        assert_eq!(saved, e.serialize_state(id).unwrap());
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.deck_lists_open = true;
        cfg.decks[1] = mixed_deck();
        let open = e.create_match(cfg, 33).unwrap();
        let f = e.fork_match(open, missing.clone()).unwrap();
        same_projection(&e, open, f);
        let search = e.fork_match(f, missing.clone()).unwrap();
        same_projection(&e, f, search);
        play_out(&mut e, search);
        missing.determinize_for = Some(PlayerId::new(44));
        assert_eq!(e.fork_match(id, missing), Err(ApiError::UnknownPlayer));
    }

    #[test]
    fn req_api_004_host_fork_preserves_public_shortcut_without_parent_history() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 9);
        play(&mut e, id, 2);
        let p = e.get_pending_choice(id).unwrap().unwrap().chooser;
        e.propose_shortcut(id, p, vec![(p, ChoiceResponse::PassPriority)])
            .unwrap();
        let f = e.fork_match(id, opts(None)).unwrap();
        let q = e.get_pending_choice(f).unwrap().unwrap();
        assert_eq!(e.get_pending_choice(id).unwrap(), Some(q.clone()));
        let saved = e.serialize_state(f).unwrap();
        assert!(
            SessionWire::from_bytes(&saved)
                .unwrap()
                .shortcuts
                .is_empty()
        );
        let r = e.deserialize_state(&saved).unwrap();
        e.submit_action(
            r,
            q.chooser,
            PlayerAction::Respond {
                request_id: q.request_id,
                response: ChoiceResponse::Accept,
            },
        )
        .unwrap();
        play_out(&mut e, r);
        assert_eq!(e.get_pending_choice(id).unwrap(), Some(q));
    }

    fn interrupt_target(e: &mut RulesEngine, saved: &[u8]) {
        use crate::sandbox::{SandboxCommand, SandboxRequest};
        let id = e.deserialize_state(saved).unwrap();
        let object = e.session(id).unwrap().live.zones.contents(ZoneId::Hand(P2))[0];
        for command in [
            SandboxCommand::InjectReplacementEffect {
                node: serde_json::json!({
                    "abilityId":"pause","kind":"REPLACEMENT","optional":true,
                    "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
                    "replaceWith":[{"op":"SKIP"}]
                }),
                controller: P2,
                source: Some(object),
            },
            SandboxCommand::MoveObject {
                object,
                to: ZoneId::Graveyard(P2),
                position: crate::zones::Position::Top,
                bypass_replacements: false,
                bypass_triggers: false,
            },
        ] {
            e.execute_sandbox_command(
                id,
                &SandboxRequest {
                    command,
                    run_sba_and_triggers_after: false,
                },
            )
            .unwrap();
        }
        let pending = e.get_pending_choice(id).unwrap().unwrap();
        assert_eq!(pending.chooser, P2);
        assert_eq!(pending.choice_type, ChoiceType::ChooseOptionalTrigger);
        let save = e.serialize_state(id).unwrap();
        let copy = e.deserialize_state(&save).unwrap();
        for session in [id, copy] {
            let before = e.session(session).unwrap().state_version();
            let respond = |response| PlayerAction::Respond {
                request_id: pending.request_id,
                response,
            };
            assert!(
                e.submit_action(session, P1, respond(ChoiceResponse::Yes))
                    .is_err()
            );
            assert_eq!(e.serialize_state(session).unwrap(), save);
            e.submit_action(session, P2, respond(ChoiceResponse::Yes))
                .unwrap();
            // The original cast is still in progress. Replaying its declaration
            // must not consume a second action id or ask either seat to recast.
            assert_eq!(e.session(session).unwrap().state_version(), before + 1);
            let resumed = e.get_pending_choice(session).unwrap().unwrap();
            assert_eq!(resumed.chooser, P1);
            assert_eq!(resumed.choice_type, ChoiceType::ChooseTargets);
            e.execute_sandbox_command(
                session,
                &SandboxRequest {
                    command: SandboxCommand::RewindToSnapshot { ticks: 1 },
                    run_sba_and_triggers_after: true,
                },
            )
            .unwrap();
            let restored = e.get_pending_choice(session).unwrap().unwrap();
            assert_eq!(restored.choice_type, ChoiceType::ChooseOptionalTrigger);
            assert_eq!(restored.chooser, P2);
        }
    }

    #[test]
    fn req_api_004_host_nested_target_undo_and_private_prior() {
        use crate::choice::{ChoicePayload, ChoiceTarget};
        use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
        let mut e = engine();
        let mut spell = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/spells/burn_3_any_target.json"
        ))
        .unwrap();
        spell.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.starting_player = Some(P1);
        cfg.format.allow_engine_undo = true;
        cfg.decks[0] = deck_of(&spell.card_def_id, 5);
        assert!(
            e.register_card_definitions(vec![spell.seal().unwrap()])
                .rejected
                .is_empty()
        );
        let mut save = None;
        for name in [RED, BLACK] {
            cfg.decks[1] = deck_of(name, 5);
            let source = e.create_match(cfg.clone(), 1).unwrap();
            play(&mut e, source, 2);
            let r = e.get_pending_choice(source).unwrap().unwrap();
            let ChoicePayload::PriorityAction { actions, .. } = r.payload else {
                panic!("expected priority");
            };
            let cast = actions
                .into_iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                .unwrap();
            e.submit_action(
                source,
                P1,
                PlayerAction::Respond {
                    request_id: r.request_id,
                    response: cast,
                },
            )
            .unwrap();
            let q = e.get_pending_choice(source).unwrap().unwrap();
            assert_eq!(q.choice_type, ChoiceType::ChooseTargets);
            let original = e.serialize_state(source).unwrap();
            let child = e.fork_match(source, opts(None)).unwrap();
            same_projection(&e, source, child);
            assert_eq!(e.get_pending_choice(child).unwrap(), Some(q.clone()));
            let bytes = e.serialize_state(child).unwrap();
            if let Some(prior) = &save {
                assert_eq!(prior, &bytes);
            }
            interrupt_target(&mut e, &bytes);
            save = Some(bytes);
            let set = SandboxRequest {
                command: SandboxCommand::MutatePlayer {
                    player: P2,
                    mutations: vec![PlayerMutation::SetLife(3)],
                },
                run_sba_and_triggers_after: false,
            };
            e.execute_sandbox_command(child, &set).unwrap();
            let edited = e.serialize_state(child).unwrap();
            let copy = e.deserialize_state(&edited).unwrap();
            for id in [child, copy] {
                let req = e.get_pending_choice(id).unwrap().unwrap();
                let response = ChoiceResponse::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Player(P2)]],
                };
                e.submit_action(
                    id,
                    P1,
                    PlayerAction::Respond {
                        request_id: req.request_id,
                        response,
                    },
                )
                .unwrap();
                let ticks = play(&mut e, id, 5).len();
                assert_eq!(e.game_over(id).unwrap().unwrap().winners, vec![P1]);
                e.execute_sandbox_command(
                    id,
                    &SandboxRequest {
                        command: SandboxCommand::RewindToSnapshot { ticks },
                        run_sba_and_triggers_after: false,
                    },
                )
                .unwrap();
                assert_eq!(
                    e.get_pending_choice(id).unwrap().unwrap().choice_type,
                    ChoiceType::ChooseTargets
                );
            }
            assert_eq!(original, e.serialize_state(source).unwrap());
        }
    }

    #[test]
    fn req_api_004_host_payment_in_progress() {
        use crate::choice::ChoicePayload;
        let mut e = RulesEngine::new();
        let land = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/lands/mana_land_green.json"
        ))
        .unwrap();
        let mut creature = defs().remove(0);
        creature.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{G}").unwrap());
        let mut deck = deck_of(&land.card_def_id, 4);
        deck.main.extend(deck_of(&creature.card_def_id, 4).main);
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.starting_hand_size = 7;
        cfg.starting_player = Some(P1);
        cfg.format.deck_lists_open = true;
        cfg.decks = vec![deck.clone(), deck];
        assert!(
            e.register_card_definitions(vec![land, creature.seal().unwrap()])
                .rejected
                .is_empty()
        );
        let id = e.create_match(cfg, 37).unwrap();
        let mut played = false;
        for _ in 0..24 {
            let r = e.get_pending_choice(id).unwrap().unwrap();
            let PlayerAction::Respond { mut response, .. } = scripted(&e, id).unwrap().1;
            match &r.payload {
                ChoicePayload::PriorityAction { actions, .. } if r.chooser == P1 => {
                    if let Some(action) = actions.iter().find(|a| match a {
                        ChoiceResponse::PlayLand { .. } => !played,
                        ChoiceResponse::InitiateCast { .. } => played,
                        _ => false,
                    }) {
                        played = true;
                        response = action.clone();
                    }
                }
                ChoicePayload::PayManaAndCosts {
                    mana_abilities,
                    auto_pay,
                    ..
                } => {
                    let original = e.serialize_state(id).unwrap();
                    let child = e
                        .fork_match(
                            id,
                            ForkOptions {
                                determinize_for: Some(P1),
                                ..Default::default()
                            },
                        )
                        .unwrap();
                    same_projection(&e, id, child);
                    assert_eq!(e.get_pending_choice(child).unwrap().as_ref(), Some(&r));
                    let save = e.serialize_state(child).unwrap();
                    let copy = e.deserialize_state(&save).unwrap();
                    for target in [child, copy] {
                        let response = ChoiceResponse::PayCosts {
                            auto_pay: *auto_pay,
                            methods: vec![],
                            mana_abilities: if *auto_pay {
                                vec![]
                            } else {
                                mana_abilities.clone()
                            },
                        };
                        e.submit_action(
                            target,
                            r.chooser,
                            PlayerAction::Respond {
                                request_id: r.request_id,
                                response,
                            },
                        )
                        .unwrap();
                        // Activating a mana ability reopens the payment window.
                        // Pay from the new pool before both seats pass priority.
                        let payment = e.get_pending_choice(target).unwrap().unwrap();
                        assert!(matches!(
                            payment.payload,
                            ChoicePayload::PayManaAndCosts { auto_pay: true, .. }
                        ));
                        play(&mut e, target, 3);
                        assert_eq!(
                            e.get_omniscient_state(target)
                                .unwrap()
                                .zones
                                .battlefield
                                .len(),
                            2
                        );
                    }
                    assert_eq!(
                        e.serialize_state(child).unwrap(),
                        e.serialize_state(copy).unwrap()
                    );
                    assert_eq!(e.serialize_state(id).unwrap(), original);
                    return;
                }
                _ => (),
            }
            e.submit_action(
                id,
                r.chooser,
                PlayerAction::Respond {
                    request_id: r.request_id,
                    response,
                },
            )
            .unwrap();
        }
        panic!("payment never offered");
    }
}
