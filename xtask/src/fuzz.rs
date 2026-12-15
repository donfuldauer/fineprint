// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TEST-001: synthetic random games with differential replay and redaction checks.
use super::{DECKS, Demo, LABELS, build, load};
use fineprint_bot::RandomLegal;
use fineprint_core::{
    api::{
        ApiError, CardDatabaseArtifact, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine,
        UNSUPPORTED, Viewer,
    },
    choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest},
    replay::ReplayLog,
    view::{EngineDomainEvent as Event, HandEntryView, OmniscientGameState, player_wire},
};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Default)]
struct Seen {
    bottom: BTreeMap<String, usize>,
    // Physical identities, only in the trusted harness. A mulligan can retain
    // set knowledge of cards seen earlier, without disclosing their order.
    hand: std::collections::BTreeSet<String>,
}

/// Only trusted synthetic inputs reach this harness. The demo pool has no reveal,
/// peek, control-another-player or public-hand effects.
fn audit(
    engine: &RulesEngine,
    id: MatchSessionId,
    seen: &Seen,
) -> Result<OmniscientGameState, String> {
    let all = engine.get_omniscient_state(id).map_err(err)?;
    let players = engine.players(id).map_err(err)?;
    for viewer in players
        .into_iter()
        .map(Viewer::Player)
        .chain([Viewer::Spectator])
    {
        let own = match viewer {
            Viewer::Player(p) => Some(player_wire(p)),
            Viewer::Spectator => None,
        };
        let v = engine.get_player_view(id, viewer).map_err(err)?;
        if v.viewer_id != own
            || v.state_hash != all.state_hash
            || v.state_version != all.state_version
        {
            return Err("view: inconsistent identity or checkpoint".into());
        }
        for (owner, cards) in &all.zones.hands {
            let hand = v.zones.hands.get(owner).ok_or("view: missing hand")?;
            let mine = own.as_ref() == Some(owner);
            if hand.len() != cards.len()
                || hand.iter().any(|x| match x {
                    HandEntryView::Visible(_) => !mine,
                    HandEntryView::Hidden(slot) => {
                        mine || !slot.hidden
                            || slot.card_def_id.is_some()
                            || slot.known_because.is_some()
                    }
                })
            {
                return Err(format!("hand leak: {owner} to {viewer:?}"));
            }
        }
        for (owner, cards) in &all.zones.libraries {
            let lib = v
                .zones
                .libraries
                .get(owner)
                .ok_or("view: missing library")?;
            // Kept hands put selected cards on the bottom. Only their owner
            // can know that suffix, even after repeated draws.
            let mine = own.as_ref() == Some(owner);
            let start = cards.len().saturating_sub(if mine {
                seen.bottom.get(owner).copied().unwrap_or_default()
            } else {
                0
            });
            let mut known = cards
                .iter()
                .filter(|c| mine && c.card_id.as_ref().is_some_and(|id| seen.hand.contains(id)))
                .filter_map(|c| c.card_def_id.as_ref())
                .collect::<Vec<_>>();
            if lib.count != cards.len() as u64
                || lib.known_contents.iter().any(|name| {
                    if let Some(i) = known.iter().position(|v| *v == name) {
                        known.swap_remove(i);
                        false
                    } else {
                        true
                    }
                })
                || lib.known_positions.as_ref().is_some_and(|p| {
                    !mine
                        || p.iter().any(|(&i, name)| {
                            i < start as u64
                                || cards.get(i as usize).and_then(|c| c.card_def_id.as_ref())
                                    != Some(name)
                        })
                })
            {
                return Err(format!("library leak: {owner} to {viewer:?}"));
            }
        }
        for event in engine.get_domain_events(id, viewer).map_err(err)? {
            match event {
                Event::EngineFault { kind, .. } => return Err(format!("fault {kind}: {viewer:?}")),
                Event::CardsDrawn {
                    player_id,
                    object_ids,
                    ..
                }
                | Event::LookedAtCards {
                    player_id,
                    object_ids,
                    ..
                } if !object_ids.is_empty() && own.as_ref() != Some(&player_id) => {
                    return Err(format!("private event leak: {viewer:?}"));
                }
                _ => {}
            }
        }
    }
    Ok(all)
}

fn err(e: impl std::fmt::Debug) -> String {
    format!("engine {e:?}")
}

fn action(q: &PendingChoiceRequest, response: ChoiceResponse) -> PlayerAction {
    PlayerAction::Respond {
        request_id: q.request_id,
        response,
    }
}

