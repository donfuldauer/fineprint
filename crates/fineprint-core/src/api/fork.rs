// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! State-rooted AI search (REQ-API-004). Never clone a parent session into a search.
use super::*;
use crate::fork::{
    ForkComponents, ForkContext, ForkRequest, UnknownCardPrior, fork_assignments, identifies_card,
    physical_cards,
};
use crate::txn::Transactional;
use fineprint_base::ids::{CardId, ObjectId};
use std::collections::BTreeSet;

#[path = "fork/supplements.rs"]
mod supplements;

/// How many samples are drawn to find one that shows the viewer the same cards as the match. Only
/// a random result of the unfinished resolution can take more than one.
const SHOWN_ATTEMPTS: u32 = 16;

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
            let (chunk, world) = suspended_parent(base, answers)?;
            let checkpoint = world_checkpoint(&world, child.parents.last(), true);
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
        // A child also shows cards that its unfinished resolution brought out.
        let pending = parent.chunk.as_ref().and_then(Chunk::pending);
        let mut linked: Assignments = Shown::of(&parent.live, pending, viewer).definitions();
        let mut observed = Vec::with_capacity(suspended.len());
        for child in suspended
            .iter()
            .skip(1)
            .chain(std::iter::once(&parent.live))
            .rev()
        {
            linked = observed_links(child, viewer, &linked)?;
            observed.push(linked.clone());
        }
        let excluded = known_exclusion(parent, viewer);
        let mut parents = Vec::with_capacity(suspended.len());
        let mut keys = Vec::new();
        let mut inner: Option<World> = None;
        for (index, (Parent { chunk, .. }, live)) in
            parent.parents.iter().zip(&suspended).enumerate()
        {
            // The state inside the resolution differs by what other players did in secret, for
            // example the card they found. The one before it doesn't, and it shows the same.
            let before = inner.as_ref().unwrap_or(before_child(live));
            let (base, answers) = self.sample_world(before, Some(chunk), viewer, &opts, &linked)?;
            let (_, resumed) = suspended_parent(&base, &answers)?;
            verify_hands(live, &resumed, viewer)?;
            let child = suspended.get(index + 1).unwrap_or(&parent.live);
            let mut child = before_child(child).clone();
            let known = observed.pop().unwrap_or_default();
            sample_parents(&mut child, live, &resumed, &known)?;
            linked = inherited_links(&child, &resumed)?;
            inner = Some(child);
            root_key(&base, parent, &answers, excluded)?.encode_canonical(&mut keys);
            parents.push((base, answers));
        }
        let live = inner.as_ref().unwrap_or(&parent.live);
        let (world, prefix) =
            self.sample_world(live, parent.chunk.as_ref(), viewer, &opts, &linked)?;
        let mut key = root_key(&world, parent, &prefix, excluded)?;
        if !keys.is_empty() {
            key.encode_canonical(&mut keys);
            key = sha256(&keys).to_hex();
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
        });
        let child = root.open(root.origin())?;
        verify_hands(&parent.live, &child.live, viewer)?;
        let child_id = self.insert(child)?;
        self.roots.insert(key, root);
        Ok(child_id)
    }

    fn sample_world(
        &self,
        live: &World,
        chunk: Option<&Chunk>,
        viewer: PlayerId,
        opts: &ForkOptions,
        linked: &Assignments,
    ) -> Result<(World, Vec<ChoiceResponse>), ApiError> {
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
                if let Some(def) = live.printed_card(card) {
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
        let mut shown = Shown::of(live, chunk.and_then(Chunk::pending), viewer);
        shown.linked = linked.keys().copied().collect();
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
        hidden.retain(|card| !shown.cards.contains_key(card));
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
        let names = SecretNames::sample(&mut world, live, &hidden);
        sample_returned(&mut world, &hidden, linked);
        prune_departed(&mut world, viewer);
        world.prune_digital(&hidden);
        world.play.domain.clear();
        world.play.checkpoints.clear();
        world.play.resume = None;
        if world.scheduler.is_some() {
            world.play.suspended = chunk.and_then(Chunk::pending).map(|r| r.choice_type);
        }
        let mut cards: BTreeMap<_, _> = world
            .defs
            .keys()
            .filter_map(|&card| world.printed_card(card))
            .map(|d| (d.card_def_id.clone(), d.clone()))
            .collect();
        // Hand visibility does not confer access to another player's sideboard.
        world.play.lessons.retain(|&owner, _| owner == viewer);
        for name in world.play.lessons.values().flatten() {
            let def = live
                .catalog
                .get(name)
                .ok_or_else(|| ApiError::UnknownCard(name.clone()))?;
            cards.insert(name.clone(), def.clone());
        }
        World::include_tokens(&mut cards, &self.cards);
        // CR 201.4, 702.106a. The names a player may choose are the same for every player and
        // don't depend on the decks.
        if live.format.format_id == "intrigue" {
            cards.extend(live.catalog.iter().map(|(k, d)| (k.clone(), d.clone())));
        }
        world.catalog = Arc::new(cards);
        continuation(chunk, world, viewer, &hidden, &decks, &names, &shown)
    }
}

