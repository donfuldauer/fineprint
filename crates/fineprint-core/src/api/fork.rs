// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! State-rooted AI search (REQ-API-004). Never clone a parent session into a search.
use super::*;
use crate::fork::{ForkComponents, ForkContext, ForkRequest, UnknownCardPrior, fork_components};
use crate::txn::Transactional;
use fineprint_base::encode::CanonicalEncode;
use fineprint_base::hash::sha256;

/// Options of `forkMatch`. Default is a plain copy, with no resampling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForkOptions {
    /// Sample the unknown cards and library positions of this viewer.
    pub determinize_for: Option<PlayerId>,
    /// The salt used to derive the search PRNG. Defaults to zero.
    pub fork_salt: Option<u64>,
    /// Host estimates for opponents in closed-list formats.
    pub unknown_card_prior: UnknownCardPrior,
}

/// Immutable, engine-local save point. Only resampled state enters the root store.
pub(super) struct Root {
    pub(super) key: String,
    pub(super) version: u64,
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
        let live = &parent.live;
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
            prior: opts.unknown_card_prior,
            ..ForkContext::default()
        };
        // Count physical main-deck cards, never sideboards or tokens. This also
        // works for a search of a search whose origin has no submitted decks.
        for id in live.zones.all_object_ids() {
            let Some(o) = live.zones.object(id) else {
                continue;
            };
            if (!context.deck_lists_open && o.owner != viewer)
                || live.events.markers().is_token(o.card)
            {
                continue;
            }
            if let Some(def) = live.defs.get(&o.card) {
                *context
                    .deck_lists
                    .entry(o.owner)
                    .or_default()
                    .entry(def.card_def_id.clone())
                    .or_default() += 1;
                context.catalog.insert(def.card_def_id.clone(), def.clone());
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
        let request = ForkRequest {
            determinize_for: Some(viewer),
            fork_salt: opts.fork_salt.unwrap_or_default(),
        };
        let sampled = fork_components(&parts, &request, &context)
            .map_err(|e| ApiError::IllegalResponse(e.to_string()))?;
        let mut world = live.clone();
        world.game = sampled.game;
        world.zones = sampled.zones;
        world.ids = sampled.ids;
        world.lki = sampled.lki;
        world.play.knowledge = sampled.knowledge;
        world.defs = Arc::new(sampled.defs);
        world.play.domain.clear();
        world.play.checkpoints.clear();
        world.play.resume = None;
        world.play.spawn = None;
        if world.scheduler.is_some() {
            world.play.suspended = parent
                .chunk
                .as_ref()
                .and_then(Chunk::pending)
                .map(|r| r.choice_type);
        }
        let mut cards = world
            .defs
            .values()
            .map(|d| (d.card_def_id.clone(), d.clone()))
            .collect();
        World::include_tokens(&mut cards, &self.cards);
        world.catalog = Arc::new(cards);
        let sandboxed = parent.sandbox.sandboxed();
        let version = parent.state_version();
        let key = root_key(&world, parent)?;
        let root = Arc::new(Root {
            key: key.clone(),
            version,
            sandboxed,
            shortcut: parent.shortcut.clone(),
            excluded: parent.excluded.clone(),
            world,
        });
        let child = root.open(root.origin())?;
        let child_id = self.insert(child)?;
        self.roots.insert(key, root);
        Ok(child_id)
    }
}

/// A local save key, separate from the network state hash. Include private
/// sampled assignments and the continuation, even if the board has not moved.
fn root_key(world: &World, parent: &Session) -> Result<String, ApiError> {
    let mut bytes = Vec::new();
    parent.state_version().encode_canonical(&mut bytes);
    parent.sandbox.sandboxed().encode_canonical(&mut bytes);
    // Only the shared shortcut proposal is public. Never hash a private priority menu.
    if parent.shortcut.is_some()
        && let Some(proposal) = parent.pending()
    {
        proposal.digest().encode_canonical(&mut bytes);
    }
    parent.excluded.encode_canonical(&mut bytes);
    world.state_hash().encode_canonical(&mut bytes);
    world.lki.encode_canonical(&mut bytes);
    world.memories.encode_canonical(&mut bytes);
    world.starting_player.encode_canonical(&mut bytes);
    world.play.opening.encode_canonical(&mut bytes);
    world.play.suspended.encode_canonical(&mut bytes);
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
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::zones::ZoneId;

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
        assert!(e.fork_match(id, missing.clone()).is_err());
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
}