/// The chosen response is submitted on both live sessions, then audited at the
/// next checkpoint. Only alternative priority actions need a replay-backed fork.
/// Validator payloads instead describe components of proposals (e.g. attackers).
fn alternatives<'a>(
    actions: &'a [ChoiceResponse],
    can_pass: bool,
    chosen: &'a ChoiceResponse,
) -> impl Iterator<Item = &'a ChoiceResponse> {
    actions
        .iter()
        .chain(can_pass.then_some(&ChoiceResponse::PassPriority))
        .filter(move |r| *r != chosen)
}

fn check_log(demo: &Demo, log: &ReplayLog) -> Result<(), String> {
    let bytes = log.encode().map_err(err)?;
    let decoded = ReplayLog::decode(&bytes).map_err(err)?;
    let db = CardDatabaseArtifact::from_bytes(&demo.db)?;
    let loaded = load(&demo.db)?
        .load_replay_log(&decoded, db.cards(), None)
        .map_err(err)?;
    if !loaded.drift.is_empty()
        || loaded.applied_actions != log.actions.len()
        || loaded.state_hash.as_deref() != Some(log.final_state_hash())
    {
        return Err("replay drift: wrong final checkpoint".into());
    }
    Ok(())
}

struct Failure {
    detail: String,
    prefix: Option<Box<ReplayLog>>,
}

fn game(
    demo: &Demo,
    seed: u64,
    extra: fn(u64, usize) -> Result<(), String>,
) -> Result<(), Failure> {
    let mut engine = load(&demo.db).map_err(|detail| Failure {
        detail,
        prefix: None,
    })?;
    let mut config = demo.config.clone();
    // Rotate the six non-land slots; keep two copies of each mana source.
    // Ten cards bounds replay cost while still reaching combat and cleanup.
    config.format.deck.min_main = 10;
    for deck in &mut config.decks {
        let spells = &mut deck.main[2..];
        spells.rotate_left((seed % spells.len() as u64) as usize);
        deck.main.truncate(8);
        for (i, c) in deck.main.iter_mut().enumerate() {
            c.count = if i < 2 { 2 } else { 1 };
        }
    }
    let mut session = None;
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
            let mut mirror = load(&demo.db)?;
            let id = engine.create_match(config.clone(), seed).map_err(err)?;
            session = Some(id);
            let other = mirror.create_match(config, seed).map_err(err)?;
            let mut bot = RandomLegal::new(!seed);
            let mut known = Seen::default();
            for n in 0..=1024 {
                let all = audit(&engine, id, &known)?;
                if all.state_hash != mirror.get_omniscient_state(other).map_err(err)?.state_hash {
                    return Err(format!("checkpoint divergence: step {n}"));
                }
                extra(seed, n)?;
                let Some(q) = engine.get_pending_choice(id).map_err(err)? else {
                    if engine.game_over(id).map_err(err)?.is_none() {
                        return Err("stalled: no choice or result".into());
                    }
                    return check_log(demo, &engine.export_replay_log(id).map_err(err)?);
                };
                if mirror.get_pending_choice(other).map_err(err)?.as_ref() != Some(&q) {
                    return Err(format!("prompt divergence: step {n}"));
                }
                for card in all.zones.hands.into_values().flatten() {
                    if let Some(key) = card.card_id {
                        known.hand.insert(key);
                    }
                }

                for retry in 0..=64 {
                    let r = if retry == 64 {
                        q.default_on_timeout.clone()
                    } else {
                        bot.answer(&q)
                            .unwrap_or_else(|| q.default_on_timeout.clone())
                    };
                    if let ChoicePayload::PriorityAction {
                        can_pass, actions, ..
                    } = &q.payload
                    {
                        for alternative in alternatives(actions, *can_pass, &r) {
                            let copy = engine.fork_match(id, Default::default()).map_err(err)?;
                            engine
                                .submit_action(copy, q.chooser, action(&q, alternative.clone()))
                                .map_err(|e| format!("rejected offer {alternative:?}: {e:?}"))?;
                            audit(&engine, copy, &known)?;
                        }
                    }
                    let kept = match &r {
                        ChoiceResponse::KeepHand { bottom } => Some(bottom.len()),
                        _ => None,
                    };
                    let a = action(&q, r.clone());
                    let result = engine.submit_action(id, q.chooser, a.clone());
                    if result != mirror.submit_action(other, q.chooser, a) {
                        return Err(format!("step divergence: step {n}"));
                    }
                    match result {
                        Ok(_) => {
                            if let Some(count) = kept {
                                known.bottom.insert(player_wire(q.chooser), count);
                            }
                            break;
                        }
                        // A rejected concrete offer is a violation even if another response works.
                        Err(e) if matches!(q.payload, ChoicePayload::PriorityAction { .. }) => {
                            return Err(format!("rejected offer {r:?}: {e:?}"));
                        }
                        Err(ApiError::IllegalResponse(s))
                            if retry < 64 && !s.starts_with(UNSUPPORTED) =>
                        {
                            continue;
                        }
                        Err(e) => return Err(err(e)),
                    }
                }
            }
            Err("stalled: decision budget".into())
        }))
        .unwrap_or_else(|_| Err("panic: engine unwound".into()));
    // First violating checkpoint only. A rejected offer is not itself a
    // replay action; retain it in the diagnostic alongside the valid prefix.
    result.map_err(|detail| Failure {
        detail,
        prefix: session.and_then(|id| engine.export_replay_log(id).ok().map(Box::new)),
    })
}

