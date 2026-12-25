// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR-098 on whole matches (REQ-NFR-006, REQ-CORE-006, REQ-API-005): matches that play on
//! differently have different trusted checkpoints, and a restored match or a plain fork has that
//! of the original. A determinized fork takes nothing hidden from its viewer into its save or its
//! checkpoint (REQ-API-004, REQ-CORE-004). Synthetic cards only.
use super::*;
use crate::api::test_support::{P1, P2, config, deck_of, defs, engine};
use crate::choice::{ChoicePayload, ChoiceTarget};
use crate::format::TimeoutPolicy;
use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use crate::zones::ZoneId;
use fineprint_base::ids::ObjectId;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::fmt::Debug;

const P3: PlayerId = PlayerId::new(3);
const SPELL: &str = "test.live_spell";
const OTHER: &str = "test.live_other";
const UNIT: &str = "test.live_unit";

type Q = PendingChoiceRequest;
type R = ChoiceResponse;

fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}

fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": {"LITERAL": n}})
}

fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": [body]})
}

fn native(id: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": 1, "params": params})
}

/// Either effect, by the answer to one question.
fn either(a: Value, b: Value) -> Value {
    json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
        "modes": [{"id": "a", "effect": [a]}, {"id": "b", "effect": [b]}]})
}

fn at_end(effect: Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": effect,
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}})
}

fn end_trigger(id: &str, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "effect": effect,
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}})
}

fn activated(id: &str, effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": id, "effect": [effect],
        "cost": [{"cost": "PAY_MANA", "mana": "{0}"}]})
}

fn card(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes.clear();
    (f.power, f.toughness) = (None, None);
    f.mana_cost = ManaCostDSL::parse("{0}").ok();
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    let ability = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
    card(id, "Instant", ability)
}

fn permanent(abilities: Value) -> CardDefinitionDSL {
    card(UNIT, "Artifact", abilities)
}

struct Table {
    e: RulesEngine,
    id: MatchSessionId,
}

impl Table {
    /// Player 1 starts. Every deck has 9 copies of each card in `main`, and three cards stay in
    /// the library.
    fn new(main: &[CardDefinitionDSL], others: &[CardDefinitionDSL], seats: u8) -> Table {
        Table::with(main, others, seats, |_| ())
    }

    fn with(
        main: &[CardDefinitionDSL],
        others: &[CardDefinitionDSL],
        seats: u8,
        edit: impl FnOnce(&mut MatchConfig),
    ) -> Table {
        let mut e = engine();
        let report = e.register_card_definitions([main, others].concat());
        assert!(report.rejected.is_empty(), "{report:?}");
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.players.max = seats.into();
        c.format.deck.max_copies = 60;
        c.format.deck_lists_open = true;
        c.format.allow_engine_undo = true;
        c.format.starting_hand_size = u32::try_from(main.len()).unwrap() * 9 - 3;
        c.starting_player = Some(P1);
        let mut deck = deck_of(&main[0].card_def_id, 9);
        for d in &main[1..] {
            deck.main.extend(deck_of(&d.card_def_id, 9).main);
        }
        c.decks = vec![deck; usize::from(seats)];
        edit(&mut c);
        let id = e.create_match(c, 7).unwrap();
        let mut t = Table { e, id };
        t.pass_until(|_, q| is_priority(q) && q.chooser == P1);
        t
    }

    fn session(&self) -> &Session {
        self.e.session(self.id).unwrap()
    }

    fn live(&self) -> &World {
        &self.session().live
    }

    fn stack(&self) -> Vec<ObjectId> {
        self.live().play.stacked().0
    }

    fn life(&self, p: PlayerId) -> i64 {
        self.live().game.player(p).unwrap().life()
    }

    fn question(&self) -> Q {
        self.e.get_pending_choice(self.id).unwrap().unwrap()
    }

    fn answer(&mut self, response: R) {
        let q = self.question();
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response: response.clone(),
        };
        self.e
            .submit_action(self.id, q.chooser, action)
            .unwrap_or_else(|e| panic!("{e:?}: {response:?} to {q:?}"));
    }

    fn pass_until(&mut self, stop: impl Fn(&Table, &Q) -> bool) {
        self.play_until(stop, usual);
    }

    fn play_until(&mut self, stop: impl Fn(&Table, &Q) -> bool, pick: impl Fn(&Q) -> R) {
        for _ in 0..200 {
            let q = self.question();
            if stop(self, &q) {
                return;
            }
            self.answer(pick(&q));
        }
        panic!("not reached: {:?}", self.question());
    }

    /// `player` casts `name` or activates its `ability` at their next priority.
    fn act(&mut self, player: PlayerId, name: &str, ability: Option<&str>) {
        self.pass_until(|_, q| is_priority(q) && q.chooser == player);
        let q = self.question();
        let ChoicePayload::PriorityAction { actions, .. } = q.payload else {
            unreachable!()
        };
        let named = |id: &ObjectId| {
            let w = self.live();
            w.defs[&w.zones.object(*id).unwrap().card].card_def_id == name
        };
        let action = actions.iter().find(|a| match a {
            R::InitiateCast { object, .. } => ability.is_none() && named(object),
            R::Activate { object, ability_id } => {
                ability == Some(ability_id.as_str()) && named(object)
            }
            _ => false,
        });
        let action = action.unwrap_or_else(|| panic!("{name} {ability:?}: {actions:?}"));
        self.answer(action.clone());
    }

    /// Resolves the whole stack. Every question for a mode is answered `mode`.
    fn resolve(&mut self, mode: u32) {
        self.play_until(
            |t, q| is_priority(q) && q.chooser == P1 && t.stack().is_empty(),
            choose(mode),
        );
    }

    fn sandbox(&mut self, command: SandboxCommand, settle: bool) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: settle,
        };
        self.e.execute_sandbox_command(self.id, &request).unwrap();
    }

    fn spawn(&mut self, name: &str, player: PlayerId) {
        let command = SandboxCommand::SpawnCard {
            card_def_id: name.into(),
            zone: ZoneId::Battlefield,
            position: Position::Bottom,
            owner: player,
            controller: player,
            face_down: false,
        };
        self.sandbox(command, false);
    }

    fn save(&self, id: MatchSessionId) -> Vec<u8> {
        self.e.serialize_state(id).unwrap()
    }

    fn fork(&mut self, viewer: Option<PlayerId>) -> MatchSessionId {
        let options = ForkOptions {
            determinize_for: viewer,
            fork_salt: Some(3),
            ..Default::default()
        };
        self.e.fork_match(self.id, options).unwrap()
    }

    /// The checkpoint, which a restored match and a plain fork share. Restored determinized forks
    /// keep theirs.
    fn checkpoint(&mut self) -> String {
        let own = self.session().match_checkpoint();
        let restored = self.e.deserialize_state(&self.save(self.id)).unwrap();
        let plain = self.fork(None);
        let mut ids = vec![(restored, own.clone()), (plain, own.clone())];
        for viewer in [P1, P2] {
            let fork = self.fork(Some(viewer));
            let copy = self.e.deserialize_state(&self.save(fork)).unwrap();
            ids.push((copy, self.e.session(fork).unwrap().match_checkpoint()));
            self.e.sessions.remove(&fork);
        }
        for (id, expected) in ids {
            assert_eq!(self.e.session(id).unwrap().match_checkpoint(), expected);
            self.e.sessions.remove(&id);
        }
        own
    }

    fn verify_replay(&self) {
        let log = self.e.export_replay_log(self.id).unwrap();
        let log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
        let cards: Vec<_> = self.e.cards.values().cloned().collect();
        RulesEngine::new()
            .load_replay_log(&log, &cards, None)
            .unwrap();
    }
}

fn is_priority(q: &Q) -> bool {
    matches!(q.payload, ChoicePayload::PriorityAction { .. })
}

fn usual(q: &Q) -> R {
    match &q.payload {
        ChoicePayload::PriorityAction { .. } => R::PassPriority,
        ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
        _ => q.default_on_timeout.clone(),
    }
}

fn choose(mode: u32) -> impl Fn(&Q) -> R {
    move |q| {
        let modes = R::SelectModes { modes: vec![mode] };
        if q.validate(&modes).is_ok() {
            modes
        } else {
            usual(q)
        }
    }
}

fn asks(q: &Q, answer: &R) -> bool {
    !is_priority(q) && q.validate(answer).is_ok()
}

fn yes_or_no(yes: bool) -> R {
    if yes { R::Yes } else { R::No }
}

/// Both runs reach the same question, go on differently and have different checkpoints.
fn assert_covered<T: PartialEq + Debug>(run: impl Fn(bool) -> (String, T)) {
    let (first, second) = (run(false), run(true));
    assert_eq!(first, run(false));
    assert_ne!(first.1, second.1, "the matches must go on differently");
    assert_ne!(first.0, second.0, "equal checkpoints, different futures");
}

