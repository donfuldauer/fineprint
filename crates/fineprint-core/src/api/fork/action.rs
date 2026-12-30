// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork inside an open action (REQ-API-004, REQ-CORE-004).
//!
//! The sample is taken of the game before the action, and the action is carried out in it again.
//! What the player learned during the action is dealt into that sample. The secret choices of
//! others are made by the sample: of the match it takes only what its player saw of them.

use super::*;
use crate::api::host::Deals;
use crate::api::host::veil::Veil;
use crate::choice::ChoicePayload;
use crate::rename::Rename;
use crate::zones::{ObjectRecord, ZoneId, ZoneKind};
use fineprint_base::prng::Pcg64Dxsm;

/// The cards that somebody identifies in one world, with the object each of them is.
type Seen = BTreeMap<CardId, ObjectRecord>;

/// The open action of a match, as the player of a fork saw it.
pub(super) struct Action {
    /// The game before the action: the real one.
    pub(super) start: World,
    /// The answers of the action: those given before each sandbox edit that interrupted it, in the
    /// order of the edits, then those given since.
    pub(super) answers: Vec<ChoiceResponse>,
    pub(super) shown: Shown,
    /// Per answer of the action, what the player knows of it if it was a secret pick or order.
    pub(super) picks: Vec<Option<Pick>>,
    /// The objects that the player named or was offered.
    pub(super) named: BTreeSet<ObjectId>,
    pub(super) deals: Deals,
    /// Everything that the viewer identified in the game before the action or since.
    pub(super) learned: Assignments,
}

/// What a viewer knows of a secret choice of cards.
#[derive(Clone, Debug, Default)]
pub(super) struct Pick {
    /// Picked cards that the viewer has seen since, where the pick had put them.
    seen: BTreeSet<ObjectId>,
    /// Cards that the viewer has seen since, still where they were: they weren't moved.
    stayed: BTreeSet<ObjectId>,
    /// The other candidates that are no library or hand cards: everybody knows they weren't picked.
    passed: BTreeSet<ObjectId>,
    /// Whether picked cards left their zone. Everybody sees the sizes of the zones.
    moved: bool,
    /// The library index at which the viewer has seen a card after a secret order that put none
    /// on the bottom. The sample deals these cards there from the start.
    places: BTreeMap<ObjectId, usize>,
}

crate::rename::rename_ids!(Pick { seen, stayed, passed, places } keep { moved });

/// The cards that go to the bottom of a library are chosen first, then each group is ordered.
const ARRANGES: &str = "CR 401.4";

/// One question of the action.
struct Moment {
    /// Every card in a zone.
    cards: Seen,
    /// Those that the viewer identifies.
    seen: Seen,
    /// Those that a search offers to the viewer. A search doesn't tell their order.
    searched: BTreeSet<CardId>,
    /// The index of every library card.
    places: BTreeMap<ObjectId, usize>,
    /// How often the viewer was shown each card.
    shown: BTreeMap<CardId, u64>,
}

impl Moment {
    fn of(world: &World, request: Option<&PendingChoiceRequest>, viewer: PlayerId) -> Moment {
        let now = request.and_then(|r| world.unfinished(r));
        let (zones, permanents, knowledge) = now.as_ref().map_or(
            (&world.zones, &world.permanents, &world.play.knowledge),
            |now| (&now.zones, &now.permanents, &now.knowledge),
        );
        let cards = residences_in(zones, permanents);
        let subjects = world.play.control.viewing_players(viewer);
        let partner = crate::format::paired::partner(&world.game, viewer);
        let offered = request
            .filter(|r| subjects.contains(&r.chooser) && SEARCHES.contains(&r.reason.cr.as_str()))
            .map(offered)
            .unwrap_or_default();
        let seen = cards
            .iter()
            .filter(|&(&card, &record)| {
                offered.contains(&record.id)
                    || partner.is_some_and(|p| record.zone == ZoneId::Hand(p))
                    || identifies_card(knowledge, permanents, record, card, &subjects)
            })
            .map(|(&card, &record)| (card, record))
            .collect();
        let libraries = zones.players().into_iter().map(ZoneId::Library);
        let searched = cards.iter().filter(|(_, r)| offered.contains(&r.id));
        let searched = searched.map(|(&card, _)| card).collect();
        let places = libraries
            .flat_map(|zone| zones.contents(zone).into_iter().enumerate())
            .map(|(at, id)| (id, at))
            .collect();
        let shown = cards
            .keys()
            .map(|&card| (card, knowledge.showings(&subjects, card)))
            .collect();
        Moment {
            cards,
            seen,
            searched,
            places,
            shown,
        }
    }
}