/// Per face-down command object the viewer cannot identify, the names that replace those its
/// owner chose secretly (CR 702.106a). Their number follows the sampled card, so it doesn't
/// tell how many were chosen (CR 702.106f).
struct SecretNames(BTreeMap<ObjectId, Vec<String>>);

impl SecretNames {
    /// Draws distinct names with the forked PRNG and stores them in `world`, the sampled copy
    /// of `live`. Objects ascending; draws nothing if there is no such object.
    fn sample(world: &mut World, live: &World, hidden: &BTreeSet<CardId>) -> SecretNames {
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
        let names = SecretNames(names);
        names.apply(world);
        names
    }

    /// Replaces the Memory of every such object `world` has. The viewer can see none of it.
    fn apply(&self, world: &mut World) {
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
    }
}

type Assignments = BTreeMap<CardId, CardDefinitionDSL>;

/// The question before each search and the search itself (CR 701.23a, CR 734.1): the chooser
/// looks at the library cards that it offers.
const SEARCHES: [&str; 2] = ["CR 701.23a", "CR 734.1"];

/// What an unfinished resolution showed the viewer that the recorded world, which is the one
/// before the resolution, still hides (REQ-API-004). A sample keeps these cards as they are, so
/// that the replay shows them again.
#[derive(Default)]
struct Shown {
    /// Cards that were in a zone, with their definition and the zone they are in now.
    cards: BTreeMap<CardId, (CardDefinitionDSL, crate::zones::ZoneId)>,
    /// Cards that were in a supplementary deck.
    decks: BTreeSet<CardId>,
    /// Cards that a child game showed to have been in the library as it began.
    linked: BTreeSet<CardId>,
    /// The cards that the viewer identifies now, as which objects.
    now: BTreeMap<CardId, ObjectId>,
    /// Every object there is now.
    objects: BTreeSet<ObjectId>,
}