/// REQ-NFR-006, REQ-CORE-006, REQ-API-005. An answer given earlier in the same resolution. An
/// ordinary decision has no open action.
#[test]
fn req_nfr_006_answers_of_the_open_action_are_covered() {
    assert_covered(|first| {
        let mut t = Table::new(&[spell(SPELL, json!([may(gain(3)), may(gain(1))]))], &[], 2);
        assert!(t.live().play.open_answers().is_empty());
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| asks(q, &R::Yes));
        t.checkpoint();
        t.answer(yes_or_no(first));
        assert!(asks(&t.question(), &R::Yes));
        let state = t.checkpoint();
        assert!(!t.live().play.open_answers().is_empty());
        t.answer(R::No);
        assert!(t.live().play.open_answers().is_empty());
        t.checkpoint();
        t.verify_replay();
        (state, t.life(P1))
    });
}

/// REQ-NFR-006, REQ-API-005. The original, a restored match and a plain fork agree at every
/// decision of a match with casts, modes, triggers and combat (see [`Table::checkpoint`]).
#[test]
fn req_api_005_equal_situations_have_equal_checkpoints() {
    let effect = json!([
        may(gain(1)),
        either(gain(1), at_end(json!([gain(5)]))),
        may(gain(2))
    ]);
    let mut t = Table::new(
        &[
            spell(SPELL, effect),
            permanent(json!([end_trigger("t", json!([either(gain(1), gain(5))]))])),
        ],
        &[],
        2,
    );
    for n in 0..45_u32 {
        t.checkpoint();
        let q = t.question();
        let answer = match &q.payload {
            ChoicePayload::PriorityAction { actions, .. } if n % 3 == 0 => {
                actions.first().cloned().unwrap_or(R::PassPriority)
            }
            _ if q.validate(&R::Yes).is_ok() => yes_or_no(n % 2 == 0),
            _ => choose(n % 2)(&q),
        };
        t.answer(answer);
    }
    t.verify_replay();
}

/// REQ-NFR-006, CR 800.4a. That a player left during the open action, and at which question: the
/// resolution is replayed from its start, and from there on it asks that player nothing.
#[test]
fn req_nfr_006_departures_of_the_open_action_are_covered() {
    let run = |leaves: Option<usize>| {
        let effect = json!([may(gain(1)), may(gain(1)), may(gain(1))]);
        let mut t = Table::new(&[spell(SPELL, effect)], &[], 3);
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| asks(q, &R::Yes));
        for question in 0..2 {
            if leaves == Some(question) {
                t.e.concede(t.id, P3).unwrap();
            }
            t.answer(R::No);
        }
        assert!(asks(&t.question(), &R::Yes));
        let state = t.checkpoint();
        t.answer(R::No);
        t.checkpoint();
        state
    };
    let states = [None, Some(0), Some(1)].map(run);
    assert_eq!(BTreeSet::from(states.clone()).len(), 3);
    assert_eq!(run(Some(1)), states[2]);
}

/// REQ-NFR-006, REQ-API-003. A sandbox edit at a nested question keeps the earlier answers, with
/// or without settling, and also while the edit itself asks something.
#[test]
fn req_nfr_006_open_action_survives_a_sandbox_edit() {
    let start = |first: bool| {
        let effect = json!([may(gain(3)), may(gain(1))]);
        let mut t = Table::new(&[spell(SPELL, effect)], &[permanent(json!([]))], 2);
        t.spawn(UNIT, P2);
        let object = t.live().zones.contents(ZoneId::Battlefield)[0];
        let pause = json!({"abilityId": "pause", "kind": "REPLACEMENT", "optional": true,
            "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
                "filters": {"to": "GRAVEYARD"}},
            "replaceWith": [{"op": "SKIP"}]});
        let command = SandboxCommand::InjectReplacementEffect {
            node: pause,
            controller: P2,
            source: Some(object),
        };
        t.sandbox(command, false);
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| asks(q, &R::Yes));
        t.answer(yes_or_no(first));
        (t, object)
    };
    for settle in [false, true] {
        assert_covered(|first| {
            let (mut t, _) = start(first);
            let before = t.checkpoint();
            let life = SandboxCommand::MutatePlayer {
                player: P2,
                mutations: vec![PlayerMutation::SetLife(33)],
            };
            t.sandbox(life, settle);
            let state = t.checkpoint();
            assert_ne!(before, state);
            t.answer(R::No);
            t.checkpoint();
            t.verify_replay();
            (state, t.life(P1))
        });
    }
    assert_covered(|first| {
        let (mut t, object) = start(first);
        let asked = t.question();
        let command = SandboxCommand::MoveObject {
            object,
            to: ZoneId::Graveyard(P2),
            position: Position::Top,
            bypass_replacements: false,
            bypass_triggers: false,
        };
        t.sandbox(command, false);
        assert_ne!(t.question().chooser, asked.chooser);
        let state = t.checkpoint();
        t.answer(usual(&t.question()));
        assert_eq!(t.question().reason, asked.reason);
        assert_ne!(t.checkpoint(), state);
        t.answer(R::No);
        t.checkpoint();
        t.verify_replay();
        (state, t.life(P1))
    });
}

/// REQ-NFR-006. Injected effects, by sandbox commands (REQ-API-003).
#[test]
fn req_nfr_006_sandbox_injections_are_covered() {
    let trigger = |n: i64| SandboxCommand::InjectTrigger {
        node: end_trigger("t", json!([gain(n)])),
        controller: P1,
        source: None,
    };
    assert_covered(|large| {
        let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 2);
        t.sandbox(trigger(if large { 5 } else { 1 }), false);
        let state = t.checkpoint();
        t.pass_until(|t, _| t.live().game.turn().turn_number() == 2);
        (state, t.life(P1))
    });
}

fn subgame(before: Value, after: Value) -> Table {
    let child = native("native.subgame.start", json!({}));
    Table::with(
        &[spell(SPELL, json!([before, child, after]))],
        &[],
        2,
        |c| {
            c.format.format_id = "subgame".into();
            c.format.starting_hand_size = 2;
        },
    )
}

/// REQ-NFR-006, CR 730.1a. The game around a child game, over any number of levels, also after a
/// refused call.
#[test]
fn req_nfr_006_parent_of_a_subgame_is_covered() {
    for depth in [1, 2] {
        assert_covered(|large| {
            let mut t = subgame(either(gain(1), gain(5)), gain(1));
            let mut seen = BTreeSet::new();
            for level in 1..=depth {
                t.act(P1, SPELL, None);
                let mode = u32::from(large && level == 1);
                t.play_until(|t, _| t.session().parents.len() == level, choose(mode));
                assert!(seen.insert(t.checkpoint()));
            }
            let state = t.checkpoint();
            let stored = |t: &Table| -> Vec<_> {
                t.session().parents.iter().map(|p| p.checkpoint).collect()
            };
            let parents = stored(&t);
            let q = t.question();
            let action = PlayerAction::Respond {
                request_id: q.request_id,
                response: R::Accept,
            };
            assert!(t.e.submit_action(t.id, q.chooser, action).is_err());
            assert_eq!(t.checkpoint(), state);
            t.pass_until(|_, q| is_priority(q));
            assert_ne!(t.checkpoint(), state);
            assert_eq!(stored(&t), parents);
            for level in (0..depth).rev() {
                t.e.concede(t.id, P2).unwrap();
                assert_eq!(stored(&t), parents[..level]);
                t.checkpoint();
            }
            (state, t.life(P1))
        });
    }
}

/// Ends a child game after its library card of `player` at `index` went to the command zone.
/// Returns the match at the question that follows in the same resolution.
fn after_child(player: PlayerId, index: Option<usize>) -> Table {
    let mut t = subgame(gain(1), may(gain(1)));
    t.act(P1, SPELL, None);
    t.pass_until(|t, _| t.session().parents.len() == 1);
    t.pass_until(|_, q| is_priority(q));
    if let Some(index) = index {
        let object = t.live().zones.contents(ZoneId::Library(player))[index];
        let command = SandboxCommand::MoveObject {
            object,
            to: ZoneId::Command,
            position: Position::Bottom,
            bypass_replacements: true,
            bypass_triggers: true,
        };
        t.sandbox(command, false);
    }
    t.e.concede(t.id, P2).unwrap();
    assert!(asks(&t.question(), &R::Yes));
    assert_eq!(t.live().play.returned_children.len(), 1);
    t
}

/// REQ-NFR-006, CR 730.5. The cards that don't return from a child game are still to be taken
/// out when the resolution asks its next question.
#[test]
fn req_nfr_006_ended_child_games_are_covered() {
    assert_covered(|one| {
        let mut t = after_child(P2, one.then_some(0));
        let state = t.checkpoint();
        t.answer(R::No);
        assert!(t.live().play.returned_children.is_empty());
        t.checkpoint();
        let left = t.live().zones.contents(ZoneId::Library(P2)).len();
        (state, left)
    });
}