/// How often the game was restarted at the question `request` of `world`.
fn restarts(world: &World, request: Option<&PendingChoiceRequest>) -> u64 {
    let now = request.and_then(|r| world.unfinished(r));
    now.map_or(world.play.restarts, |now| now.restarts)
}

impl Action {
    /// The open action of `chunk`, whose recorded world is `live`. `None` if there is none that a
    /// sample could carry out again from an ordinary decision: then the sample is taken of `live`.
    pub(super) fn of(
        live: &World,
        chunk: Option<&Chunk>,
        viewer: PlayerId,
    ) -> Result<Option<Action>, ApiError> {
        let Some(chunk) = chunk.filter(|_| !resumes(live, chunk)) else {
            return Ok(None);
        };
        if unfinished_deal(live) {
            return Ok(None);
        }
        let (start, index) = before_action(chunk)?;
        if unfinished_deal(&start) {
            return Ok(None);
        }
        let since = chunk.answers().get(index..).unwrap_or_default();
        let subjects = start.play.control.viewing_players(viewer);
        let mut source = start.clone();
        let edits = std::mem::take(&mut source.play.interventions);
        let mut moments = Vec::new();
        let mut asked = Vec::new();
        let mut deals = Hands::default();
        let mut all = Vec::new();
        let last = edits.len();
        let parts = edits.iter().map(|edit| &edit.answers[..]).chain([since]);
        for (at, part) in parts.enumerate() {
            source.play.interventions = edits.get(..at).unwrap_or_default().to_vec();
            if part.is_empty() && at < last {
                continue;
            }
            let tap: Tap = Arc::new(Mutex::new(None));
            let mut run = ChoiceSession::start(source.clone(), procedure(Arc::clone(&tap)))
                .map_err(internal)?;
            for answer in part {
                let Some((request, world)) = run.pending().cloned().zip(read_tap(&tap)) else {
                    break;
                };
                deals.look(&world, &request, viewer, start.play.restarts);
                let same = restarts(&world, Some(&request)) == start.play.restarts;
                moments.push(same.then(|| Moment::of(&world, Some(&request), viewer)));
                let id = request.request_id;
                asked.push(request);
                all.push(answer.clone());
                run.submit(id, answer.clone()).map_err(internal)?;
            }
        }
        let answers = &all[..];
        let pending = chunk.pending();
        if let Some(request) = pending {
            deals.look(live, request, viewer, start.play.restarts);
        }
        let same = restarts(live, pending) == start.play.restarts;
        moments.push(same.then(|| Moment::of(live, pending, viewer)));

        let mut picks = Vec::new();
        let (mut named, mut placed) = (BTreeSet::new(), BTreeSet::new());
        for (at, (request, answer)) in asked.iter().zip(answers).enumerate() {
            let pick = Pick::of(at, request, answer, &moments, &subjects);
            if subjects.contains(&request.chooser) {
                if !SEARCHES.contains(&request.reason.cr.as_str()) {
                    placed.extend(offered(request));
                }
                named.extend(mentioned(answer));
            }
            picks.push(pick);
        }
        if let Some(request) = pending.filter(|r| subjects.contains(&r.chooser)) {
            named.extend(offered(request));
            if !SEARCHES.contains(&request.reason.cr.as_str()) {
                placed.extend(offered(request));
            }
        }
        let mut shown = Shown::between(&start, live, pending, &moments, viewer);
        shown.placed = placed;
        let places = shown.settle(&start, &moments, &asked, answers, &picks);
        for pick in picks.iter_mut().flatten() {
            pick.places.clone_from(&places);
        }
        let mut learned = shown.definitions();
        for card in Moment::of(&start, None, viewer).seen.into_keys() {
            if let Some(def) = start.printed_card(card) {
                learned.insert(card, def.clone());
            }
        }
        Ok(Some(Action {
            start,
            answers: all,
            shown,
            picks,
            named,
            deals: deals.dealt,
            learned,
        }))
    }