/// Reduce the seed by clearing chunks, then individual set bits. Keep only
/// reproductions with the same invariant and no longer a failing prefix.
fn shrink(
    mut seed: u64,
    mut failure: Failure,
    mut replay: impl FnMut(u64) -> Result<(), Failure>,
) -> (u64, Failure) {
    for width in [64, 32, 16, 8, 4, 2, 1] {
        for start in (0..64).step_by(width) {
            let candidate = seed & !((u64::MAX >> (64 - width)) << start);
            if candidate == seed {
                continue;
            }
            if let Err(next) = replay(candidate)
                && next.detail.split(':').next() == failure.detail.split(':').next()
                && next.prefix.as_ref().map(|p| p.actions.len())
                    <= failure.prefix.as_ref().map(|p| p.actions.len())
            {
                seed = candidate;
                failure = next;
            }
        }
    }
    (seed, failure)
}

fn execute(args: &[String], extra: fn(u64, usize) -> Result<(), String>) -> Result<(), String> {
    let [start, count, dir] = args else {
        return Err("usage: cargo xtask fuzz <seed> <games> <output-dir>".into());
    };
    let start = start.parse::<u64>().map_err(err)?;
    let count = count.parse::<u64>().map_err(err)?;
    let last = count
        .checked_sub(1)
        .and_then(|n| start.checked_add(n))
        .ok_or("invalid seed range")?;
    let demo = build(DECKS, LABELS)?;
    let run = |seed| game(&demo, seed, extra);
    for seed in start..=last {
        eprintln!("fuzz seed {seed}");
        if let Err(failure) = run(seed) {
            let (small, found) = shrink(seed, failure, run);
            let out = Path::new(dir);
            fs::create_dir_all(out).map_err(err)?;
            let detail = format!(
                "Original seed {seed}, reduced seed {small}\n{}\nReproduce with cargo xtask fuzz {small} 1 target/failure",
                found.detail
            );
            fs::write(out.join("failure.txt"), &detail).map_err(err)?;
            if let Some(log) = found.prefix {
                fs::write(out.join("prefix.fpreplay"), log.encode().map_err(err)?).map_err(err)?;
            }
            return Err(detail);
        }
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> u8 {
    match execute(args, |_, _| Ok(())) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_test_001_priority_probes_exclude_only_the_live_action() {
        use ChoiceResponse::{PassPriority, SpecialAction};
        let first = SpecialAction {
            kind: "first".into(),
            object: serde_json::from_str("1").unwrap(),
        };
        let second = SpecialAction {
            kind: "second".into(),
            object: serde_json::from_str("2").unwrap(),
        };
        let actions = [first, second];
        assert_eq!(alternatives(&[], true, &PassPriority).count(), 0);
        assert_eq!(
            alternatives(&actions, true, &PassPriority).collect::<Vec<_>>(),
            [&actions[0], &actions[1]]
        );
        assert_eq!(
            alternatives(&actions, true, &actions[1]).collect::<Vec<_>>(),
            [&actions[0], &PassPriority]
        );
        assert_eq!(
            alternatives(&actions, false, &actions[0]).collect::<Vec<_>>(),
            [&actions[1]]
        );
    }

    #[test]
    fn req_test_001_planted_failure() {
        let dir = std::env::temp_dir().join(format!("fineprint-fuzz-{}", std::process::id()));
        let result = execute(
            &["7".into(), "1".into(), dir.display().to_string()],
            |seed, n| {
                if seed & 1 == 1 && n == 2 {
                    Err("planted: checkpoint".into())
                } else if seed & 1 == 0 {
                    Err("other: invariant".into())
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.unwrap_err().contains("reduced seed 1"));
        let log = ReplayLog::decode(&fs::read(dir.join("prefix.fpreplay")).unwrap()).unwrap();
        assert_eq!((log.seed, log.actions.len()), (1, 2));
        check_log(&build(DECKS, LABELS).unwrap(), &log).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn req_test_001_bad_arguments() {
        assert_eq!(run(&[]), 1);
        assert_eq!(run(&["1".into(), "0".into(), ".".into()]), 1);
        assert_eq!(run(&[u64::MAX.to_string(), "2".into(), ".".into()]), 1);
    }
}