/// REQ-API-004, REQ-CORE-004, CR 730.5. Which of the unknown library cards of the match they
/// were is hidden, so it reaches neither the save nor the checkpoint of a determinized fork.
#[test]
fn req_api_004_cards_lost_in_a_child_game_do_not_leak() {
    for owner in [P1, P2] {
        let (mut a, mut b) = (after_child(owner, Some(0)), after_child(owner, Some(1)));
        assert_ne!(
            a.live().play.returned_children,
            b.live().play.returned_children
        );
        for viewer in [P1, P2] {
            let (x, y) = (a.fork(Some(viewer)), b.fork(Some(viewer)));
            assert_eq!(a.save(x), b.save(y));
            for (t, id) in [(&mut a, x), (&mut b, y)] {
                t.id = id;
            }
            assert_eq!(a.checkpoint(), b.checkpoint());
            assert_eq!(a.live().play.returned_children[0].len(), 1);
            let size = |t: &Table| t.live().zones.contents(ZoneId::Library(owner)).len();
            let before = size(&a);
            a.answer(R::No);
            assert_eq!(size(&a), before - 1);
            (a, b) = (after_child(owner, Some(0)), after_child(owner, Some(1)));
        }
    }
}

/// REQ-NFR-006, REQ-CORE-006, CR 603.3c, 603.7. The chosen mode of a triggered ability on the
/// stack, and the instructions of a delayed one.
#[test]
fn req_nfr_006_triggers_on_the_stack_are_covered() {
    assert_covered(|large| {
        let mut modal = end_trigger("t", json!([]));
        modal["modes"] = json!({"min": 1, "max": 1, "modes": [
            {"id": "a", "effect": [gain(1)]}, {"id": "b", "effect": [gain(5)]}]});
        let mut t = Table::new(&[spell(SPELL, json!([]))], &[permanent(json!([modal]))], 2);
        t.spawn(UNIT, P1);
        let on_stack = |t: &Table, q: &Q| is_priority(q) && !t.stack().is_empty();
        t.play_until(on_stack, choose(large.into()));
        let state = t.checkpoint();
        t.resolve(0);
        (state, t.life(P1))
    });
    assert_covered(|large| {
        let later = |n| at_end(json!([gain(n)]));
        let mut t = Table::new(&[spell(SPELL, json!([either(later(1), later(5))]))], &[], 2);
        t.act(P1, SPELL, None);
        t.resolve(large.into());
        t.pass_until(|t, q| is_priority(q) && !t.stack().is_empty());
        let state = t.checkpoint();
        t.resolve(0);
        (state, t.life(P1))
    });
}

/// REQ-NFR-006, CR 602.2a, 707.10. Two activated abilities of one source in either order, and a
/// copy of either.
#[test]
fn req_nfr_006_activated_and_copied_abilities_are_covered() {
    let unit = || {
        permanent(json!([
            activated("one", gain(1)),
            activated("five", gain(5))
        ]))
    };
    let top = |t: &Table| t.stack().len();
    assert_covered(|swap| {
        let mut t = Table::new(&[spell(SPELL, json!([]))], &[unit()], 2);
        t.spawn(UNIT, P1);
        let order = if swap {
            ["one", "five"]
        } else {
            ["five", "one"]
        };
        for ability in order {
            t.act(P1, UNIT, Some(ability));
        }
        t.pass_until(|_, q| is_priority(q) && q.chooser == P1);
        let state = t.checkpoint();
        t.pass_until(|t, q| is_priority(q) && top(t) == 1);
        (state, t.life(P1))
    });
    assert_covered(|swap| {
        let ability = json!([{"kind": "SPELL", "abilityId": "run",
            "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}],
            "effect": [{"op": "COPY_SPELL_OR_ABILITY",
                "objects": {"ref": "TARGET", "slot": 0}}]}]);
        let mut t = Table::new(&[card(SPELL, "Instant", ability)], &[unit()], 2);
        t.spawn(UNIT, P1);
        for ability in ["one", "five"] {
            t.act(P1, UNIT, Some(ability));
        }
        let target = t.stack()[usize::from(swap)];
        t.act(P1, SPELL, None);
        let targets = R::SelectTargets {
            targets: vec![vec![ChoiceTarget::Object(target)]],
        };
        t.play_until(
            |t, q| {
                let graveyard = t.live().zones.contents(ZoneId::Graveyard(P1));
                is_priority(q) && !graveyard.is_empty()
            },
            |q| {
                if asks(q, &targets) {
                    targets.clone()
                } else {
                    usual(q)
                }
            },
        );
        assert_eq!(top(&t), 3);
        let state = t.checkpoint();
        t.resolve(0);
        (state, t.life(P1))
    });
}

/// Resolves the ability "act" of the unit of `player`.
fn use_unit(t: &mut Table, player: PlayerId) {
    t.act(player, UNIT, Some("act"));
    t.resolve(0);
}

/// REQ-NFR-006, CR 724.1a. Who controls another player's next turn. The records of the effects
/// don't name their controllers.
#[test]
fn req_nfr_006_control_of_another_player_is_covered() {
    for active in [false, true] {
        assert_covered(|swap| {
            let control = native("native.turn.control_player", json!({"player": 2}));
            let unit = permanent(json!([activated("act", control)]));
            let mut t = Table::new(&[spell(SPELL, json!([]))], &[unit], 3);
            t.spawn(UNIT, P1);
            t.spawn(UNIT, P3);
            for player in if swap { [P1, P3] } else { [P3, P1] } {
                use_unit(&mut t, player);
            }
            let second =
                |t: &Table, q: &Q| is_priority(q) && t.live().game.turn().turn_number() == 2;
            if active {
                t.pass_until(second);
            }
            let state = t.checkpoint();
            t.pass_until(second);
            let decides = t.live().play.control.viewing_players(P1);
            (state, decides)
        });
    }
}

/// Player 2 takes the next turn, of which one of two skips is asked for. Then players 1 and 3
/// take extra turns, in this order or `swapped`.
fn between_turns(swapped: bool) -> Table {
    let extra = native("native.turn.extra_turn", json!({}));
    let next = native("native.turn.extra_turn", json!({"player": 2}));
    let skip = native("native.turn.skip", json!({"player": 2}));
    let unit = permanent(json!([activated("act", extra)]));
    let mut t = Table::new(&[spell(SPELL, json!([next, skip, skip]))], &[unit], 3);
    t.spawn(UNIT, P1);
    t.spawn(UNIT, P3);
    // CR 500.7. The turn created last comes first.
    for player in if swapped { [P1, P3] } else { [P3, P1] } {
        use_unit(&mut t, player);
    }
    t.act(P1, SPELL, None);
    t.resolve(0);
    t.pass_until(|_, q| q.reason.cr.contains("616"));
    t
}

/// The active players of the next turns that begin.
fn next_turns(t: &mut Table, count: usize) -> Vec<PlayerId> {
    let mut last = t.live().game.turn().turn_number();
    let mut out = Vec::new();
    while out.len() < count {
        t.answer(usual(&t.question()));
        let turn = t.live().game.turn();
        if turn.turn_number() != last {
            last = turn.turn_number();
            out.push(turn.active_player().unwrap());
        }
    }
    out
}

/// REQ-NFR-006, REQ-CORE-006, CR 500.7, 614.10. At the choice between two skips of a turn the
/// turns to come are covered, and no turn is running that a fork, a save or an edit would resume.
#[test]
fn req_nfr_006_choice_between_turn_skips_keeps_the_turns_to_come() {
    let expected = |swapped| {
        if swapped { [P3, P1, P1] } else { [P1, P3, P1] }
    };
    assert_covered(|swapped| {
        let mut t = between_turns(swapped);
        let state = t.checkpoint();
        let turns = next_turns(&mut t, 2);
        assert_eq!(turns, expected(swapped)[..2]);
        t.verify_replay();
        (state, turns)
    });
    for swapped in [false, true] {
        let mut t = between_turns(swapped);
        let asked = t.question();
        let mut ids = vec![t.fork(None), t.fork(Some(P1)), t.fork(Some(P2))];
        ids.push(t.e.deserialize_state(&t.save(ids[1])).unwrap());
        ids.push(t.e.deserialize_state(&t.save(t.id)).unwrap());
        let original = t.id;
        for id in ids {
            t.id = id;
            assert_eq!(t.question().reason, asked.reason);
            assert_eq!(next_turns(&mut t, 2), expected(swapped)[..2]);
        }
        for settle in [false, true] {
            t.id = original;
            t.id = t.fork(None);
            let life = SandboxCommand::MutatePlayer {
                player: P2,
                mutations: vec![PlayerMutation::SetLife(33)],
            };
            t.sandbox(life, settle);
            assert_eq!(t.question().reason, asked.reason, "{settle}");
            t.checkpoint();
            assert_eq!(t.life(P2), 33);
            assert_eq!(next_turns(&mut t, 2), expected(swapped)[..2]);
            assert_eq!(t.life(P2), 33);
        }
    }
}