    /// Carries the action out in `sampled`, the sample of its start. The cards `inside` are in a
    /// child game that the action began, as the viewer knows, so no secret pick took them away.
    pub(super) fn carry_out(
        &self,
        chunk: &Chunk,
        live: &World,
        mut sampled: World,
        viewer: PlayerId,
        inside: &Assignments,
        (shown, mut veil): (&Shown, Veil),
    ) -> Result<(World, Vec<ChoiceResponse>), ApiError> {
        let inside: Vec<ObjectId> = inside
            .keys()
            .filter_map(|&card| self.start.zones.object_of_card(card))
            .collect();
        let mut picks = self.picks.clone();
        for pick in picks.iter_mut().flatten() {
            pick.stayed.extend(&inside);
            pick.rename(&mut veil);
        }
        sampled.play.deals = self.deals.clone();
        let asked = chunk
            .pending()
            .map(|r| (r.chooser, r.choice_type, ordinary(live, r)));
        let mut renamed = self.answers.clone();
        renamed.rename(&mut veil);
        // The edits that interrupted the action were made at the same questions of the sample.
        let mut source = self.start.clone();
        // The match has its own names in them, and the sample the new ones.
        let originals = std::mem::take(&mut source.play.interventions);
        let edits = std::mem::take(&mut sampled.play.interventions);
        let mut from = 0;
        for (original, mut edit) in originals.into_iter().zip(edits) {
            let to = from + edit.answers.len();
            if !edit.answers.is_empty() {
                let part = |all: &[ChoiceResponse]| all.get(from..to).unwrap_or_default().to_vec();
                let run = Rerun {
                    source: &source,
                    viewer,
                    answers: &edit.answers,
                    renamed: &part(&renamed),
                    shown,
                    picks: picks.get(from..to).unwrap_or_default(),
                };
                let prefix = sampled_prefix(&mut sampled, &run)?;
                edit.answers = prefix.chunk.answers().to_vec();
                edit.given = prefix.decided;
            }
            from = to;
            source.play.interventions.push(original);
            sampled.play.interventions.push(edit);
        }
        let run = Rerun {
            source: &source,
            viewer,
            answers: self.answers.get(from..).unwrap_or_default(),
            renamed: renamed.get(from..).unwrap_or_default(),
            shown,
            picks: picks.get(from..).unwrap_or_default(),
        };
        run.until(sampled, chunk.pending(), asked)
    }
}

/// The opening hands that the viewer has seen in a game restarted by the action.
#[derive(Default)]
struct Hands {
    dealt: Deals,
    last: BTreeMap<PlayerId, BTreeSet<ObjectId>>,
}