impl Shown {
    fn of(live: &World, pending: Option<&PendingChoiceRequest>, viewer: PlayerId) -> Shown {
        let mut shown = Shown::default();
        let unfinished = pending.and_then(|r| Some((r, live.unfinished(r)?)));
        let subjects = live.play.control.viewing_players(viewer);
        let partner = crate::format::paired::partner(&live.game, viewer);
        let knows = |knowledge, permanents, record: crate::zones::ObjectRecord, card| {
            partner.is_some_and(|p| record.zone == crate::zones::ZoneId::Hand(p))
                || identifies_card(knowledge, permanents, record, card, &subjects)
        };
        let (zones, permanents, knowledge) = unfinished.as_ref().map_or(
            (&live.zones, &live.permanents, &live.play.knowledge),
            |(_, now)| (&now.zones, &now.permanents, &now.knowledge),
        );
        shown.objects = zones.all_object_ids().into_iter().collect();
        for (card, record) in residences_in(zones, permanents) {
            if knows(knowledge, permanents, record, card) {
                shown.now.insert(card, record.id);
            }
        }
        let Some((request, now)) = &unfinished else {
            return shown;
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
        let cards = self.cards.iter();
        cards.map(|(&card, (def, _))| (card, def.clone())).collect()
    }

    /// Puts the library cards among them back at the index they have in `live`. The card that
    /// was sampled there takes the place of the shown one, so known positions don't move.
    fn keep_positions(&self, world: &mut World, live: &World) -> Result<(), ApiError> {
        for owner in live.zones.players() {
            let library = crate::zones::ZoneId::Library(owner);
            let mut order = world.zones.contents(library);
            let sampled = order.clone();
            for (index, id) in live.zones.contents(library).into_iter().enumerate() {
                if live
                    .zones
                    .object(id)
                    .is_some_and(|o| self.cards.contains_key(&o.card))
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
        !objects.is_empty()
            && objects.iter().all(|&id| {
                anchor
                    .zones
                    .object(id)
                    .is_some_and(|o| !o.zone.kind().is_public() && self.cards.contains_key(&o.card))
            })
    }

    /// Whether the resolution that `world` leaves unfinished at `pending` shows the same cards.
    fn reached(&self, world: &World, pending: Option<&PendingChoiceRequest>) -> bool {
        if self.cards.is_empty() {
            return true;
        }
        let Some(now) = pending.and_then(|r| world.unfinished(r)) else {
            return false;
        };
        let zones = residences_in(&now.zones, &now.permanents);
        self.cards
            .iter()
            .all(|(card, (_, zone))| zones.get(card).map(|o| o.zone) == Some(*zone))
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

/// CR 730.1a. A child game numbers the library cards of the game around it from top to bottom, so
/// its real pairs tell the hidden order (REQ-API-004). Except for the `known` cards, whose
/// identity the viewer saw in the child, pairs the cards in the order of the sampled library.
/// `real` and `sampled` are the game around it as the child began.
fn sample_parents(
    child: &mut World,
    real: &World,
    sampled: &World,
    known: &Assignments,
) -> Result<(), ApiError> {
    let library = |world: &World, player| -> Vec<CardId> {
        let ids = world.zones.contents(crate::zones::ZoneId::Library(player));
        let records = ids.into_iter().filter_map(|id| world.zones.object(id));
        records.map(|o| o.card).collect()
    };
    let residences = residences(child);
    let pairs = &mut child.play.parent_cards;
    pairs.retain(|card, _| residences.contains_key(card));
    for player in real.zones.players() {
        let own: BTreeSet<CardId> = library(real, player).into_iter().collect();
        let sources = library(sampled, player);
        let mut sources = sources.into_iter().filter(|c| !known.contains_key(c));
        for source in pairs.values_mut() {
            if own.contains(source) && !known.contains_key(source) {
                *source = sources.next().ok_or_else(inconsistent_links)?;
            }
        }
    }
    Ok(())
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

/// The world before the resolution that `live` starts a child game in.
fn before_child(live: &World) -> &World {
    live.play.before_child.as_deref().unwrap_or(live)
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
    if (sampled.scheduler.is_none()
        && !setup
        && sampled.play.child_seed.is_none()
        && chunk.base().play.interventions.is_empty())
        || sampled.game_over.is_some()
        || chunk.pending().is_some_and(|r| boundary(&sampled, r))
    {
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
    names.apply(&mut anchor);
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
            edit.answers = if setup {
                setup_prefix(&anchor, &source, viewer, &edit.answers, names)?
            } else {
                sampled_prefix(&mut anchor, &source, viewer, &edit.answers, shown)?.0
            }
            .answers()
            .to_vec();
        }
        source.play.interventions.push(original);
        anchor.play.interventions.push(edit);
    }
    let invalid = || ApiError::IllegalResponse("sample cannot resume this action".into());
    if setup {
        let probe = setup_prefix(&anchor, &source, viewer, chunk.answers(), names)?;
        return Ok((anchor, probe.answers().to_vec()));
    }
    let subjects = source.play.control.viewing_players(viewer);
    let hidden = |r: &PendingChoiceRequest| hidden_window(r, &subjects);
    let secret = chunk.pending().is_some_and(hidden);
    // A random result of the unfinished resolution that the viewer saw should come out again. If
    // it never does, the last sample that asks the same question is used.
    let mut last = Err(invalid());
    for _ in 0..SHOWN_ATTEMPTS {
        let mut start = anchor.clone();
        let answers = &chunk.answers()[index..];
        if let Ok((probe, world)) = sampled_prefix(&mut start, &source, viewer, answers, shown) {
            let reached = probe
                .pending()
                .map(|r| (r.chooser, r.choice_type, ordinary(&world, r)));
            // The viewer can't notice that the sample has no such window. It goes on.
            let without = secret && !probe.pending().is_some_and(hidden);
            if without || reached == asked {
                let same = without || shown.reached(&world, probe.pending());
                last = Ok((start, probe.answers().to_vec()));
                if same {
                    break;
                }
            }
        }
        if shown.cards.is_empty() {
            // Another draw is of no use.
            break;
        }
        anchor.game.prng_mut().next_u64();
    }
    last
}

/// Whether the game start waits for a choice made before the opening hands were dealt.
fn unfinished_deal(world: &World) -> bool {
    world.scheduler.is_none()
        && world.play.opening.is_none()
        && world.play.child_seed.is_none()
        && world.game_over.is_none()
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
) -> Result<Chunk, ApiError> {
    let invalid = || ApiError::IllegalResponse("sample cannot resume this action".into());
    let subjects = BTreeSet::from([viewer]);
    let private = |r: &PendingChoiceRequest| private(r, &subjects);
    let secret =
        |r: &PendingChoiceRequest| r.choice_type == ChoiceType::ChooseCardName && private(r);
    let decision = |r: &PendingChoiceRequest| (r.chooser, r.choice_type, r.reason.source);
    let start = |world: &World| {
        ChoiceSession::start(world.clone(), procedure(Arc::new(Mutex::new(None))))
            .map_err(|_| invalid())
    };
    let mut original = start(source)?;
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
    let mut probe = start(anchor)?;
    let mut asked = BTreeMap::<ObjectId, usize>::new();
    loop {
        let r = probe.pending().ok_or_else(invalid)?;
        if kept.is_empty() && decision(r) == target {
            return Ok(probe);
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
            if private(r) {
                r.default_on_timeout.clone()
            } else {
                answer
            }
        };
        let id = r.request_id;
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

/// The cards that a question let another seat pick without showing them to the viewer, with the
/// hidden zone they were in: a card found in a library (CR 701.23e) or put there from a hand
/// (CR 400.2, 402.3). The request itself isn't secret, so its other parts, the number of cards
/// included, are known.
#[derive(Default)]
struct Secret(BTreeMap<ObjectId, Pick>);

/// A picked card in `zone`. If the viewer was shown something since, the picks that would have
/// shown them the same.
struct Pick {
    zone: crate::zones::ZoneId,
    alike: Option<BTreeSet<ObjectId>>,
}

/// A card in a hidden zone at a question of another seat.
struct Unseen {
    card: CardId,
    zone: crate::zones::ZoneId,
    /// Whether the viewer identified it at the question. That doesn't tell whether it was picked.
    known: bool,
}

impl Secret {
    /// Those of the cards picked by `answer` whose pick the viewer didn't observe since. `alike`
    /// gives the picks that look the same to the viewer, see [`alike`].
    fn of(
        world: &World,
        r: &PendingChoiceRequest,
        answer: &ChoiceResponse,
        viewer: PlayerId,
        shown: &Shown,
        alike: impl FnOnce(&[ObjectId]) -> BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    ) -> Secret {
        let mut unseen = Secret::unseen(world, r, picked(answer), viewer);
        // Seen in a new place.
        unseen.retain(|id, c| shown.now.get(&c.card).is_none_or(|now| now == id));
        // A card that is still where it was can have been shown there. That it is known doesn't
        // tell that: the viewer can have known it before, or have seen it for another reason.
        let there = unseen.keys().filter(|id| shown.objects.contains(id));
        let there: Vec<ObjectId> = there.copied().collect();
        let mut alike = if there.is_empty() {
            BTreeMap::new()
        } else {
            alike(&there)
        };
        let picks = unseen.into_iter().map(|(id, c)| {
            let (zone, alike) = (c.zone, alike.remove(&id));
            (id, Pick { zone, alike })
        });
        Secret(
            picks
                .filter(|(_, p)| p.alike.as_ref().is_none_or(|a| a.len() > 1))
                .collect(),
        )
    }

    /// Those of `objects` whose pick `world` doesn't show the viewer when it asks `r`.
    fn unseen(
        world: &World,
        r: &PendingChoiceRequest,
        objects: Vec<ObjectId>,
        viewer: PlayerId,
    ) -> BTreeMap<ObjectId, Unseen> {
        use crate::zones::ZoneId;
        // CR 724.4. Who controls the chooser sees what the chooser sees.
        let subjects = world.play.control.viewing_players(viewer);
        let told =
            subjects.contains(&r.chooser) || r.reveal_to.iter().any(|p| subjects.contains(p));
        if told || objects.is_empty() {
            return BTreeMap::new();
        }
        let partner = crate::format::paired::partner(&world.game, viewer);
        let now = world.unfinished(r);
        let (zones, permanents, knowledge) = now.as_ref().map_or(
            (&world.zones, &world.permanents, &world.play.knowledge),
            |now| (&now.zones, &now.permanents, &now.knowledge),
        );
        let unseen = objects.into_iter().filter_map(|id| {
            let record = *zones.object(id)?;
            // Someone who sees a hand sees which card leaves it.
            let watched = matches!(record.zone, ZoneId::Hand(p)
                if subjects.contains(&p) || partner == Some(p));
            let card = Unseen {
                card: record.card,
                zone: record.zone,
                known: identifies_card(knowledge, permanents, record, record.card, &subjects),
            };
            (!watched && !record.zone.kind().is_public()).then_some((id, card))
        });
        unseen.collect()
    }

    /// `answer` with every secret card replaced by one that the sampled `r` offers from the same
    /// zone, so a stated quality holds. It can be one that the viewer knew before the pick, but
    /// none that is known to be somewhere else.
    fn sample(
        &self,
        world: &World,
        r: &PendingChoiceRequest,
        answer: &ChoiceResponse,
        viewer: PlayerId,
        shown: &Shown,
    ) -> Option<ChoiceResponse> {
        use crate::choice::ChoicePayload;
        let offered = match &r.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
            ChoicePayload::OrderCards { cards, .. } => cards.clone(),
            _ => vec![],
        };
        // A move that the viewer didn't observe ends what they knew about the zone. So a card
        // that they still know there is not the one that left.
        let left = self.0.keys().any(|id| !shown.objects.contains(id));
        let mut pool = Secret::unseen(world, r, offered, viewer);
        let elsewhere = |id: &ObjectId, c: &Unseen| {
            let now = shown.now.get(&c.card);
            now.is_some_and(|now| now != id || !c.known || left) || shown.linked.contains(&c.card)
        };
        // A copy: the draws of the resolution don't move.
        let mut prng = world.game.prng().clone();
        let mut answer = answer.clone();
        let lists: Vec<&mut Vec<ObjectId>> = match &mut answer {
            ChoiceResponse::SubmitObjectSelection { objects } => vec![objects],
            ChoiceResponse::SubmitOrdering {
                top,
                bottom,
                graveyard,
            } => vec![top, bottom, graveyard],
            _ => return None,
        };
        for object in lists.into_iter().flatten() {
            let Some(pick) = self.0.get(object) else {
                continue;
            };
            let rest: Vec<ObjectId> = pool
                .iter()
                .filter(|(id, c)| {
                    c.zone == pick.zone
                        && match &pick.alike {
                            Some(alike) => alike.contains(id),
                            None => !elsewhere(id, c),
                        }
                })
                .map(|(&id, _)| id)
                .collect();
            let index = prng.next_bounded(rest.len() as u64)?;
            *object = *rest.get(usize::try_from(index).ok()?)?;
            pool.remove(object);
        }
        Some(answer)
    }
}

/// The run after each of `answers` that it accepts: the cards that it showed one of `subjects`.
fn shows_after<'a>(
    mut run: Chunk,
    tap: &Tap,
    answers: impl Iterator<Item = &'a ChoiceResponse>,
    subjects: &BTreeSet<PlayerId>,
) -> Vec<Vec<CardId>> {
    let mut out = Vec::new();
    for answer in answers {
        let Some(id) = run.pending().map(|r| r.request_id) else {
            break;
        };
        if run.submit(id, answer.clone()).is_err() {
            break;
        }
        let Some(world) = run.pending().zip(read_tap(tap)) else {
            break;
        };
        out.push(shows(&world.1, world.0, subjects));
    }
    out
}

/// The cards that the run so far showed one of `subjects`, in order, repetitions included.
fn shows(world: &World, r: &PendingChoiceRequest, subjects: &BTreeSet<PlayerId>) -> Vec<CardId> {
    let now = world.unfinished(r).map(|now| now.knowledge);
    now.as_ref()
        .unwrap_or(&world.play.knowledge)
        .shown_to(subjects)
}

/// Per object of `there`, the candidates that `answer` could have picked in its place without a
/// difference in what the viewer was shown since, itself included (REQ-API-004, CR 701.20a).
/// Found by carrying out each of these picks from `run`, which asks the question now, with the
/// answers `later`. Empty if nothing was shown since. A pick that can't be followed to the end is
/// compared as far as it goes.
fn alike(
    run: &Chunk,
    tap: &Tap,
    answer: &ChoiceResponse,
    later: &[ChoiceResponse],
    there: &[ObjectId],
    subjects: &BTreeSet<PlayerId>,
) -> BTreeMap<ObjectId, BTreeSet<ObjectId>> {
    let mut out = BTreeMap::new();
    let (Some(r), ChoiceResponse::SubmitObjectSelection { objects }) = (run.pending(), answer)
    else {
        return out;
    };
    let Some(before) = read_tap(tap).map(|w| shows(&w, r, subjects)) else {
        return out;
    };
    let follow = |answer: &ChoiceResponse| {
        let answers = std::iter::once(answer).chain(later);
        shows_after(run.snapshot(), tap, answers, subjects)
    };
    let real = follow(answer);
    if real.last().is_none_or(|last| *last == before) {
        return out;
    }
    for &id in there {
        let same = offered(r).into_iter().filter(|other| {
            if objects.contains(other) {
                return other == &id;
            }
            let swap = |&o: &ObjectId| if o == id { *other } else { o };
            let objects = objects.iter().map(swap).collect();
            let seen = follow(&ChoiceResponse::SubmitObjectSelection { objects });
            let index = seen.len().checked_sub(1);
            index.is_some_and(|i| seen.get(i) == real.get(i))
        });
        out.insert(id, same.collect());
    }
    // Two picks that could both have been others could also have been each other.
    let free = |set: &BTreeSet<ObjectId>| set.len() > 1;
    let all: BTreeSet<ObjectId> = out
        .values()
        .filter(|s| free(s))
        .flatten()
        .copied()
        .collect();
    for (id, set) in &mut out {
        if free(set) {
            set.extend(
                there
                    .iter()
                    .filter(|other| *other != id && all.contains(other)),
            );
        }
    }
    out
}

/// The objects that `answer` picks or orders.
fn picked(answer: &ChoiceResponse) -> Vec<ObjectId> {
    match answer {
        ChoiceResponse::SubmitObjectSelection { objects } => objects.clone(),
        ChoiceResponse::SubmitOrdering {
            top,
            bottom,
            graveyard,
        } => [top, bottom, graveyard]
            .into_iter()
            .flatten()
            .copied()
            .collect(),
        _ => vec![],
    }
}

/// Re-derives the unfinished action in the sampled world: from `anchor`, the sampled copy of
/// `source`, to the question at which `answers` leave `source`. A priority declaration has to
/// occur on its new menu. Other private selections of another seat are regenerated from the
/// sampled request. Returns the run and the world it recorded.
fn sampled_prefix(
    anchor: &mut World,
    source: &World,
    viewer: PlayerId,
    answers: &[ChoiceResponse],
    shown: &Shown,
) -> Result<(Chunk, World), ApiError> {
    let invalid = || ApiError::IllegalResponse("sample cannot resume this action".into());
    let tap = Arc::new(Mutex::new(None));
    let open = |world: &World, answers: &[ChoiceResponse], tap: &Tap| {
        ChoiceSession::replay(world.clone(), procedure(Arc::clone(tap)), answers)
            .map_err(|_| invalid())
    };
    let true_tap = Arc::new(Mutex::new(None));
    // Only this run records what it shows.
    let mut watched = source.clone();
    watched.play.knowledge.record_shows();
    for world in watched.play.checkpoints.values_mut() {
        Arc::make_mut(world).play.knowledge.record_shows();
    }
    let mut original = open(&watched, &[], &true_tap)?;
    let mut probe = open(anchor, &[], &tap)?;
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
    for (index, input) in answers.iter().map(Some).chain([None]).enumerate() {
        let asked = original.pending().ok_or_else(invalid)?.clone();
        let secret = input
            .zip(read_tap(&true_tap))
            .map(|(input, world)| {
                let later = answers.get(index + 1..).unwrap_or_default();
                Secret::of(&world, &asked, input, viewer, shown, |there| {
                    alike(&original, &true_tap, input, later, there, &subjects)
                })
            })
            .unwrap_or_default();
        if let Some(input) = input {
            original
                .submit(asked.request_id, input.clone())
                .map_err(|_| invalid())?;
        }
        let pass = matches!(input, Some(ChoiceResponse::PassPriority));
        // Pass every window that only the sample has.
        while let Some(id) = probe
            .pending()
            .filter(|r| window(r) && !(window(&asked) && (pass || r.chooser == asked.chooser)))
            .map(|r| r.request_id)
        {
            probe = shift(anchor, probe, id.get(), true)?;
            probe
                .submit(id, ChoiceResponse::PassPriority)
                .map_err(|_| invalid())?;
        }
        let Some(input) = input else { break };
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
        } else if private(r, &subjects) {
            if shown.brought_out(anchor, input) && r.validate(input).is_ok() {
                input.clone()
            } else {
                r.default_on_timeout.clone()
            }
        } else if secret.0.is_empty() {
            input.clone()
        } else {
            let world = read_tap(&tap).ok_or_else(invalid)?;
            let answer = secret.sample(&world, r, input, viewer, shown);
            answer
                .filter(|a| r.validate(a).is_ok())
                .ok_or_else(invalid)?
        };
        probe.submit(r.request_id, answer).map_err(|_| invalid())?;
    }
    let world = read_tap(&tap).ok_or_else(invalid)?;
    Ok((probe, world))
}

/// The action that a shortened shortcut takes from the player with priority (CR 733.2c), if the
/// viewer knows that it applies. For the menu of another player it applies only if the action is
/// on the menu, which can depend on hidden cards (REQ-API-004). Passing always is.
fn known_exclusion(session: &Session, viewer: PlayerId) -> Option<&ChoiceResponse> {
    let chooser = session.chunk.as_ref()?.pending()?.chooser;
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
            let cards: Vec<CardId> = world
                .zones
                .contents(crate::zones::ZoneId::Library(player))
                .into_iter()
                .filter_map(|id| world.zones.object(id).map(|o| o.card))
                .filter(&sampled)
                .collect();
            let count = cards.iter().filter(|c| excluded.remove(c)).count();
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
fn root_key(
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
    world.state_hash().encode_canonical(&mut bytes);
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