/// REQ-NFR-006, CR 603.3b, 603.7b. A one-shot delayed trigger waits for its place on the stack
/// while its controller orders the triggers, and while a trigger before it divides its damage.
#[test]
fn req_nfr_006_waiting_triggers_are_covered() {
    let later = |n| at_end(json!([gain(n)]));
    assert_covered(|large| {
        let unit = permanent(json!([end_trigger("t", json!([gain(2)]))]));
        let effect = json!([either(later(1), later(5))]);
        let mut t = Table::new(&[spell(SPELL, effect)], &[unit], 2);
        t.spawn(UNIT, P1);
        t.act(P1, SPELL, None);
        t.resolve(large.into());
        t.pass_until(|_, q| q.choice_type == ChoiceType::OrderSimultaneousTriggers);
        let state = t.checkpoint();
        t.resolve(0);
        (state, t.life(P1))
    });
    assert_covered(|large| {
        let mut trigger = end_trigger(
            "t",
            json!([{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "divided": true,
                "recipients": {"ref": "TARGET", "slot": 0}, "amount": {"LITERAL": 3}}]),
        );
        trigger["targets"] =
            json!([{"slot": 0, "min": 2, "max": 2, "selector": {"pred": "IS_PLAYER"}}]);
        let effect = json!([either(later(1), later(5))]);
        let mut t = Table::new(&[spell(SPELL, effect)], &[permanent(json!([trigger]))], 2);
        t.spawn(UNIT, P1);
        t.act(P1, SPELL, None);
        t.resolve(large.into());
        let targets = R::SelectTargets {
            targets: vec![vec![ChoiceTarget::Player(P1), ChoiceTarget::Player(P2)]],
        };
        t.play_until(
            |_, q| q.choice_type == ChoiceType::DivideValue,
            |q| {
                if asks(q, &targets) {
                    targets.clone()
                } else {
                    usual(q)
                }
            },
        );
        assert_eq!(t.stack().len() + t.live().play.stacked().1, 2);
        let state = t.checkpoint();
        t.resolve(0);
        (state, t.life(P1))
    });
}

/// REQ-NFR-006, REQ-API-005, CR 733.2a, 733.2b, 733.2c. The open proposal with its end and the
/// responses so far, and the action that a shortened one takes from the next player.
#[test]
fn req_nfr_006_shortcuts_are_covered() {
    let start = |sequence: &[PlayerId]| {
        let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 3);
        let sequence = sequence.iter().map(|&p| (p, R::PassPriority)).collect();
        t.e.propose_shortcut(t.id, P1, sequence).unwrap();
        t
    };
    let mut seen = BTreeSet::new();
    let mut add = |t: &mut Table| assert!(seen.insert(t.checkpoint()));
    let mut plain = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 3);
    add(&mut plain);
    let mut t = start(&[P1, P2]);
    add(&mut t);
    t.answer(R::Accept);
    add(&mut t);
    let mut t = start(&[P1, P2, P3]);
    add(&mut t);
    t.answer(R::Accept);
    add(&mut t);
    let mut t = start(&[P1, P2, P3]);
    t.answer(R::Shorten { at_index: 1 });
    add(&mut t);
    // Player 2 has priority after one pass, once with and once without the restriction.
    t.answer(R::Accept);
    assert!(t.session().excluded.is_some());
    assert_eq!(t.question().chooser, P2);
    add(&mut t);
    plain.answer(R::PassPriority);
    assert_eq!(plain.question().chooser, P2);
    add(&mut plain);
}

/// REQ-API-004, REQ-CORE-004, CR 733.2c. Whether another player's next action is excluded can
/// depend on their hand, so only a viewer who sees the menu gets it in a determinized fork.
#[test]
fn req_api_004_excluded_action_of_a_hidden_menu_does_not_leak() {
    let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 2);
    t.answer(R::PassPriority);
    let q = t.question();
    assert_eq!(q.chooser, P2);
    let ChoicePayload::PriorityAction { actions, .. } = q.payload else {
        panic!("priority")
    };
    let mut results = vec![];
    for excluded in [None, Some(actions[0].clone()), Some(R::PassPriority)] {
        t.e.session_mut(t.id).unwrap().excluded = excluded;
        results.push([P1, P2].map(|viewer| {
            let fork = t.fork(Some(viewer));
            let session = t.e.session(fork).unwrap();
            (
                t.save(fork),
                session.match_checkpoint(),
                session.excluded.clone(),
            )
        }));
    }
    let [none, action, pass] = &results[..] else {
        unreachable!()
    };
    assert_eq!(none[0], action[0]);
    assert_ne!(none[1], action[1]);
    assert_eq!(action[1].2, Some(actions[0].clone()));
    assert_ne!(none[0], pass[0]);
}

/// REQ-API-004, REQ-CORE-004. Two matches that differ only in the order of the unknown cards of
/// a library give the same determinized fork at every kind of question with a new part: save,
/// key and checkpoint. The parent of a child game comes from the sample.
#[test]
fn req_api_004_live_parts_of_a_determinized_fork_come_from_the_sample() {
    let mixed = |child: bool, swap: bool| {
        let inner = native("native.subgame.start", json!({}));
        let later = at_end(json!([gain(1)]));
        let effect = json!([
            may(gain(1)),
            if child { inner } else { later },
            may(gain(1))
        ]);
        let unit = permanent(json!([end_trigger("t", json!([gain(2)]))]));
        let mut t = Table::with(
            &[spell(SPELL, effect), spell(OTHER, json!([]))],
            &[unit],
            2,
            |c| {
                c.format.format_id = "subgame".into();
                c.format.starting_hand_size = 5;
            },
        );
        t.spawn(UNIT, P1);
        let mut order = t.live().zones.contents(ZoneId::Library(P2));
        // The same command in both matches, so that nothing else tells them apart.
        if swap {
            order.reverse();
        }
        t.sandbox(SandboxCommand::SetLibraryOrder { player: P2, order }, false);
        t
    };
    let names = |t: &Table| -> Vec<_> {
        let w = t.live();
        let cards = w.zones.contents(ZoneId::Library(P2)).into_iter();
        cards
            .map(|id| {
                w.defs[&w.zones.object(id).unwrap().card]
                    .card_def_id
                    .clone()
            })
            .collect()
    };
    let (mut a, mut b) = (mixed(true, false), mixed(true, true));
    assert_ne!(names(&a), names(&b));
    let same = |at: &str, a: &mut Table, b: &mut Table| {
        let (x, y) = (a.fork(Some(P1)), b.fork(Some(P1)));
        assert!(a.save(x) == b.save(y), "{at}");
        let [x, y] = [(&*a, x), (&*b, y)].map(|(t, id)| t.e.session(id).unwrap());
        assert_eq!(x.match_checkpoint(), y.match_checkpoint());
        let sampled = |s: &Session| -> Vec<_> { s.parents.iter().map(|p| p.checkpoint).collect() };
        assert_eq!(sampled(x), sampled(y));
        let real = [&*a, &*b].map(|t| sampled(t.session()));
        for (real, sample) in real[0]
            .iter()
            .chain(&real[1])
            .zip(sampled(x).iter().cycle())
        {
            assert_ne!(real, sample);
        }
    };
    same("before the spell", &mut a, &mut b);
    for t in [&mut a, &mut b] {
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| asks(q, &R::Yes));
    }
    same("first question", &mut a, &mut b);
    for t in [&mut a, &mut b] {
        t.answer(R::Yes);
        assert_eq!(t.session().parents.len(), 1);
    }
    assert_ne!(a.checkpoint(), b.checkpoint());
    same("child game", &mut a, &mut b);
    for t in [&mut a, &mut b] {
        t.e.concede(t.id, P2).unwrap();
        assert!(asks(&t.question(), &R::Yes));
    }
    same("after the child", &mut a, &mut b);
    let (mut a, mut b) = (mixed(false, false), mixed(false, true));
    for t in [&mut a, &mut b] {
        t.act(P1, SPELL, None);
        t.play_until(
            |_, q| q.choice_type == ChoiceType::OrderSimultaneousTriggers,
            usual,
        );
    }
    same("order of triggers", &mut a, &mut b);
    for t in [&mut a, &mut b] {
        t.answer(usual(&t.question()));
        assert_eq!(t.stack().len(), 2);
    }
    same("triggers on the stack", &mut a, &mut b);
}