impl Hands {
    /// Notes each hand that was dealt since the last question. A hand that shares no object with
    /// the last one is new (CR 103.5, 400.7), and its objects ascend in the order of the draws.
    fn look(
        &mut self,
        world: &World,
        request: &PendingChoiceRequest,
        viewer: PlayerId,
        before: u64,
    ) {
        let Some(now) = world.unfinished(request).filter(|u| u.restarts != before) else {
            return;
        };
        // The new game has no control effects yet; partners share their hands as before.
        let viewers = [
            Some(viewer),
            crate::format::paired::partner(&world.game, viewer),
        ];
        for player in viewers.into_iter().flatten() {
            let mut hand = now.zones.contents(ZoneId::Hand(player));
            hand.sort_unstable();
            let ids: BTreeSet<_> = hand.iter().copied().collect();
            let last = self.last.get(&player);
            if hand.is_empty() || last.is_some_and(|last| !last.is_disjoint(&ids)) {
                continue;
            }
            let name = |id| {
                let card = now.zones.object(id)?.card;
                Some(now.defs.get(&card)?.card_def_id.clone())
            };
            let hands = self.dealt.hands.entry(player).or_default();
            hands.push_back(hand.into_iter().filter_map(name).collect());
            self.last.insert(player, ids);
        }
    }
}

impl Pick {
    /// What a viewer who sees what `subjects` see knows of `answer`, given at question `at`.
    /// `None` if the answer isn't a secret choice of library or hand cards of another player.
    fn of(
        at: usize,
        request: &PendingChoiceRequest,
        answer: &ChoiceResponse,
        moments: &[Option<Moment>],
        subjects: &BTreeSet<PlayerId>,
    ) -> Option<Pick> {
        if subjects.contains(&request.chooser)
            || request.reveal_to.iter().any(|p| subjects.contains(p))
        {
            return None;
        }
        let candidates = match &request.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => candidates,
            ChoicePayload::OrderCards { cards, .. } => cards,
            _ => return None,
        };
        let picked: Vec<ObjectId> = match answer {
            ChoiceResponse::SubmitObjectSelection { objects } => objects.clone(),
            ChoiceResponse::SubmitOrdering { .. } => candidates.clone(),
            _ => return None,
        };
        let then = moments.get(at)?.as_ref()?;
        let concealed =
            |r: &ObjectRecord| matches!(r.zone.kind(), ZoneKind::Library | ZoneKind::Hand);
        let place: BTreeMap<ObjectId, (CardId, ObjectRecord)> = then
            .cards
            .iter()
            .filter(|(_, r)| concealed(r))
            .map(|(&card, &r)| (r.id, (card, r)))
            .collect();
        if !candidates.iter().any(|id| place.contains_key(id)) {
            return None;
        }
        let mut pick = Pick::default();
        let later = || moments.iter().skip(at + 1).flatten();
        for &id in candidates {
            let Some(&(card, _)) = place.get(&id) else {
                let open = if picked.contains(&id) {
                    &mut pick.seen
                } else {
                    &mut pick.passed
                };
                open.insert(id);
                continue;
            };
            // A library card keeps its object when it is put elsewhere in the library. If the
            // viewer is shown the card after that, they see where it is.
            let arranged = request.reason.cr == ARRANGES
                || matches!(answer, ChoiceResponse::SubmitOrdering { .. });
            let shown = later().any(|m| m.shown.get(&card) > then.shown.get(&card));
            if arranged && shown && picked.contains(&id) {
                pick.seen.insert(id);
                continue;
            }
            let seen = later().filter_map(|m| m.seen.get(&card));
            for r in seen {
                if r.id == id {
                    pick.stayed.insert(id);
                } else if picked.contains(&id) {
                    pick.seen.insert(id);
                }
            }
        }
        // Some of the picked cards can stay at first, for example until the next player has picked.
        pick.moved = later().any(|m| {
            let mut cards = picked.iter().filter_map(|id| Some((id, place.get(id)?.0)));
            cards.any(|(id, card)| m.cards.get(&card).map(|r| r.id) != Some(*id))
        });
        if let Some(next) = moments.get(at + 1).and_then(Option::as_ref) {
            // Did a reveal show the viewer just these cards, where they are?
            let new: BTreeSet<ObjectId> = place
                .iter()
                .filter(|&(&id, (card, _))| {
                    let still = next.seen.get(card).is_some_and(|r| r.id == id);
                    still && next.shown.get(card) > then.shown.get(card)
                })
                .map(|(&id, _)| id)
                .collect();
            if !new.is_empty() && new == picked.iter().copied().collect() {
                pick.stayed.retain(|id| !new.contains(id));
                pick.seen = new;
            }
        }
        Some(pick)
    }

    /// The same choice at the question `r` of the sample. `answer` is the real one: of it, only
    /// its size and the cards that the viewer has seen are used.
    fn again(
        &self,
        r: &PendingChoiceRequest,
        answer: &ChoiceResponse,
        prng: &mut Pcg64Dxsm,
    ) -> ChoiceResponse {
        let made = match (&r.payload, answer) {
            (
                ChoicePayload::SelectObjectsFromZone { candidates },
                ChoiceResponse::SubmitObjectSelection { objects },
            ) => self.select(r, candidates, objects, prng),
            (
                ChoicePayload::OrderCards { cards, .. },
                ChoiceResponse::SubmitOrdering {
                    top,
                    bottom,
                    graveyard,
                },
            ) => Some(self.order(cards, [top, bottom, graveyard], prng)),
            _ => None,
        };
        made.filter(|answer| r.validate(answer).is_ok())
            .unwrap_or_else(|| r.default_on_timeout.clone())
    }

    fn select(
        &self,
        r: &PendingChoiceRequest,
        candidates: &[ObjectId],
        objects: &[ObjectId],
        prng: &mut Pcg64Dxsm,
    ) -> Option<ChoiceResponse> {
        // Nobody else sees the size of a hidden choice that moved nothing.
        let open = !r.hidden || self.moved || !self.seen.is_empty();
        if !open {
            return None;
        }
        let real = objects.iter().copied();
        let mut chosen: Vec<ObjectId> = real
            .filter(|id| self.seen.contains(id) && candidates.contains(id))
            .collect();
        let rest = candidates
            .iter()
            .copied()
            .filter(|id| !chosen.contains(id) && !self.passed.contains(id));
        let (mut last, mut free): (Vec<_>, Vec<_>) =
            rest.partition(|id| self.moved && self.stayed.contains(id));
        prng.shuffle(&mut free);
        prng.shuffle(&mut last);
        let missing = objects.len().saturating_sub(chosen.len());
        chosen.extend(free.into_iter().chain(last).take(missing));
        Some(ChoiceResponse::SubmitObjectSelection { objects: chosen })
    }

    /// How many cards go where is public (CR 701.22); which ones is not. The cards whose
    /// place the viewer has seen get it.
    fn order(
        &self,
        cards: &[ObjectId],
        [top, bottom, graveyard]: [&Vec<ObjectId>; 3],
        prng: &mut Pcg64Dxsm,
    ) -> ChoiceResponse {
        let mut left = cards.to_vec();
        let mut take = |real: &[ObjectId]| {
            let mut out: Vec<ObjectId> = real
                .iter()
                .copied()
                .filter(|id| self.seen.contains(id) && left.contains(id))
                .collect();
            left.retain(|id| !out.contains(id));
            let mut free: Vec<ObjectId> = left
                .iter()
                .copied()
                .filter(|id| !self.stayed.contains(id) && !self.seen.contains(id))
                .collect();
            prng.shuffle(&mut free);
            free.extend(left.iter().copied().filter(|id| self.stayed.contains(id)));
            out.extend(free.into_iter().take(real.len().saturating_sub(out.len())));
            left.retain(|id| !out.contains(id));
            out
        };
        let graveyard = take(graveyard);
        let bottom = take(bottom);
        let mut top = take(top);
        if !self.places.is_empty() {
            let place = |id: &ObjectId| self.places.get(id).copied().unwrap_or(usize::MAX);
            top.sort_by_key(place);
        }
        ChoiceResponse::SubmitOrdering {
            top,
            bottom,
            graveyard,
        }
    }
}