/// What player 2 does in secret at the question of [`secretly`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Secretly {
    /// Finds an artifact card in their library and puts it into their hand.
    Finds,
    /// Puts a card from their hand on the bottom of their library.
    PutsBack,
}

/// Player 1 has player 2 do `what`, by the choice at `index` among the offered cards (none if it
/// is absent). `shown` cards go to the battlefield instead. The match then waits at the next
/// question of the same resolution, or in a child game that it starts.
fn secretly(what: Secretly, index: Option<usize>, child: bool, shown: bool) -> Table {
    secretly_after(what, index, child, shown, |_| ())
}

/// [`secretly`], with something done before the spell is cast.
fn secretly_after(
    what: Secretly,
    index: Option<usize>,
    child: bool,
    shown: bool,
    prepare: impl Fn(&mut Table),
) -> Table {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let artifact = json!({"zones": ["LIBRARY"], "pred": "HAS_CARD_TYPE",
        "value": {"name": "Artifact"}});
    let act = match what {
        Secretly::Finds => json!({"op": "SEARCH_LIBRARY", "player": foe,
            "count": {"LITERAL": 1}, "selector": artifact,
            "toZone": if shown { "BATTLEFIELD" } else { "HAND" }}),
        Secretly::PutsBack => json!({"op": "MOVE", "toZone": "LIBRARY", "position": "BOTTOM",
            "objects": {"zones": ["HAND"], "pred": "OWNED_BY", "player": foe},
            "choice": {"kind": "OBJECTS", "chooser": foe,
                "min": {"LITERAL": 1}, "max": {"LITERAL": 1}}}),
    };
    let mut effect = vec![act];
    if child {
        effect.push(native("native.subgame.start", json!({})));
    }
    effect.push(may(gain(1)));
    let main = [spell(SPELL, json!(effect)), permanent(json!([]))];
    let mut t = Table::with(&main, &[], 2, |c| {
        c.format.format_id = "subgame".into();
        c.format.starting_hand_size = 5;
    });
    prepare(&mut t);
    t.act(P1, SPELL, None);
    let selects = |q: &Q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. });
    t.pass_until(|_, q| selects(q));
    let q = t.question();
    assert_eq!(q.chooser, P2);
    assert!(!q.hidden && q.reveal_to.is_empty());
    let objects = index.map(|i| offered(&q)[i]).into_iter().collect();
    t.answer(R::SubmitObjectSelection { objects });
    if child {
        assert_eq!(t.session().parents.len(), 1);
    } else {
        assert!(asks(&t.question(), &R::Yes));
    }
    t
}

fn offered(q: &Q) -> Vec<ObjectId> {
    match &q.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
        other => panic!("{other:?}"),
    }
}

/// The run that asked the question of [`secretly`].
fn outer(t: &Table) -> &Chunk {
    let session = t.session();
    let parent = session.parents.first().map(|p| &p.chunk);
    parent.or(session.chunk.as_ref()).unwrap()
}

/// The cards that player 2 picked, and what each of them is.
fn picks(t: &Table) -> Vec<(ObjectId, String)> {
    let chunk = outer(t);
    let picks = chunk.answers().iter().filter_map(|a| match a {
        R::SubmitObjectSelection { objects } => Some(objects.clone()),
        _ => None,
    });
    let w = chunk.base();
    let name = |id| {
        w.defs[&w.zones.object(id).unwrap().card]
            .card_def_id
            .clone()
    };
    picks.flatten().map(|id| (id, name(id))).collect()
}

/// REQ-API-004, REQ-CORE-004, REQ-NFR-006, CR 400.2, 402.3, 701.23e. A card that another player
/// found or put away without revealing it is unknown to the viewer: neither the save nor the
/// checkpoint of a determinized fork tells it, at a later question of the resolution and in a
/// child game. The sample picks as many cards of the stated quality.
#[test]
fn req_api_004_secret_picks_of_another_player_do_not_leak() {
    for what in [Secretly::Finds, Secretly::PutsBack] {
        for child in [false, true] {
            let mut all = [0, 1].map(|n| secretly(what, Some(n), child, false));
            let at = format!("{what:?} {child}");
            assert_ne!(picks(&all[0]), picks(&all[1]), "{at}");
            assert_ne!(all[0].checkpoint(), all[1].checkpoint(), "{at}");
            for salt in 0..4 {
                let forks = all.each_mut().map(|t| {
                    let own = t.id;
                    let options = ForkOptions {
                        determinize_for: Some(P1),
                        fork_salt: Some(salt),
                        ..Default::default()
                    };
                    let id = t.e.fork_match(own, options).unwrap();
                    t.id = id;
                    let picked = picks(t);
                    assert_eq!(picked.len(), 1, "{at}");
                    assert!(what == Secretly::PutsBack || picked[0].1 == UNIT, "{at}");
                    let seen = (t.save(id), t.session().match_checkpoint(), picked);
                    t.id = own;
                    seen
                });
                assert!(forks[0] == forks[1], "{at} {salt}");
            }
        }
    }
}

/// REQ-API-004, CR 701.23b. That nothing was found is known, so it stays so in the sample.
#[test]
fn req_api_004_failed_search_stays_failed_in_a_fork() {
    for child in [false, true] {
        let mut t = secretly(Secretly::Finds, None, child, false);
        t.id = t.fork(Some(P1));
        assert_eq!(picks(&t), []);
        t.checkpoint();
    }
}

/// REQ-API-004, CR 701.23e, 724.4. A viewer who saw the pick keeps it: the one who made it, one
/// who controlled that player, and everyone once the card is public.
#[test]
fn req_api_004_known_picks_are_kept_in_a_fork() {
    for child in [false, true] {
        for index in [0, 1] {
            for what in [Secretly::Finds, Secretly::PutsBack] {
                let mut t = secretly(what, Some(index), child, false);
                let real = picks(&t);
                t.id = t.fork(Some(P2));
                assert_eq!(picks(&t), real, "{what:?} {child}");
            }
            let mut t = secretly(Secretly::Finds, Some(index), child, true);
            let real = picks(&t);
            t.id = t.fork(Some(P1));
            assert_eq!(picks(&t), real, "{child}");
        }
    }
    let foe = json!({"ref": "EACH_OPPONENT"});
    let effect = json!([
        {"op": "SEARCH_LIBRARY", "player": foe, "count": {"LITERAL": 1}, "toZone": "HAND",
            "selector": {"zones": ["LIBRARY"], "pred": "HAS_CARD_TYPE",
                "value": {"name": "Artifact"}}},
        may(gain(1))
    ]);
    let control = native("native.turn.control_player", json!({"player": 2}));
    let main = [
        spell(SPELL, effect),
        permanent(json!([])),
        spell(OTHER, json!([control])),
    ];
    let mut t = Table::with(&main, &[], 2, |c| c.format.starting_hand_size = 15);
    t.act(P1, OTHER, None);
    t.pass_until(|t, q| is_priority(q) && t.live().game.turn().turn_number() == 2);
    // CR 724.5. Player 1 answers for both now.
    t.play_until(
        |_, q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. }),
        |q| match &q.payload {
            ChoicePayload::PriorityAction { actions, .. } => {
                actions.first().cloned().unwrap_or(R::PassPriority)
            }
            _ => usual(q),
        },
    );
    let q = t.question();
    let object = *offered(&q).last().unwrap();
    t.answer(R::SubmitObjectSelection {
        objects: vec![object],
    });
    let real = picks(&t);
    assert_eq!(real.len(), 1);
    t.id = t.fork(Some(P1));
    assert_eq!(picks(&t), real);
}

/// Lets player 1 know the first card that player 2 can be offered at the question of
/// [`secretly`], before it is asked.
fn knows_first(t: &mut Table, what: Secretly) {
    let w = t.live();
    let zone = match what {
        Secretly::Finds => ZoneId::Library(P2),
        Secretly::PutsBack => ZoneId::Hand(P2),
    };
    let mut objects = w.zones.contents(zone);
    objects.sort_unstable();
    let name = |id| &w.defs[&w.zones.object(id).unwrap().card].card_def_id;
    let first = objects
        .into_iter()
        .find(|&id| what == Secretly::PutsBack || name(id) == UNIT);
    let command = SandboxCommand::RevealTo {
        object: first.unwrap(),
        viewers: vec![P1],
    };
    t.sandbox(command, false);
}

/// Everything that player 1 sees.
fn seen(t: &Table) -> (Value, Value) {
    let viewer = Viewer::Player(P1);
    (
        json!(t.e.get_player_view(t.id, viewer).unwrap()),
        json!(t.e.get_domain_events(t.id, viewer).unwrap()),
    )
}

/// The save, the checkpoint and the picks of a fork.
type Sampled = (Vec<u8>, String, Vec<(ObjectId, String)>);