impl Shown {
    /// What the viewer has learned from `start` on, up to the question `pending` of `live`.
    fn between(
        start: &World,
        live: &World,
        pending: Option<&PendingChoiceRequest>,
        moments: &[Option<Moment>],
        viewer: PlayerId,
    ) -> Shown {
        let mut shown = Shown {
            recorded: pending.is_none_or(|r| live.unfinished(r).is_none()),
            ..Shown::default()
        };
        let first = Moment::of(start, None, viewer);
        let supplementary: BTreeSet<CardId> = start
            .play
            .variants
            .decks
            .values()
            .flatten()
            .copied()
            .collect();
        let last = moments.len().saturating_sub(1);
        for (at, moment) in moments.iter().enumerate() {
            for (&card, record) in moment.iter().flat_map(|m| &m.seen) {
                if !first.cards.contains_key(&card) {
                    if supplementary.contains(&card) {
                        shown.decks.insert(card);
                    }
                    continue;
                }
                if first.seen.contains_key(&card) {
                    continue;
                }
                let Some(def) = start.printed_card(card) else {
                    continue;
                };
                shown.earlier.insert(card, def.clone());
                if at == last {
                    shown.cards.insert(card, (def.clone(), record.zone));
                }
            }
        }
        shown
    }

    /// Decides where in the libraries of the start the shown cards were, as far as the viewer can
    /// tell. A card that another player found in secret can have been anywhere. If another player
    /// put library cards in a secret order, the viewer knows only where they are now.
    fn settle(
        &mut self,
        start: &World,
        moments: &[Option<Moment>],
        asked: &[PendingChoiceRequest],
        answers: &[ChoiceResponse],
        picks: &[Option<Pick>],
    ) -> BTreeMap<ObjectId, usize> {
        let mut places = BTreeMap::new();
        let mut ordered = None;
        let mut only_top = true;
        let mut seen = BTreeSet::new();
        for moment in moments.iter().flatten() {
            let new = moment.searched.iter().filter(|card| !seen.contains(*card));
            self.anywhere.extend(new);
            seen.extend(moment.seen.keys().copied());
        }
        for (at, ((request, answer), pick)) in asked.iter().zip(answers).zip(picks).enumerate() {
            if pick.is_none() {
                continue;
            }
            if let ChoiceResponse::SubmitOrdering {
                bottom, graveyard, ..
            } = answer
            {
                ordered = moments.get(at).and_then(Option::as_ref);
                only_top &= bottom.is_empty() && graveyard.is_empty();
            }
            let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                continue;
            };
            if !SEARCHES.contains(&request.reason.cr.as_str()) {
                continue;
            }
            let Some(then) = moments.get(at).and_then(Option::as_ref) else {
                continue;
            };
            for (&card, _) in then.cards.iter().filter(|(_, r)| objects.contains(&r.id)) {
                let before = moments.iter().take(at + 1).flatten();
                if before.into_iter().all(|m| !m.seen.contains_key(&card)) {
                    self.anywhere.insert(card);
                }
            }
        }
        let Some((then, now)) = ordered.zip(moments.last().and_then(Option::as_ref)) else {
            return places;
        };
        if !only_top {
            return places;
        }
        for owner in start.zones.players() {
            let zone = ZoneId::Library(owner);
            let size = now.cards.values().filter(|r| r.zone == zone).count();
            if size != start.zones.len(zone) {
                continue;
            }
            for (&card, record) in now.seen.iter().filter(|(_, r)| r.zone == zone) {
                // Only a look after that shows the order.
                if now.shown.get(&card) > then.shown.get(&card)
                    && let Some(at) = now.places.get(&record.id)
                {
                    self.indices.insert(card, *at);
                    places.insert(record.id, *at);
                }
            }
        }
        places
    }
}

/// The unfinished action, given again in a sample.
pub(super) struct Rerun<'a> {
    pub(super) source: &'a World,
    pub(super) viewer: PlayerId,
    pub(super) answers: &'a [ChoiceResponse],
    /// The same with the names of the sample.
    pub(super) renamed: &'a [ChoiceResponse],
    pub(super) shown: &'a Shown,
    pub(super) picks: &'a [Option<Pick>],
}

impl Rerun<'_> {
    /// Runs `anchor`, the sampled start, up to the question `pending`, of the kind `asked`. A
    /// random result of the action that the viewer saw should come out again. If it never does,
    /// the last sample that asks the same question is used.
    pub(super) fn until(
        &self,
        mut anchor: World,
        pending: Option<&PendingChoiceRequest>,
        asked: Option<(PlayerId, ChoiceType, bool)>,
    ) -> Result<(World, Vec<ChoiceResponse>), ApiError> {
        let subjects = self.source.play.control.viewing_players(self.viewer);
        let hidden = |r: &PendingChoiceRequest| hidden_window(r, &subjects);
        let secret = pending.is_some_and(hidden);
        let mut last = Err(ApiError::IllegalResponse(
            "sample cannot resume this action".into(),
        ));
        for _ in 0..SHOWN_ATTEMPTS {
            let mut start = anchor.clone();
            if let Ok(prefix) = sampled_prefix(&mut start, self) {
                let (probe, world) = (&prefix.chunk, &prefix.world);
                let reached = probe
                    .pending()
                    .map(|r| (r.chooser, r.choice_type, ordinary(world, r)));
                // The viewer can't notice that the sample has no such window. It goes on.
                let without = secret && !probe.pending().is_some_and(hidden);
                if without || reached == asked {
                    let same = without || self.shown.reached(world, probe.pending());
                    let answers = probe.answers().to_vec();
                    start.play.given = prefix.decided;
                    last = Ok((start, answers));
                    if same {
                        break;
                    }
                }
            }
            if self.shown.cards.is_empty() && !self.picks.iter().any(Option::is_some) {
                // Another draw is of no use.
                break;
            }
            anchor.game.prng_mut().next_u64();
        }
        last
    }

    /// The answer number `at` in the sample, where the question is `r`, if it was a secret pick.
    pub(super) fn picked(
        &self,
        at: usize,
        r: &PendingChoiceRequest,
        prng: &mut Pcg64Dxsm,
    ) -> Option<ChoiceResponse> {
        let pick = self.picks.get(at)?.as_ref()?;
        Some(pick.again(r, self.renamed.get(at)?, prng))
    }
}

/// The objects that `answer` names.
fn mentioned(answer: &ChoiceResponse) -> Vec<ObjectId> {
    use crate::choice::ChoiceTarget;
    let object = |target: &ChoiceTarget| match target {
        ChoiceTarget::Object(id) => Some(*id),
        _ => None,
    };
    match answer {
        ChoiceResponse::PlayLand { object, .. }
        | ChoiceResponse::InitiateCast { object, .. }
        | ChoiceResponse::Activate { object, .. }
        | ChoiceResponse::SpecialAction { object, .. } => vec![*object],
        ChoiceResponse::ConfigureCosts { harmonize, .. } => harmonize.iter().copied().collect(),
        ChoiceResponse::SelectTargets { targets } => {
            targets.iter().flatten().filter_map(object).collect()
        }
        ChoiceResponse::SubmitDivision { assignments } => {
            assignments.iter().filter_map(|(t, _)| object(t)).collect()
        }
        ChoiceResponse::PayCosts {
            methods,
            mana_abilities,
            ..
        } => {
            let paid = methods.iter().flat_map(|(_, ids)| ids).copied();
            paid.chain(mana_abilities.iter().map(|(id, _)| *id))
                .collect()
        }
        ChoiceResponse::SubmitObjectSelection { objects }
        | ChoiceResponse::SubmitSet { objects }
        | ChoiceResponse::SubmitPregame { objects }
        | ChoiceResponse::KeepHand { bottom: objects } => objects.clone(),
        ChoiceResponse::SubmitOrdering {
            top,
            bottom,
            graveyard,
        } => [top, bottom, graveyard]
            .into_iter()
            .flatten()
            .copied()
            .collect(),
        _ => Vec::new(),
    }
}