/// The [`Sampled`] parts of a fork for player 1.
fn sampled(t: &mut Table, salt: u64) -> Sampled {
    try_sampled(t, salt).unwrap()
}

/// [`sampled`], or `None` if the fork is refused because the sample doesn't fit.
fn try_sampled(t: &mut Table, salt: u64) -> Option<Sampled> {
    sampled_as(t, salt, |t| {
        (t.save(t.id), t.session().match_checkpoint(), picks(t))
    })
}

/// What `read` finds in a fork for player 1, or `None` if the fork is refused because the sample
/// doesn't fit.
fn sampled_as<T>(t: &mut Table, salt: u64, read: impl Fn(&Table) -> T) -> Option<T> {
    let own = t.id;
    let options = ForkOptions {
        determinize_for: Some(P1),
        fork_salt: Some(salt),
        ..Default::default()
    };
    match t.e.fork_match(own, options) {
        Ok(id) => t.id = id,
        Err(ApiError::IllegalResponse(_)) => return None,
        Err(e) => panic!("{e:?}"),
    }
    let out = read(t);
    t.e.sessions.remove(&t.id);
    t.id = own;
    Some(out)
}

/// REQ-API-004, REQ-CORE-004, CR 400.2, 701.23e. A viewer who knew one of the cards before a
/// secret pick doesn't know whether it was the one picked. The sample can pick it as well as any
/// other.
#[test]
fn req_api_004_card_known_before_a_secret_pick_does_not_leak() {
    for what in [Secretly::Finds, Secretly::PutsBack] {
        for child in [false, true] {
            let at = format!("{what:?} {child}");
            let run = |n| secretly_after(what, Some(n), child, false, |t| knows_first(t, what));
            let (mut known, mut other) = (run(0), run(1));
            assert_eq!(seen(&known), seen(&other), "{at}");
            let real = picks(&known)[0].0;
            assert_ne!(real, picks(&other)[0].0);
            let mut picked = BTreeSet::new();
            for salt in 0..40 {
                let fork = sampled(&mut known, salt);
                assert!(fork == sampled(&mut other, salt), "{at} {salt}");
                assert_eq!(fork.2.len(), 1);
                picked.insert(fork.2[0].0);
            }
            assert!(
                picked.contains(&real) && picked.len() > 1,
                "{at}: {picked:?}"
            );
        }
    }
}

/// REQ-API-004, CR 701.23i. The same while the picked card has not moved yet, because the next
/// player still searches.
#[test]
fn req_api_004_known_card_does_not_leak_before_the_pick_is_carried_out() {
    let effect = json!([
        {"op": "SEARCH_LIBRARY", "player": {"ref": "EACH_OPPONENT"}, "count": {"LITERAL": 1},
            "toZone": "HAND", "selector": {"zones": ["LIBRARY"], "pred": "HAS_CARD_TYPE",
                "value": {"name": "Artifact"}}}
    ]);
    let run = |n: usize| {
        let main = [spell(SPELL, effect.clone()), permanent(json!([]))];
        let mut t = Table::with(&main, &[], 3, |c| c.format.starting_hand_size = 5);
        knows_first(&mut t, Secretly::Finds);
        t.act(P1, SPELL, None);
        let search = |q: &Q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. });
        t.pass_until(|_, q| search(q));
        let q = t.question();
        assert_eq!(q.chooser, P2);
        t.answer(R::SubmitObjectSelection {
            objects: vec![offered(&q)[n]],
        });
        assert!(search(&t.question()) && t.question().chooser == P3);
        t
    };
    let (mut known, mut other) = (run(0), run(1));
    assert_eq!(seen(&known), seen(&other));
    let mut picked = BTreeSet::new();
    for salt in 0..12 {
        let fork = sampled(&mut known, salt);
        assert!(fork == sampled(&mut other, salt), "{salt}");
        picked.insert(fork.2[0].0);
    }
    assert!(picked.contains(&picks(&known)[0].0) && picked.len() > 1);
}

/// A match at a question after player 2 answered `op`, a choice among the cards of their hand,
/// with the card at `index`. Player 1 knew the first card if `known`.
fn from_hand(op: &Value, index: usize, known: bool) -> Table {
    from_hand_then(op, &[], index, known)
}

/// [`from_hand`], with the instructions `then` between the choice and the question.
fn from_hand_then(op: &Value, then: &[Value], index: usize, known: bool) -> Table {
    from_hand_after(&[], op, then, index, |t| {
        if known {
            knows_first(t, Secretly::PutsBack);
        }
    })
}

/// [`from_hand_then`], with the instructions `first` before the choice, and `prepare` before the
/// spell is cast.
fn from_hand_after(
    first: &[Value],
    op: &Value,
    then: &[Value],
    index: usize,
    prepare: impl FnOnce(&mut Table),
) -> Table {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let mut op = op.clone();
    op["objects"] = json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": foe});
    op["choice"]["kind"] = json!("OBJECTS");
    op["choice"]["chooser"] = foe;
    for bound in ["min", "max"] {
        op["choice"][bound] = json!({"LITERAL": 1});
    }
    let mut effect = first.to_vec();
    effect.push(op);
    effect.extend_from_slice(then);
    effect.push(may(gain(1)));
    let main = [spell(SPELL, json!(effect)), permanent(json!([]))];
    let mut t = Table::with(&main, &[], 2, |c| c.format.starting_hand_size = 5);
    prepare(&mut t);
    t.act(P1, SPELL, None);
    t.pass_until(|_, q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. }));
    let object = offered(&t.question())[index];
    t.answer(R::SubmitObjectSelection {
        objects: vec![object],
    });
    assert!(asks(&t.question(), &R::Yes));
    t
}

/// REQ-API-004, CR 701.20a. A pick that the viewer observed is kept, whether they knew the card
/// before or not: the choice is shown to them, or the card is, as it moves or where it is.
#[test]
fn req_api_004_observed_picks_are_kept_in_a_fork() {
    let shown_to = json!({"op": "MOVE", "toZone": "LIBRARY", "position": "BOTTOM",
        "choice": {"revealTo": you()}});
    let discarded = json!({"op": "MOVE", "toZone": "GRAVEYARD"});
    let revealed = json!({"op": "REVEAL"});
    let revealed_to = json!({"op": "REVEAL", "to": you()});
    for op in [shown_to, discarded, revealed, revealed_to] {
        for (index, known) in [(0, false), (0, true), (1, true)] {
            let mut t = from_hand(&op, index, known);
            let real = picks(&t);
            for salt in 0..3 {
                let kept = sampled(&mut t, salt).2;
                if op["choice"]["revealTo"].is_null() {
                    assert_eq!(kept, real, "{op} {index} {known}");
                } else {
                    // The match doesn't record that this viewer knows the card, only the pick.
                    assert_eq!(kept[0].0, real[0].0, "{op} {index} {known}");
                }
            }
        }
    }
}

/// REQ-API-004, CR 401.4. The order in which another player puts cards into a library is hidden,
/// so the fork has a sampled one.
#[test]
fn req_api_004_hidden_order_of_another_player_does_not_leak() {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let effect = json!([
        {"op": "MOVE", "toZone": "LIBRARY", "position": "BOTTOM",
            "objects": {"zones": ["HAND"], "pred": "OWNED_BY", "player": foe},
            "choice": {"kind": "OBJECTS", "chooser": foe,
                "min": {"LITERAL": 2}, "max": {"LITERAL": 2}}},
        may(gain(1))
    ]);
    let run = |swap: bool| {
        let main = [spell(SPELL, effect.clone()), permanent(json!([]))];
        let mut t = Table::with(&main, &[], 2, |c| c.format.starting_hand_size = 5);
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. }));
        let objects = offered(&t.question())[..2].to_vec();
        t.answer(R::SubmitObjectSelection { objects });
        let q = t.question();
        let ChoicePayload::OrderCards { cards, .. } = &q.payload else {
            panic!("{q:?}")
        };
        assert_eq!(q.chooser, P2);
        let mut bottom = cards.clone();
        if swap {
            bottom.reverse();
        }
        t.answer(R::SubmitOrdering {
            top: vec![],
            bottom,
            graveyard: vec![],
        });
        assert!(asks(&t.question(), &R::Yes));
        t
    };
    let (mut a, mut b) = (run(false), run(true));
    assert_ne!(a.checkpoint(), b.checkpoint());
    assert_eq!(seen(&a), seen(&b));
    for salt in 0..4 {
        assert!(sampled(&mut a, salt) == sampled(&mut b, salt), "{salt}");
    }
}

/// REQ-API-004, REQ-CORE-004, CR 701.20a. A card revealed where it is, to somebody else only,
/// tells the viewer nothing about the pick, whether they knew one of the cards or not. The same
/// holds if they see the whole hand, or one kind of card in it, afterwards. A sampled hand with
/// more cards of that kind than they saw contradicts them, so that fork is refused, for every pick.
#[test]
fn req_api_004_picks_revealed_to_somebody_else_do_not_leak() {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let hidden = json!({"op": "REVEAL", "to": foe});
    let hand = json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": foe});
    let kind = json!({"zones": ["HAND"], "pred": "HAS_CARD_TYPE",
        "value": {"name": "Artifact"}});
    let look = |objects: &Value| json!({"op": "REVEAL", "to": you(), "objects": objects});
    for then in [vec![], vec![look(&hand)], vec![look(&kind)]] {
        for known in [false, true] {
            let at = format!("{then:?} {known}");
            let mut all: Vec<Table> = (0..5)
                .map(|n| from_hand_then(&hidden, &then, n, known))
                .collect();
            let first = seen(&all[0]);
            let mut picked = BTreeSet::new();
            for salt in 0..12 {
                let forks: Vec<_> = all.iter_mut().map(|t| try_sampled(t, salt)).collect();
                assert!(forks.iter().all(|f| *f == forks[0]), "{at} {salt}");
                assert!(forks[0].is_some() || then == [look(&kind)], "{at} {salt}");
                picked.extend(forks[0].iter().map(|f| f.2[0].0));
            }
            assert!(all.iter().all(|t| seen(t) == first), "{at}");
            assert!(picked.len() > 1, "{at}");
        }
    }
}

/// REQ-NFR-006, CR 614.10b, 728.1, 728.4. An effect that follows a skipped turn restarts the
/// game. The answer given before the restart decides what it does afterwards, so it counts at the
/// mulligan questions of the new game.
#[test]
fn req_nfr_006_answer_before_a_restart_is_covered() {
    let restart = native("native.turn.restart_game", json!({}));
    let effect = json!([native(
        "native.turn.skip",
        json!({"player": 2, "then": [
        {"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1, "modes": [
            {"id": "a", "effect": [restart, gain(1)]},
            {"id": "b", "effect": [restart, gain(5)]}]}]})
    )]);
    assert_covered(|second| {
        let mut t = Table::new(&[spell(SPELL, effect.clone())], &[], 2);
        t.act(P1, SPELL, None);
        let mode = |m| R::SelectModes { modes: vec![m] };
        t.pass_until(|_, q| asks(q, &mode(0)));
        t.answer(mode(u32::from(second)));
        assert_eq!(t.question().choice_type, ChoiceType::MulliganDecision);
        // Not `checkpoint`: a determinized fork is refused in the middle of a restart.
        let checkpoint = t.session().match_checkpoint();
        t.pass_until(|_, q| is_priority(q));
        (checkpoint, t.life(P1))
    });
}

/// Artifacts by mana value. Two of them have the same value.
const VALUED: [(&str, u32); 4] = [
    ("test.live_two", 2),
    ("test.live_pair", 2),
    ("test.live_three", 3),
    ("test.live_five", 5),
];

fn value_of(name: &str) -> i64 {
    let found = VALUED.iter().find(|(id, _)| *id == name);
    found.map_or(0, |&(_, n)| n.into())
}

/// Player 2 secretly puts a card of `name` from their library or hand on top of their library, and
/// player 1 gains life equal to its mana value. The match waits at a question of the same
/// resolution, in a child game that begins after it (`child`), or at the order of two triggers
/// after it (`after`).
fn valued(what: Secretly, name: &str, child: bool, after: bool, known: bool) -> Table {
    valued_from(what, name, child, after, known, &[], |c| {
        c.format.starting_hand_size = 20;
    })
}

/// [`valued`], with the instructions `first` before the pick and a match configuration changed by
/// `edit`.
fn valued_from(
    what: Secretly,
    name: &str,
    child: bool,
    after: bool,
    known: bool,
    first: &[Value],
    edit: impl FnOnce(&mut MatchConfig),
) -> Table {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let mut act = match what {
        Secretly::Finds => json!({"op": "SEARCH_LIBRARY", "player": foe, "position": "TOP",
            "count": {"LITERAL": 1}, "selector": {"zones": ["LIBRARY"], "pred": "HAS_CARD_TYPE",
                "value": {"name": "Artifact"}}}),
        Secretly::PutsBack => json!({"op": "MOVE", "position": "TOP",
            "objects": {"zones": ["HAND"], "pred": "OWNED_BY", "player": foe},
            "choice": {"kind": "OBJECTS", "chooser": foe,
                "min": {"LITERAL": 1}, "max": {"LITERAL": 1}}}),
    };
    act["toZone"] = json!("LIBRARY");
    let top = json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": foe,
        "count": {"LITERAL": 1}, "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}});
    let value = json!({"ATTR": {"ref": "BOUND", "var": "$it", "attr": "MANA_VALUE"}});
    let mut effect = first.to_vec();
    effect.extend([
        act,
        json!({"op": "FOR_EACH", "iterator": top, "bind": "$it",
            "body": [{"op": "GAIN_LIFE", "player": you(), "amount": value}]}),
    ]);
    if child {
        effect.push(native("native.subgame.start", json!({})));
    }
    if !after {
        effect.push(may(gain(1)));
    }
    let on_gain = |id: &str| {
        json!({"kind": "TRIGGERED", "abilityId": id, "effect": [draws_nothing()],
            "trigger": {"mode": "EVENT", "event": {"kind": "LIFE_GAINED", "subject": you()}}})
    };
    let watcher = card(OTHER, "Artifact", json!([on_gain("a"), on_gain("b")]));
    let mut main = vec![spell(SPELL, json!(effect))];
    main.extend(VALUED.map(|(id, n)| {
        let mut d = card(id, "Artifact", json!([]));
        d.faces[0].mana_cost = ManaCostDSL::parse(&format!("{{{n}}}")).ok();
        d.seal().unwrap()
    }));
    let mut t = Table::with(&main, &[watcher], 2, |c| {
        c.format.format_id = "subgame".into();
        edit(c);
    });
    if after {
        t.spawn(OTHER, P1);
    }
    let zone = match what {
        Secretly::Finds => ZoneId::Library(P2),
        Secretly::PutsBack => ZoneId::Hand(P2),
    };
    let w = t.live();
    let is = |&id: &ObjectId| w.defs[&w.zones.object(id).unwrap().card].card_def_id == name;
    let object = w.zones.contents(zone).into_iter().find(is).unwrap();
    if known {
        let command = SandboxCommand::RevealTo {
            object,
            viewers: vec![P1],
        };
        t.sandbox(command, false);
    }
    t.act(P1, SPELL, None);
    t.pass_until(|_, q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. }));
    t.answer(R::SubmitObjectSelection {
        objects: vec![object],
    });
    if child {
        assert_eq!(t.session().parents.len(), 1);
    } else if after {
        assert_eq!(
            t.question().choice_type,
            ChoiceType::OrderSimultaneousTriggers
        );
        assert_eq!(t.life(P1), 20 + value_of(name));
    } else {
        assert!(asks(&t.question(), &R::Yes));
    }
    t
}

fn draws_nothing() -> Value {
    json!({"op": "DRAW", "player": you(), "count": {"LITERAL": 0}})
}

/// The places where a match of [`valued`] can wait: `child` and `after`.
const WAITS: [(bool, bool); 3] = [(false, false), (true, false), (false, true)];

/// REQ-API-004. If a public result depends on a card that another player picked in secret, the
/// sampled pick has the same result: the viewer saw it.
#[test]
fn req_api_004_sampled_pick_fits_its_public_result() {
    for what in [Secretly::Finds, Secretly::PutsBack] {
        for (child, after) in WAITS {
            for (name, value) in VALUED {
                let at = format!("{what:?} {child} {after} {name}");
                let mut t = valued(what, name, child, after, false);
                assert_eq!(picks(&t)[0].1, name);
                for salt in 0..6 {
                    let fork = sampled(&mut t, salt).2;
                    assert_eq!(value_of(&fork[0].1), i64::from(value), "{at} {salt}");
                }
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-004. Picks with the same public result look the same to the viewer, so
/// the forks are equal, and the sample can be any card with that result.
#[test]
fn req_api_004_picks_with_the_same_public_result_do_not_leak() {
    for what in [Secretly::Finds, Secretly::PutsBack] {
        for (child, after) in WAITS {
            if what == Secretly::PutsBack && after {
                // The card has left the hand for good, and the physical ids of the hidden cards
                // in a hand still tell which one (issue #454).
                continue;
            }
            let at = format!("{what:?} {child} {after}");
            let mut all =
                ["test.live_two", "test.live_pair"].map(|n| valued(what, n, child, after, false));
            assert_eq!(seen(&all[0]), seen(&all[1]), "{at}");
            assert_ne!(picks(&all[0]), picks(&all[1]), "{at}");
            let mut names = BTreeSet::new();
            for salt in 0..12 {
                let [a, b] = all.each_mut().map(|t| sampled(t, salt));
                assert!(a == b, "{at} {salt}");
                names.insert(a.2[0].1.clone());
            }
            assert_eq!(names.len(), 2, "{at}");
        }
    }
}

/// [`valued`] for a search after the instructions `first`, with `fives` cards of mana value 5 in
/// each deck and `hand` cards in each starting hand.
fn few_fives(fives: u32, hand: u32, after: bool, known: bool, first: &[Value]) -> Table {
    valued_from(Secretly::Finds, FIVE, false, after, known, first, |c| {
        c.format.starting_hand_size = hand;
        let mut deck = deck_of(FIVE, fives);
        for (name, count) in [(SPELL, 9), ("test.live_two", 12), ("test.live_pair", 12)] {
            deck.main.extend(deck_of(name, count).main);
        }
        c.decks = vec![deck; 2];
    })
}

const FIVE: &str = "test.live_five";

/// REQ-API-004, REQ-CORE-004. The library has one card that explains what the viewer saw. A
/// sample that has it there, too, picks it. In any other sample no pick fits, although all of them
/// look the same to the viewer, and the fork is refused.
#[test]
fn req_api_004_only_pick_that_fits_is_kept_or_the_fork_is_refused() {
    for after in [false, true] {
        for known in [false, true] {
            let at = format!("{after} {known}");
            let mut t = few_fives(1, 7, after, known, &[]);
            let real = picks(&t);
            assert_eq!((real[0].1.as_str(), library_has(&t, FIVE)), (FIVE, 1));
            let (mut kept, mut refused) = (0, 0);
            for salt in 0..24 {
                let fork = sampled_as(&mut t, salt, |t| (picks(t), library_has(t, FIVE)));
                let Some((picked, fits)) = fork else {
                    refused += 1;
                    continue;
                };
                assert_eq!((picked[0].1.as_str(), fits), (FIVE, 1), "{at} {salt}");
                assert!(!known || picked == real, "{at} {salt}");
                kept += 1;
            }
            // A viewer who knew that the card was in the library has it there in every sample.
            assert!(
                kept > 0 && (refused == 0) == known,
                "{at}: {kept} {refused}"
            );
        }
    }
}

/// REQ-API-004. The match waits at the order of two triggers after the resolution, where the life
/// total is in everyone's view. No fork shows another one: if the sampled hand has both cards of
/// mana value 5, all picks look the same, and yet the pick is what doesn't fit. That something else
/// differed before the pick, here a card discarded at random, is no excuse either.
#[test]
fn req_api_004_no_fork_contradicts_the_public_result_of_a_pick() {
    for first in [vec![], vec![discards_at_random()]] {
        let mut t = few_fives(2, 14, true, false, &first);
        let life = |t: &Table| seen(t).0["players"][0]["life"].clone();
        assert_eq!(life(&t), 25);
        let forks: Vec<_> = (0..40).map(|salt| sampled_as(&mut t, salt, life)).collect();
        assert!(forks.iter().flatten().all(|life| *life == 25), "{forks:?}");
        let kept = forks.iter().flatten().count();
        assert!(kept > 0 && kept < forks.len(), "{forks:?}");
    }
}

/// Player 2 discards a card at random.
fn discards_at_random() -> Value {
    let foe = json!({"ref": "EACH_OPPONENT"});
    json!({"op": "DISCARD", "player": foe, "count": {"LITERAL": 1},
        "choice": {"chooser": foe, "kind": "OBJECTS", "random": true}})
}

/// REQ-API-004, CR 701.20a. The viewer knows two cards of the hand, and one of them is picked and
/// revealed to them where it is. That changes nothing in their view. Only the reveal itself tells
/// which one it was, and they saw it.
#[test]
fn req_api_004_reveal_of_a_known_card_is_kept_in_a_fork() {
    for index in [0, 1] {
        let reveal = json!({"op": "REVEAL", "to": you()});
        let mut t = from_hand_after(&[], &reveal, &[], index, |t| {
            for object in t.live().zones.contents(ZoneId::Hand(P2)) {
                let viewers = vec![P1];
                t.sandbox(SandboxCommand::RevealTo { object, viewers }, false);
            }
        });
        let real = picks(&t);
        for salt in 0..6 {
            assert_eq!(sampled(&mut t, salt).2, real, "{index} {salt}");
        }
    }
}

/// REQ-API-004, CR 701.20a. The viewer sees the whole hand, then a card of it is put into the
/// library in secret. They no longer know which card is where, but the sample had to deal the hand
/// that they saw, whichever card was picked. The same holds for library cards that they saw.
#[test]
fn req_api_004_hand_seen_before_a_secret_pick_stays_in_a_fork() {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let hand = json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": foe});
    let top = json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": foe,
        "count": {"LITERAL": 3}, "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}});
    let put = json!({"op": "MOVE", "toZone": "LIBRARY", "position": "TOP"});
    let names = |t: &Table, zone: ZoneId, count: usize| -> Vec<String> {
        let base = outer(t).base();
        let ids = base.zones.contents(zone).into_iter().take(count);
        let card = |id| base.zones.object(id).unwrap().card;
        ids.map(|id| base.defs[&card(id)].card_def_id.clone())
            .collect()
    };
    for (objects, zone, count) in [(hand, ZoneId::Hand(P2), 5), (top, ZoneId::Library(P2), 3)] {
        let look = json!({"op": "REVEAL", "to": you(), "objects": objects});
        let mut all: Vec<Table> = (0..5)
            .map(|n| from_hand_after(std::slice::from_ref(&look), &put, &[], n, |_| ()))
            .collect();
        let real = names(&all[0], zone, count);
        let mut picked = BTreeSet::new();
        for salt in 0..12 {
            let forks: Vec<_> = all.iter_mut().map(|t| sampled(t, salt)).collect();
            assert!(forks.iter().all(|f| *f == forks[0]), "{zone:?} {salt}");
            picked.insert(forks[0].2[0].0);
            let seen = sampled_as(&mut all[0], salt, |t| names(t, zone, count));
            assert_eq!(seen.unwrap(), real, "{zone:?} {salt}");
        }
        assert!(picked.len() > 1, "{zone:?}");
    }
}

/// REQ-API-004, REQ-CORE-004. The viewer sees the top of the library, then a card found in secret
/// is put on top of it, and the match waits after the resolution. Where the seen cards are now
/// would tell which one was found, so forks take nothing from it. Refusals are compared, too.
#[test]
fn req_api_004_cards_seen_before_a_recorded_pick_do_not_leak() {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let top = json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": foe,
        "count": {"LITERAL": 3}, "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}});
    let look = [json!({"op": "REVEAL", "to": you(), "objects": top})];
    let mut all = ["test.live_two", "test.live_pair"].map(|name| {
        valued_from(Secretly::Finds, name, false, true, false, &look, |c| {
            c.format.starting_hand_size = 20;
        })
    });
    assert_eq!(seen(&all[0]), seen(&all[1]));
    assert_ne!(picks(&all[0]), picks(&all[1]));
    for salt in 0..12 {
        let [a, b] = all.each_mut().map(|t| try_sampled(t, salt));
        assert!(a == b, "{salt}");
    }
}

/// REQ-API-004. A card is discarded at random after a secret pick. The fork tries other random
/// results until the viewer sees the same card discarded as in the match.
#[test]
fn req_api_004_random_result_after_a_pick_fits() {
    let put = json!({"op": "MOVE", "toZone": "LIBRARY", "position": "TOP"});
    let graveyard = |t: &Table| {
        let now = t.live().unfinished(outer(t).pending().unwrap()).unwrap();
        let ids = now.zones.contents(ZoneId::Graveyard(P2)).into_iter();
        let cards = ids.map(|id| now.zones.object(id).unwrap().card);
        cards.collect::<Vec<_>>()
    };
    let mut t = from_hand_then(&put, &[discards_at_random()], 0, false);
    let real = graveyard(&t);
    assert_eq!(real.len(), 1);
    let forks: Vec<_> = (0..12)
        .filter_map(|salt| sampled_as(&mut t, salt, graveyard))
        .collect();
    assert!(forks.iter().all(|cards| *cards == real), "{forks:?}");
    assert!(forks.len() > 8, "{forks:?}");
}

/// How many cards of `name` the library of player 2 had before the pick.
fn library_has(t: &Table, name: &str) -> usize {
    let base = outer(t).base();
    let library = base.zones.contents(ZoneId::Library(P2)).into_iter();
    let is = |id: &ObjectId| base.defs[&base.zones.object(*id).unwrap().card].card_def_id == name;
    library.filter(is).count()
}
