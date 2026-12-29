// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR-098 on whole matches (REQ-NFR-006, REQ-CORE-006, REQ-API-005): matches that play on
//! differently have different trusted checkpoints, and a restored match or a plain fork has that
//! of the original. Of an answer given in the match that the viewer of a determinized fork isn't told,
//! the checkpoint of the fork says only who gave it (REQ-API-004, REQ-CORE-004). Synthetic cards
//! only.
use super::fork::before_action;
use super::*;
use crate::api::test_support::{P1, P2, config, deck_of, defs, engine};
use crate::choice::{AllowedValues, ChoicePayload, ChoiceTarget, ChoiceValue};
use crate::fork::UnknownCardPrior;
use crate::format::TimeoutPolicy;
use crate::permanent::AttachTarget;
use crate::sandbox::{PermanentMutation, PlayerMutation, SandboxCommand, SandboxRequest};
use crate::txn::Transactional;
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

/// REQ-NFR-006, CR 514.1, 800.4a. A departure at an ordinary decision that is no priority, the
/// discard to hand size, is in the state already and belongs to no open action.
#[test]
fn req_nfr_006_departure_at_an_ordinary_decision_opens_no_action() {
    let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 3);
    t.pass_until(|_, q| q.choice_type == ChoiceType::SelectObjectsFromZone);
    let chooser = t.question().chooser;
    assert_eq!(open_part(&t), b"");
    let before = t.checkpoint();
    t.e.concede(t.id, if chooser == P3 { P2 } else { P3 })
        .unwrap();
    assert_eq!(t.question().choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!(open_part(&t), b"");
    assert_ne!(before, t.checkpoint());
}

/// REQ-NFR-006, CR 733.2c. The checkpoint of a match has the action that a shortened shortcut took
/// from the player with priority.
#[test]
fn req_nfr_006_excluded_action_is_covered() {
    let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 2);
    let ChoicePayload::PriorityAction { actions, .. } = t.question().payload else {
        panic!("priority")
    };
    let states = [None, Some(actions[0].clone()), Some(R::PassPriority)].map(|excluded| {
        t.e.session_mut(t.id).unwrap().excluded = excluded;
        t.session().match_checkpoint()
    });
    assert_eq!(BTreeSet::from(states).len(), 3);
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
/// REQ-NFR-006, CR 603.3b, 603.3d, 726.2. While a triggered ability divides its damage, the later
/// ones still wait, also the one of the monarch, which has no source. If that one is put on the
/// stack first, only the ability that asks waits.
#[test]
fn req_nfr_006_trigger_without_a_source_waits_for_a_division() {
    let states = [vec![0, 1], vec![1, 0]].map(|order| {
        let mut trigger = end_trigger(
            "t",
            json!([{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "divided": true,
                "recipients": {"ref": "TARGET", "slot": 0}, "amount": {"LITERAL": 3}}]),
        );
        trigger["targets"] =
            json!([{"slot": 0, "min": 2, "max": 2, "selector": {"pred": "IS_PLAYER"}}]);
        let crown = json!([{"op": "SET_DESIGNATION", "kind": "monarch", "value": true}]);
        let mut t = Table::new(&[spell(SPELL, crown)], &[permanent(json!([trigger]))], 2);
        t.spawn(UNIT, P1);
        t.act(P1, SPELL, None);
        t.resolve(0);
        let targets = R::SelectTargets {
            targets: vec![vec![ChoiceTarget::Player(P1), ChoiceTarget::Player(P2)]],
        };
        t.play_until(
            |_, q| q.choice_type == ChoiceType::DivideValue,
            |q| {
                if asks(q, &targets) {
                    targets.clone()
                } else if q.choice_type == ChoiceType::OrderSimultaneousTriggers {
                    R::OrderTriggers {
                        order: order.clone(),
                    }
                } else {
                    usual(q)
                }
            },
        );
        let waiting = t.live().play.stacked().1;
        assert_eq!(t.stack().len() + waiting, 2);
        let state = t.checkpoint();
        t.pass_until(|t, q| is_priority(q) && !t.stack().is_empty());
        assert_eq!((t.stack().len(), t.live().play.stacked().1), (2, 0));
        (waiting, state)
    });
    assert_eq!(
        BTreeSet::from(states.each_ref().map(|s| s.0)),
        BTreeSet::from([1, 2])
    );
    assert_ne!(states[0].1, states[1].1);
}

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
    // The save of a fork inside the child still tells the order of the library around it (#494),
    // as before. The parts of the checkpoint that say where the match waits don't.
    let inside = [&mut a, &mut b].map(|t| {
        let fork = t.fork(Some(P1));
        let s = t.e.session(fork).unwrap();
        let mut open = Vec::new();
        s.live.play.encode_open(&mut open);
        (open, s.parents[0].checkpoint)
    });
    assert_eq!(inside[0], inside[1]);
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

fn draws_nothing() -> Value {
    json!({"op": "DRAW", "player": you(), "count": {"LITERAL": 0}})
}

/// Player 2 discards a card at random.
fn discards_at_random() -> Value {
    let foe = json!({"ref": "EACH_OPPONENT"});
    json!({"op": "DISCARD", "player": foe, "count": {"LITERAL": 1},
        "choice": {"chooser": foe, "kind": "OBJECTS", "random": true}})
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

/// How the matches of a [`Row`] differ before the source is used.
#[derive(Clone, Copy, PartialEq)]
enum Earlier {
    Nothing,
    /// The submitted deck of player 2 lists the kinds of cards in another order, so each hidden
    /// card is another one.
    Deal,
    /// An ability had player 2 reorder the top `n` cards of their library in secret.
    Order(u32),
    /// An ability had player 2 put a card from their hand on top of their library in secret.
    Pick,
    /// A card in the hand of player 2 was shown to player 2 only.
    Shown,
    /// Player 1 controlled player 2 during player 2's last turn and saw their hand (CR 724.4).
    /// It is closed again.
    Controlled,
    /// The first card in the hand of player 2 is revealed and stays revealed (CR 701.20a).
    KeepsRevealed,
}

/// The secret decisions of a match: the variant of [`Earlier`], and then the index of the card
/// that player 2 picks, or by how many places they rotate an order.
type Secrets = (usize, usize);

/// Where a match waits inside the resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moment {
    /// At a choice of player 1 after everything has moved.
    Moved,
    /// While player 3 picks. Nothing moves before every player has picked.
    NextPick,
    /// While the owner of the picked card chooses one of two effects that replace its move.
    Replaced,
}

/// An effect, and matches with different secrets that player 1 can't tell apart.
#[derive(Clone)]
struct Row {
    name: &'static str,
    earlier: Earlier,
    effect: Vec<Value>,
    /// How many kinds of cards the decks have, 8 of each.
    kinds: u32,
    /// How many cards the players start with.
    hand: u32,
    salts: u64,
    runs: Vec<Secrets>,
    /// How many questions the effect asks player 1 before the one at which the match waits.
    asks: usize,
    /// At which question the match waits inside the resolution.
    moment: Moment,
}

/// Whether the match waits inside the resolution or after it, and whether the source is a spell
/// or an ability, which moves nothing.
const CELLS: [(bool, bool); 4] = [(true, false), (true, true), (false, false), (false, true)];

fn foe() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}

fn foes(zone: &str) -> Value {
    json!({"zones": [zone], "pred": "OWNED_BY", "player": foe()})
}

/// The top `n` cards of player 2's library.
fn top(n: u32) -> Value {
    let mut objects = foes("LIBRARY");
    objects["count"] = json!({"LITERAL": n});
    objects["ordering"] = json!({"by": "ZONE_POSITION", "direction": "ASC"});
    objects
}

/// Shows `objects` to player 1.
fn look(objects: &Value) -> Value {
    json!({"op": "REVEAL", "to": you(), "objects": objects})
}

/// Player 2 puts one of `objects` on the top or bottom of their library, in secret.
fn one_to(position: &str, objects: &Value) -> Value {
    json!({"op": "MOVE", "toZone": "LIBRARY", "position": position, "objects": objects,
        "choice": {"kind": "OBJECTS", "chooser": foe(),
            "min": {"LITERAL": 1}, "max": {"LITERAL": 1}}})
}

/// Player 2 puts the top `n` cards of their library back in any order (CR 401.4).
fn reorder(n: u32) -> Value {
    json!({"op": "MOVE", "toZone": "LIBRARY", "position": "TOP", "objects": top(n)})
}

fn search(zone: &str) -> Value {
    json!({"op": "SEARCH_LIBRARY", "player": foe(), "count": {"LITERAL": 1}, "toZone": zone,
        "selector": {"zones": ["LIBRARY"]}})
}

/// Player 2 shuffles and draws a card. Player 1 then identifies no card of the library.
fn shuffle_and_draw() -> [Value; 2] {
    [
        json!({"op": "SHUFFLE", "player": foe()}),
        json!({"op": "DRAW", "player": foe(), "count": {"LITERAL": 1}}),
    ]
}

fn row(name: &'static str, earlier: Earlier, effect: Vec<Value>, runs: Vec<Secrets>) -> Row {
    let asks = effect.iter().filter(|op| op["op"] == "MAY").count();
    Row {
        name,
        earlier,
        effect,
        kinds: 2,
        hand: 5,
        salts: 8,
        runs,
        asks,
        moment: Moment::Moved,
    }
}

impl Row {
    fn kinds(mut self, kinds: u32) -> Row {
        self.kinds = kinds;
        self
    }

    fn hand(mut self, hand: u32) -> Row {
        self.hand = hand;
        self
    }

    fn salts(mut self, salts: u64) -> Row {
        self.salts = salts;
        self
    }

    fn moment(mut self, moment: Moment) -> Row {
        self.moment = moment;
        self
    }
}

/// Rows in which player 1 sees cards, and then a secret move or pick is made among them.
fn rows_seen_before_a_pick() -> Vec<Row> {
    use Earlier::{Deal, Nothing, Order};
    let hand = foes("HAND");
    let library = foes("LIBRARY");
    let look_put = || vec![look(&hand), one_to("TOP", &hand)];
    let look_find = || vec![look(&library), search("HAND")];
    let order = vec![look(&top(2)), reorder(2)];
    let one = vec![look(&top(2)), one_to("TOP", &top(2))];
    vec![
        row("look at the top 2, reorder them", Nothing, order, later(2)),
        row("look at the top 2, one on top", Nothing, one, later(2)).salts(24),
        row(
            "look at a hand, one card on top",
            Nothing,
            look_put(),
            later(5),
        ),
        row(
            "look at a hand of 3, one card on top",
            Nothing,
            look_put(),
            later(3),
        )
        .hand(3),
        row(
            "look at a hand of 4 kinds, one card on top",
            Nothing,
            look_put(),
            later(5),
        )
        .kinds(4),
        row(
            "another deal, look at a hand, one card on top",
            Deal,
            look_put(),
            first(6),
        )
        .kinds(3),
        row("look at a library, search", Nothing, look_find(), later(5)),
        row(
            "look at a library, search with a hand of 3",
            Nothing,
            look_find(),
            later(3),
        )
        .hand(3),
        row(
            "another deal, look at a library, search",
            Deal,
            look_find(),
            first(6),
        )
        .kinds(3),
        row(
            "another order, look at a library, search",
            Order(5),
            look_find(),
            first(5),
        )
        .hand(3),
    ]
}

/// Rows in which player 1 sees cards that they can't identify any more at the end.
fn rows_seen_and_lost() -> Vec<Row> {
    use Earlier::{Deal, Nothing, Order};
    let ask = || may(gain(1));
    let hand = foes("HAND");
    let lost = |mut effect: Vec<Value>| {
        effect.extend(shuffle_and_draw());
        effect
    };
    let [shuffle, _] = shuffle_and_draw();
    let n1 = lost(vec![reorder(5), look(&top(1)), ask()]);
    let n2 = lost(vec![one_to("TOP", &hand), look(&top(1)), ask()]);
    let n3 = lost(vec![shuffle, look(&top(1)), ask()]);
    let n4 = lost(vec![look(&top(5)), ask()]);
    let n6 = vec![look(&top(1)), search("HAND")];
    let n8 = lost(vec![look(&top(1)), ask()]);
    let n10 = lost(vec![look(&top(1)), one_to("TOP", &hand)]);
    let m1 = lost(vec![one_to("BOTTOM", &hand), look(&top(1)), ask()]);
    let o1 = lost(vec![one_to("BOTTOM", &hand), look(&top(5)), ask()]);
    let bottom = one_to("BOTTOM", &hand);
    let o2 = vec![bottom.clone(), look(&hand), ask(), bottom];
    let mut rows = vec![
        row("secret order, look at the top card", Nothing, n1, later(5)),
        row("hand card on top, look at it", Nothing, n2, later(5)),
        row("shuffle, look at the top card", Order(5), n3, first(5)),
        row("look at the top 5", Order(5), n4, first(5)).kinds(4),
        row("look at the top card, search", Order(5), n6, first(5)),
        row("look at the top card", Order(5), n8.clone(), first(5)),
        row("another deal, look at the top card", Deal, n8, first(6)).kinds(3),
        row(
            "look at the top card, hand card on it",
            Order(5),
            n10,
            first(5),
        ),
        // The same card is picked, and then another copy of a card is shown.
        row(
            "hand card to the bottom, look at the top",
            Order(5),
            m1,
            first(5),
        ),
        // Then the same cards are shown in another order.
        row(
            "hand card to the bottom, look at the top 5",
            Order(5),
            o1,
            first(5),
        )
        .salts(16),
        row(
            "hand card to the bottom, look at the hand",
            Deal,
            o2,
            first(6),
        )
        .kinds(3),
    ];
    // What player 1 knows at the end, and what lies in public zones.
    rows.extend([discarded(), discarded().kinds(4)]);
    let revealed = revealed_on_the_library(1).into_iter();
    rows.extend(revealed);
    rows.extend(random_after_a_pick());
    rows
}

/// Rows in which the sample keeps something of the match (#454, #476).
fn rows_kept_by_a_sample() -> Vec<Row> {
    use Earlier::{Nothing, Order, Pick, Shown};
    let hand = foes("HAND");
    let [_, draw] = shuffle_and_draw();
    let two = vec![one_to("TOP", &hand), look(&foes("LIBRARY"))];
    let mut stays = one_to("TOP", &hand);
    stays["choice"]["hidden"] = json!(true);
    let stays = json!({"op": "REVEAL", "to": foe(), "objects": hand, "choice": stays["choice"]});
    let copy = vec![one_to("BOTTOM", &hand), look(&top(1))];
    let mut rows = vec![
        row(
            "two hand cards on top, look at a library",
            Pick,
            two,
            first(2),
        )
        .kinds(4),
        row(
            "search to the battlefield",
            Order(5),
            vec![search("BATTLEFIELD")],
            first(5),
        )
        .kinds(4),
        row(
            "a hand card shown to its owner's side",
            Shown,
            vec![],
            first(5),
        )
        .kinds(4),
        // #476 case 4. It told the pick after the resolution, too, until such forks were refused.
        row(
            "hidden pick that stays, look at the hand",
            Nothing,
            vec![stays, look(&hand)],
            later(5),
        )
        .kinds(4),
        row("draw", Order(60), vec![draw], first(2)).kinds(4),
        // Which copy of the card player 1 still identifies.
        row(
            "look at the top card, know it",
            Order(5),
            vec![look(&top(1))],
            first(5),
        ),
        row(
            "hand card to the bottom, look at the top card, know it",
            Order(5),
            copy,
            first(5),
        ),
    ];
    for kinds in [1, 2, 4] {
        rows.extend(picked_from_a_hand_seen_while_open(kinds));
    }
    for kinds in [2, 4] {
        let revealed = revealed_on_the_library(kinds).into_iter();
        rows.extend(revealed);
    }
    rows
}

/// Player 1 sees the hand, and one card of it is discarded. The graveyard is public (CR 400.2), so
/// player 1 may know which card it is as soon as it is there, although their view shows it only
/// when the resolution ends.
fn discarded() -> Row {
    let hand = foes("HAND");
    let mut discard = one_to("TOP", &hand);
    discard["toZone"] = json!("GRAVEYARD");
    let effect = vec![look(&hand), discard];
    let name = "look at a hand, one card discarded";
    row(name, Earlier::Nothing, effect, later(5))
}

/// A card goes from the hand on the library, or a hidden choice puts it there, and player 1 then
/// sees it: they know what it is, but not which of several equal cards.
fn revealed_on_the_library(kinds: u32) -> Vec<Row> {
    let put = one_to("TOP", &foes("HAND"));
    let mut hidden = put.clone();
    hidden["choice"]["hidden"] = json!(true);
    let rows = [
        ("hand card on top, know it", put),
        ("hidden choice of a hand card on top, know it", hidden),
    ];
    rows.map(|(name, op)| {
        let effect = vec![op, look(&top(1))];
        row(name, Earlier::Nothing, effect, later(5)).kinds(kinds)
    })
    .into()
}

/// Player 2 picks a card from a hand that player 1 saw while it was open, or of which one card is
/// still revealed. The hand is a hidden zone (CR 402.3), so it is known which cards it has, but not
/// which of several equal copies was picked.
fn picked_from_a_hand_seen_while_open(kinds: u32) -> Vec<Row> {
    let put = one_to("TOP", &foes("HAND"));
    let mut stays = put["choice"].clone();
    stays["hidden"] = json!(true);
    let hand = foes("HAND");
    let stays = json!({"op": "REVEAL", "to": foe(), "objects": hand, "choice": stays});
    let effects = [vec![put.clone()], vec![put, look(&top(1))], vec![stays]];
    let earlier = [
        ("a hand that was open", Earlier::Controlled),
        ("a hand with a revealed card", Earlier::KeepsRevealed),
    ];
    let rows = earlier.into_iter().flat_map(|(name, earlier)| {
        let shown = [false, true, false];
        let effects = effects.clone().into_iter().zip(shown);
        effects.map(move |(effect, shown)| {
            let row = row(name, earlier, effect, later(5)).kinds(kinds);
            match (shown, kinds) {
                // The sample keeps that player 2 knows the card that they picked.
                (false, _) => row,
                (true, 1) => row,
                (true, _) => row,
            }
        })
    });
    rows.collect()
}

/// A random result after a secret pick depends on the pick. It is in a public zone.
fn random_after_a_pick() -> Vec<Row> {
    let effect = vec![one_to("TOP", &foes("HAND")), discards_at_random()];
    let name = "hand card on top, a random card discarded";
    [1, 2, 4]
        .map(|kinds| row(name, Earlier::Nothing, effect.clone(), later(5)).kinds(kinds))
        .into()
}

/// [`discarded`], but the picked card has not moved yet.
fn picked_but_not_moved() -> Vec<Row> {
    let effect = vec![
        look(&foes("HAND")),
        json!({"op": "DISCARD", "player": foe(), "count": {"LITERAL": 1}}),
    ];
    let rows = [
        (
            "look at a hand, the next player still picks",
            Moment::NextPick,
        ),
        ("look at a hand, the discard is replaced", Moment::Replaced),
    ];
    let row = |(name, moment)| row(name, Earlier::Nothing, effect.clone(), later(5)).moment(moment);
    let kinds = |row: Row| {
        [2, 4].map(|kinds| Row {
            kinds,
            ..row.clone()
        })
    };
    rows.into_iter().map(row).flat_map(kinds).collect()
}

/// [`discarded`], but the card stays hidden: it goes on the library or stays in the hand.
fn picked_but_hidden() -> Vec<Row> {
    let hand = foes("HAND");
    let put = one_to("TOP", &hand);
    let mut choice = put["choice"].clone();
    choice["hidden"] = json!(true);
    let stays = json!({"op": "REVEAL", "to": foe(), "objects": hand, "choice": choice});
    let rows = [
        ("look at a hand, an equal card on top", put),
        ("look at a hand, an equal card stays", stays),
    ];
    rows.map(|(name, op)| {
        let effect = vec![look(&hand), op];
        row(name, Earlier::Nothing, effect, later(3)).hand(3)
    })
    .into()
}

/// Matches with another secret decision while the source resolves.
fn later(count: usize) -> Vec<Secrets> {
    (0..count).map(|n| (0, n)).collect()
}

/// Matches with another variant of [`Earlier`].
fn first(count: usize) -> Vec<Secrets> {
    (0..count).map(|n| (n, 0)).collect()
}

/// What player 1 observes at the current question: their view and events, the cards that an
/// unfinished resolution lets them identify, and who is asked for what.
fn observes(t: &Table) -> Value {
    let q = t.question();
    let own = (q.chooser == P1).then_some(&q.payload);
    let mut out = json!([
        seen(t),
        format!("{:?} {:?} {own:?}", q.chooser, q.choice_type)
    ]);
    let asked = t.session().chunk.as_ref().and_then(Chunk::pending);
    if let Some(now) = asked.and_then(|q| t.live().unfinished(q)) {
        let known = now.zones.all_object_ids().into_iter().map(|id| {
            let o = now.zones.object(id).unwrap();
            let known = now.knowledge.can_identify(&now.zones, P1, id).unwrap();
            let name = known.then(|| &t.live().printed_card(o.card).unwrap().card_def_id);
            let public = o.zone.kind().is_public() || o.zone == ZoneId::Hand(P1);
            // Elsewhere it is only known which cards are in the zone, not which copy is which.
            let public = public && !o.face_down;
            format!("{:?} {:?} {name:?}", o.zone, public.then_some((id, o.card)))
        });
        let known: BTreeSet<(String, usize)> = known
            .fold(BTreeMap::new(), |mut all, card| {
                *all.entry(card).or_insert(0) += 1;
                all
            })
            .into_iter()
            .collect();
        out.as_array_mut().unwrap().push(json!(known));
    }
    out
}

/// The match of `row` with these secrets, and everything that player 1 observed in it.
fn play(row: &Row, (first, second): Secrets, inside: bool, by_spell: bool) -> (Table, Vec<Value>) {
    const EARLIER: &str = "test.live_earlier";
    const AWAY: &str = "test.live_away";
    const CONTROL: &str = "test.live_control";
    let ability = |id: &str, effect: Value| {
        let mut ability = activated("x", json!(null));
        ability["effect"] = effect;
        card(id, "Artifact", json!([ability]))
    };
    let exiles = |id: &str| {
        json!({"kind": "REPLACEMENT", "abilityId": id, "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "ZONE_CHANGE", "filters": {"to": "GRAVEYARD"}, "affected":
                {"zones": ["HAND"], "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]})
    };
    let on_gain = |id: &str| {
        json!({"kind": "TRIGGERED", "abilityId": id, "effect": [draws_nothing()],
            "trigger": {"mode": "EVENT", "event": {"kind": "LIFE_GAINED", "subject": you()}}})
    };
    let mut effect = row.effect.clone();
    effect.push(gain(1));
    if inside {
        effect.push(may(gain(1)));
    }
    let before = match row.earlier {
        Earlier::Order(n) => reorder(n),
        _ => one_to("TOP", &foes("HAND")),
    };
    let main: Vec<_> = (0..row.kinds)
        .map(|n| card(&format!("test.live_kind_{n}"), "Artifact", json!([])))
        .collect();
    let others = [
        card(OTHER, "Artifact", json!([on_gain("a"), on_gain("b")])),
        ability(EARLIER, json!([before])),
        ability(UNIT, json!(effect)),
        spell(SPELL, json!(effect)),
        card(AWAY, "Artifact", json!([exiles("a"), exiles("b")])),
        ability(
            CONTROL,
            json!([native("native.turn.control_player", json!({"player": 2}))]),
        ),
    ];
    let deck = |mut variant: usize| {
        // Its number in the factorial system.
        let mut left: Vec<_> = main.iter().map(|d| &d.card_def_id).collect();
        let mut deck = deck_of(left.remove(variant % left.len()), 8);
        variant /= main.len();
        while !left.is_empty() {
            let name = left.remove(variant % left.len());
            variant /= left.len() + 1;
            deck.main.extend(deck_of(name, 8).main);
        }
        deck
    };
    let seats = 2 + u8::from(row.moment == Moment::NextPick);
    let mut t = Table::with(&main, &others, seats, |c| {
        c.format.starting_hand_size = row.hand;
        let theirs = if row.earlier == Earlier::Deal {
            first
        } else {
            0
        };
        c.decks = vec![deck(0), deck(theirs)];
        c.decks.resize_with(usize::from(seats), || deck(0));
        if by_spell {
            c.decks[0].main.extend(deck_of(SPELL, 40).main);
        }
    });
    if !inside {
        t.spawn(OTHER, P1);
    }
    if !by_spell {
        t.spawn(UNIT, P1);
    }
    if row.moment == Moment::Replaced {
        t.spawn(AWAY, P1);
    }
    if row.earlier == Earlier::Shown {
        let object = t.live().zones.contents(ZoneId::Hand(P2))[first];
        let viewers = vec![P2];
        t.sandbox(SandboxCommand::RevealTo { object, viewers }, false);
    }
    if row.earlier == Earlier::Controlled {
        t.spawn(CONTROL, P1);
        t.act(P1, CONTROL, Some("x"));
        let turn = |t: &Table| t.live().game.turn().turn_number();
        let sees = |t: &Table| t.live().play.control.viewing_players(P1).contains(&P2);
        t.pass_until(|t, q| is_priority(q) && turn(t) == 2);
        assert!(sees(&t));
        t.pass_until(|t, q| {
            let main = seen(t).0["turnInfo"]["phase"] == "PRECOMBAT_MAIN";
            is_priority(q) && turn(t) == 3 && main
        });
        assert!(!sees(&t));
    }
    if row.earlier == Earlier::KeepsRevealed {
        let live = &mut t.e.sessions.get_mut(&t.id).unwrap().live;
        let object = live.zones.contents(ZoneId::Hand(P2))[0];
        let until = crate::knowledge::RevealedUntil::UpkeepEnds;
        let knowledge = &mut live.play.knowledge;
        knowledge.reveal_until(&live.zones, object, until).unwrap();
    }
    let mut observed = Vec::new();
    let mut resolve = |t: &mut Table, secret: usize, stop: &dyn Fn(&Table, &Q) -> bool| {
        for _ in 0..40 {
            observed.push(observes(t));
            let q = t.question();
            if stop(t, &q) {
                return;
            }
            t.answer(match &q.payload {
                ChoicePayload::SelectObjectsFromZone { candidates } => R::SubmitObjectSelection {
                    objects: candidates[secret..][..q.min.max(1) as usize].to_vec(),
                },
                ChoicePayload::OrderCards { cards, .. } => {
                    let mut top = cards.clone();
                    // Two cards have two orders, more cards also the reverse of the first.
                    if secret == 1 {
                        top.reverse();
                    } else {
                        top.rotate_left(secret.min(cards.len()));
                    }
                    R::SubmitOrdering {
                        top,
                        bottom: vec![],
                        graveyard: vec![],
                    }
                }
                _ => usual(&q),
            });
        }
        panic!("not reached: {:?}", t.question());
    };
    if matches!(row.earlier, Earlier::Order(_) | Earlier::Pick) {
        t.spawn(EARLIER, P1);
        t.act(P1, EARLIER, Some("x"));
        resolve(&mut t, first, &|t, q| {
            is_priority(q) && q.chooser == P1 && t.stack().is_empty()
        });
    }
    if by_spell {
        t.act(P1, SPELL, None);
    } else {
        t.act(P1, UNIT, Some("x"));
    }
    let asked = std::cell::Cell::new(0);
    resolve(&mut t, second, &|_, q| {
        if q.chooser == P1 && asks(q, &R::Yes) {
            asked.set(asked.get() + 1);
        }
        match row.moment {
            _ if !inside => q.choice_type == ChoiceType::OrderSimultaneousTriggers,
            Moment::Moved => asked.get() > row.asks,
            Moment::NextPick => {
                q.chooser == P3 && matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. })
            }
            Moment::Replaced => q.choice_type == ChoiceType::ChooseReplacementEffect,
        }
    });
    (t, observed)
}

/// The part `open-action` of the match checkpoint.
fn open_part(t: &Table) -> Vec<u8> {
    let mut out = Vec::new();
    t.live().play.encode_open(&mut out);
    out
}

/// REQ-API-004, REQ-CORE-004, CR 400.2, 401.2, 402.3. Matches that player 1 can't tell apart
/// have, in their forks for player 1, the same part `open-action` of the checkpoint, although
/// player 2 picked other cards or ordered them in another way. The checkpoints of the matches
/// themselves differ. What else of a fork can differ is what its sample keeps (#454, #476).
#[test]
fn req_api_004_open_action_of_a_fork_is_the_same_whatever_was_secret() {
    let mut rows = rows_seen_before_a_pick();
    rows.extend(rows_seen_and_lost());
    rows.extend(rows_kept_by_a_sample());
    rows.extend([picked_but_not_moved(), picked_but_hidden()].concat());
    let (mut compared, mut real) = (0, 0);
    for row in rows {
        for (inside, by_spell) in CELLS {
            if !inside && row.moment != Moment::Moved {
                continue;
            }
            let at = format!("{} inside {inside} by a spell {by_spell}", row.name);
            let mut groups: Vec<(Vec<Value>, Vec<Table>)> = Vec::new();
            for &secrets in &row.runs {
                let (t, observed) = play(&row, secrets, inside, by_spell);
                match groups.iter_mut().find(|(o, _)| *o == observed) {
                    Some((_, tables)) => tables.push(t),
                    None => groups.push((observed, vec![t])),
                }
            }
            for (_, tables) in &mut groups {
                let parts: BTreeSet<_> = tables.iter().map(open_part).collect();
                real += parts.len() - 1;
                for salt in 0..row.salts.min(4) {
                    let forks = tables.iter_mut();
                    let parts: Vec<_> = forks
                        .filter_map(|t| sampled_as(t, salt, open_part))
                        .collect();
                    compared += parts.len();
                    assert!(parts.iter().all(|part| *part == parts[0]), "{at} {salt}");
                }
            }
        }
    }
    assert!(compared > 2000 && real > 300, "{compared} {real}");
}

/// Two picks of player 2, `pick` and later one in the fork, each followed by a question of
/// player 1. The match waits at the first of these. `hidden` picks don't tell how many cards.
fn two_picks(objects: &Value, hidden: bool, pick: &[usize]) -> Table {
    let mut op = one_to("BOTTOM", objects);
    op["choice"]["hidden"] = json!(hidden);
    if hidden {
        // Nothing moves, so that no order is asked for.
        op["choice"]["max"] = json!({"LITERAL": 2});
        op = json!({"op": "REVEAL", "to": foe(), "objects": objects, "choice": op["choice"]});
    }
    let effect = json!([op, may(gain(1)), op, may(gain(2))]);
    let main = [spell(SPELL, effect), permanent(json!([]))];
    let mut t = Table::with(&main, &[], 2, |c| c.format.starting_hand_size = 6);
    for _ in 0..4 {
        t.spawn(UNIT, P2);
    }
    t.act(P1, SPELL, None);
    pick_of(&mut t, pick);
    t
}

/// Player 2 picks these of the offered cards, and orders them if asked. Player 1 is asked next.
fn pick_of(t: &mut Table, pick: &[usize]) {
    t.pass_until(|_, q| matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. }));
    let offered = offered(&t.question());
    let objects = pick.iter().map(|&n| offered[n]).collect();
    t.answer(R::SubmitObjectSelection { objects });
    t.pass_until(|_, q| q.chooser == P1 && asks(q, &R::Yes));
}

/// The first salt with which each of these matches gives a fork for player 1.
fn common_salt(matches: &mut [Table]) -> u64 {
    let mut salts = 0..40;
    let given = salts.find(|&salt| {
        let mut all = matches.iter_mut();
        all.all(|t| sampled_as(t, salt, |_| ()).is_some())
    });
    given.unwrap()
}

/// Puts `t` into its fork for player 1.
fn into_fork(t: &mut Table, salt: u64) {
    let options = ForkOptions {
        determinize_for: Some(P1),
        fork_salt: Some(salt),
        ..Default::default()
    };
    t.id = t.e.fork_match(t.id, options).unwrap();
}

/// Puts `t` into its fork for `viewer`.
fn into_fork_for(t: &mut Table, viewer: PlayerId) {
    assert!(try_fork(t, viewer, 3));
}

/// Puts `t` into the copy that its save restores, and checks that both are the same.
fn into_restored(t: &mut Table) {
    let both = |t: &Table| (open_part(t), t.session().match_checkpoint());
    let before = both(t);
    t.id = t.e.deserialize_state(&t.save(t.id)).unwrap();
    assert_eq!(both(t), before);
}

fn gain_life(t: &mut Table, settle: bool) {
    let life = SandboxCommand::MutatePlayer {
        player: P1,
        mutations: vec![PlayerMutation::SetLife(t.life(P1) + 5)],
    };
    t.sandbox(life, settle);
}

/// REQ-API-004, REQ-CORE-004, CR 400.2, 402.3. The fork says that player 2 picked, not what or how
/// many, also when they picked among cards that everyone sees. What they pick in the fork is told.
/// This stays so in a restored fork, and after sandbox edits with or without a new run. The match
/// itself tells every pick.
#[test]
fn req_api_004_secret_picks_stay_out_of_the_checkpoint_of_a_fork() {
    let edits: [&dyn Fn(&mut Table); 5] = [
        &|_| (),
        &into_restored,
        &|t| gain_life(t, false),
        &|t| gain_life(t, true),
        &|t| {
            gain_life(t, true);
            into_restored(t);
            gain_life(t, false);
        },
    ];
    let yard = json!({"zones": ["BATTLEFIELD"], "pred": "OWNED_BY", "player": foe()});
    for (objects, hidden) in [
        (foes("HAND"), false),
        (foes("HAND"), true),
        (yard.clone(), true),
        (yard, false),
    ] {
        for (n, edit) in edits.iter().enumerate() {
            let at = format!("{objects} {hidden} edit {n}");
            // Before the fork's own pick, and after two different ones.
            let (mut before, mut real) = (BTreeSet::new(), BTreeSet::new());
            let mut after: BTreeMap<usize, BTreeSet<Vec<u8>>> = BTreeMap::new();
            let picks: &[&[usize]] = if hidden {
                &[&[0], &[1], &[1, 2]]
            } else {
                &[&[0], &[1]]
            };
            let built = picks.iter().map(|pick| two_picks(&objects, hidden, pick));
            let salt = common_salt(&mut built.collect::<Vec<_>>());
            for pick in picks {
                for own in [0, 1] {
                    let mut t = two_picks(&objects, hidden, pick);
                    real.insert(open_part(&t));
                    into_fork(&mut t, salt);
                    edit(&mut t);
                    before.insert(open_part(&t));
                    t.answer(R::Yes);
                    pick_of(&mut t, &[own]);
                    let told = after.entry(own).or_default();
                    told.insert(open_part(&t));
                    if n == 0 {
                        // Now the answers behind the edit are of both kinds.
                        gain_life(&mut t, true);
                        told.insert(open_part(&t));
                    } else if n < 3 {
                        edit(&mut t);
                        told.insert(open_part(&t));
                    }
                    into_restored(&mut t);
                }
            }
            assert_eq!(real.len(), picks.len(), "{at}");
            assert_eq!(before.len(), 1, "{at}");
            assert!(
                after[&0].is_disjoint(&after[&1]),
                "{at}: the fork's own pick"
            );
        }
    }
}

/// REQ-API-004, REQ-NFR-006. An edit in a fork that itself asks something interrupts the answers
/// given in the match. They stay out while it asks and after it, and its own answer is told.
#[test]
fn req_api_004_secret_picks_stay_out_while_an_edit_asks() {
    // The edit is made in the fork, or already in the match.
    let run = |in_fork: bool, salt: u64, pick: usize, own: bool| {
        let mut t = two_picks(&foes("HAND"), false, &[pick]);
        if in_fork {
            into_fork(&mut t, salt);
        }
        let yard = t.live().zones.contents(ZoneId::Battlefield);
        let object = yard[0];
        let pause = json!({"abilityId": "pause", "kind": "REPLACEMENT", "optional": true,
            "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
                "filters": {"to": "GRAVEYARD"}},
            "replaceWith": [{"op": "SKIP"}]});
        let inject = SandboxCommand::InjectReplacementEffect {
            node: pause,
            controller: P2,
            source: Some(object),
        };
        t.sandbox(inject, false);
        let command = SandboxCommand::MoveObject {
            object,
            to: ZoneId::Graveyard(P2),
            position: Position::Top,
            bypass_replacements: false,
            bypass_triggers: false,
        };
        t.sandbox(command, false);
        assert_eq!(t.question().chooser, P2);
        if !in_fork {
            into_fork(&mut t, salt);
        }
        into_restored(&mut t);
        let asked = open_part(&t);
        t.answer(yes_or_no(own));
        assert!(t.question().chooser == P1 && asks(&t.question(), &R::Yes));
        into_restored(&mut t);
        // The own answer is before the decision from which the action starts again, so the state
        // has what came of it.
        (
            asked,
            open_part(&t),
            t.live().zones.object(object).is_some(),
        )
    };
    let picks = [0, 1].map(|n| two_picks(&foes("HAND"), false, &[n]));
    let salt = common_salt(&mut { picks });
    for in_fork in [true, false] {
        let run = |pick, own| run(in_fork, salt, pick, own);
        let [a, b, c] = [run(0, true), run(1, true), run(1, false)];
        assert_eq!(a, b, "{in_fork}");
        assert_eq!(b.0, c.0, "{in_fork}");
        assert_ne!(b.2, c.2, "{in_fork}");
    }
}

/// REQ-API-004, REQ-CORE-004, CR 730.1a. In a child game the checkpoint of a fork says only that
/// there is a game around it. When the child has ended, that game still doesn't tell the pick, and
/// neither does one that is started in the fork.
#[test]
fn req_api_004_secret_picks_stay_out_of_the_parent_of_a_fork() {
    for what in [Secretly::Finds, Secretly::PutsBack] {
        let salt = common_salt(&mut [0, 1].map(|n| secretly(what, Some(n), true, false)));
        let mut ends = BTreeSet::new();
        let mut parents = BTreeSet::new();
        for index in [0, 1] {
            let mut t = secretly(what, Some(index), true, false);
            let real = t.session().parents[0].checkpoint;
            assert!(parents.insert(real), "{what:?}");
            into_fork(&mut t, salt);
            into_restored(&mut t);
            let marker = sha256(b"fineprint-sampled-parent");
            assert_eq!(t.session().parents[0].checkpoint, marker);
            let mut bytes = checkpoint_bytes(t.live(), None, true);
            bytes.extend_from_slice(b"subgame-parent");
            bytes.extend_from_slice(marker.as_bytes());
            assert_eq!(
                t.session().match_checkpoint(),
                format!("0x{}", sha256(&bytes).to_hex())
            );
            t.e.concede(t.id, P2).unwrap();
            assert!(asks(&t.question(), &R::Yes));
            into_restored(&mut t);
            ends.insert(open_part(&t));
        }
        assert_eq!(ends.len(), 1, "{what:?}");
    }
}

/// REQ-API-004, CR 702.106a. A name that another player chose in secret before the game is
/// sampled, and the checkpoint of the fork says only that they chose one.
#[test]
fn req_api_004_secret_name_stays_out_of_the_checkpoint_of_a_fork() {
    const AGENDA: &str = "test.live_agenda";
    let mut agenda = permanent(json!([
        {"kind": "KEYWORD", "abilityId": "agenda", "keyword": "HIDDEN_AGENDA"}]));
    agenda.card_def_id = AGENDA.into();
    agenda.layout = fineprint_dsl::card::LayoutBehavior::Intrigue;
    let face = &mut agenda.faces[0];
    face.name = AGENDA.into();
    face.card_types = vec!["Intrigue".into()];
    face.subtypes.clear();
    (face.power, face.toughness, face.mana_cost) = (None, None, None);
    let mut e = engine();
    let report = e.register_card_definitions(vec![agenda.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.format_id = "intrigue".into();
    c.format.deck.max_sideboard = 5;
    c.format.deck_lists_open = true;
    for deck in &mut c.decks {
        deck.sideboard = deck_of(AGENDA, 1).main;
    }
    let id = e.create_match(c, 23).unwrap();
    let mut t = Table { e, id };
    let names: Vec<_> = t.live().agenda_names().into_iter().take(2).collect();
    let mut parts = BTreeSet::new();
    let mut sampled = BTreeSet::new();
    let mut real = BTreeSet::new();
    let start = t.id;
    for name in names {
        t.id = t.e.deserialize_state(&t.save(start)).unwrap();
        assert_eq!(t.question().chooser, P1);
        t.answer(R::SubmitCardName { name });
        assert_eq!(t.question().chooser, P2);
        real.insert(open_part(&t));
        let of_match = t.id;
        for salt in 0..20 {
            let options = ForkOptions {
                determinize_for: Some(P2),
                fork_salt: Some(salt),
                ..Default::default()
            };
            t.id = t.e.fork_match(of_match, options).unwrap();
            sampled.insert(format!(
                "{:?}",
                t.session().chunk.as_ref().unwrap().answers()
            ));
            parts.insert(open_part(&t));
            t.id = of_match;
        }
    }
    assert_eq!(real.len(), 2);
    assert!(sampled.len() > 1, "{sampled:?}");
    assert_eq!(parts.len(), 1);
}

/// REQ-API-004. The viewer's own answers are told, and of a fork of a fork neither viewer is told
/// what they didn't see.
#[test]
fn req_api_004_fork_of_a_fork_keeps_both_viewers_from_secret_picks() {
    let run = |pick: usize, viewers: &[PlayerId]| {
        let mut t = two_picks(&foes("HAND"), false, &[pick]);
        for &viewer in viewers {
            t.id = t.fork(Some(viewer));
        }
        open_part(&t)
    };
    for (viewers, told) in [
        (&[P2][..], true),
        (&[P1], false),
        (&[P2, P2], true),
        (&[P1, P2], false),
        (&[P2, P1], false),
    ] {
        assert_eq!(run(0, viewers) != run(1, viewers), told, "{viewers:?}");
    }
}

/// A permanent whose controller chooses a creature type as it enters.
fn enters_with_a_type(hidden: bool) -> CardDefinitionDSL {
    permanent(json!([{"kind": "REPLACEMENT", "abilityId": "as",
        "match": {"event": "ENTERS", "affected": {"ref": "SELF"}},
        "replaceWith": [{"op": "CHOOSE", "store": "k",
            "choice": {"chooser": you(), "kind": "CREATURE_TYPE", "hidden": hidden}}]}]))
}

/// `voters` vote on a mode or on yes or no.
fn vote(voters: &Value, kind: &str, hidden: bool) -> Value {
    let mut choice = json!({"chooser": you(), "kind": kind, "hidden": hidden});
    if kind == "MODE" {
        choice["candidates"] = json!({"ENUM": ["n", "s"]});
    }
    json!({"op": "VOTE", "voters": voters, "store": "v", "choice": choice})
}

/// Answers the next `count` questions that aren't about priority. A unit is picked, and any other
/// question gets its first or its second answer. Returns whether the last question was hidden.
/// Player 1 is asked next whether they gain life.
fn give(t: &mut Table, count: usize, second: bool) -> bool {
    let mut hidden = false;
    for _ in 0..count {
        t.pass_until(|_, q| !is_priority(q));
        let q = t.question();
        hidden = q.hidden;
        let answer = match &q.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                let w = t.live();
                let unit = |id: &&ObjectId| {
                    w.defs[&w.zones.object(**id).unwrap().card].card_def_id == UNIT
                };
                let object = *candidates.iter().find(unit).unwrap();
                R::SubmitObjectSelection {
                    objects: vec![object],
                }
            }
            ChoicePayload::ChooseOptionOrValue {
                allowed: AllowedValues::Texts(all),
                ..
            } => R::SubmitChoiceValue {
                value: ChoiceValue::Text(all[usize::from(second)].clone()),
            },
            ChoicePayload::ChooseModes { .. } => R::SelectModes {
                modes: vec![second.into()],
            },
            _ => yes_or_no(second),
        };
        t.answer(answer);
    }
    t.pass_until(|_, q| !is_priority(q));
    assert!(t.question().chooser == P1 && asks(&t.question(), &R::Yes));
    hidden
}

/// Puts `t` into its fork for `viewer`, if there is one with this salt.
fn try_fork(t: &mut Table, viewer: PlayerId, salt: u64) -> bool {
    let options = ForkOptions {
        determinize_for: Some(viewer),
        fork_salt: Some(salt),
        ..Default::default()
    };
    let fork = t.e.fork_match(t.id, options);
    fork.map(|id| t.id = id).is_ok()
}

/// REQ-API-004, REQ-NFR-006, CR 608.2d, 614.12a. A mode, a "may", a vote and a creature type
/// chosen as a permanent enters, asked openly or hidden. Before the action ends no view and no
/// event has the answer. So the fork for the other player says only that it was given and by whom.
/// The fork for the one who gave it tells it, and any fork tells the answers given in itself. The
/// match tells them all.
#[test]
fn req_api_004_answers_of_another_player_stay_out_of_the_checkpoint_of_a_fork() {
    type Op = fn(&Value) -> Value;
    let mode: Op = |who| {
        json!({"op": "CHOOSE_MODE", "chooser": who, "min": 1, "max": 1,
            "modes": [{"id": "a", "effect": [gain(1)]}, {"id": "b", "effect": [gain(5)]}]})
    };
    let may_gain: Op = |who| json!({"op": "MAY", "player": who, "body": [gain(3)]});
    let enter: Op = |who| {
        json!({"op": "MOVE", "toZone": "BATTLEFIELD",
            "objects": {"zones": ["HAND"], "pred": "OWNED_BY", "player": who},
            "choice": {"kind": "OBJECTS", "chooser": who,
                "min": {"LITERAL": 1}, "max": {"LITERAL": 1}}})
    };
    // The questions before player 1 is asked, and whether the last of them is hidden. Only a vote
    // can be. The question for the type is asked openly even if its definition says otherwise
    // (#504), so nothing is asserted there.
    let cases: [(&str, Op, usize, Option<bool>); 8] = [
        ("mode", mode, 1, Some(false)),
        ("may", may_gain, 1, Some(false)),
        ("vote", |who| vote(who, "YES_NO", false), 1, Some(false)),
        (
            "hidden vote",
            |who| vote(who, "YES_NO", true),
            1,
            Some(true),
        ),
        (
            "vote on a mode",
            |who| vote(who, "MODE", false),
            1,
            Some(false),
        ),
        (
            "hidden vote on a mode",
            |who| vote(who, "MODE", true),
            1,
            Some(true),
        ),
        ("type", enter, 2, Some(false)),
        ("hidden type", enter, 2, None),
    ];
    for (name, op, count, hidden) in cases {
        for chooser in [P1, P2] {
            let who = if chooser == P1 { you() } else { foe() };
            let build = |second: bool| {
                let op = op(&who);
                let effect = json!([op, may(gain(1)), op, may(gain(1))]);
                let unit = enters_with_a_type(hidden.is_none());
                let main = [spell(SPELL, effect), unit];
                let mut t = Table::with(&main, &[], 2, |c| c.format.starting_hand_size = 8);
                t.act(P1, SPELL, None);
                let asked = give(&mut t, count, second);
                assert!(hidden.is_none_or(|hidden| asked == hidden), "{name}");
                t
            };
            let real = [false, true].map(|second| open_part(&build(second)));
            assert_ne!(real[0], real[1], "{name} {chooser:?}");
            for viewer in [P1, P2] {
                let at = format!("{name} of {chooser:?} for {viewer:?}");
                let forks = |salt, second| try_fork(&mut build(second), viewer, salt);
                let salt = (0..40).find(|&salt| forks(salt, false) && forks(salt, true));
                let salt = salt.unwrap_or_else(|| panic!("{at}: no fork"));
                let run = |second, own| {
                    let mut t = build(second);
                    assert!(try_fork(&mut t, viewer, salt));
                    into_restored(&mut t);
                    let before = open_part(&t);
                    t.answer(R::Yes);
                    give(&mut t, count, own);
                    into_restored(&mut t);
                    (before, open_part(&t))
                };
                let [a, b, c] = [run(false, false), run(true, false), run(true, true)];
                let told = viewer == chooser;
                assert_eq!(a.0 != b.0, told, "{at}");
                assert_eq!(b.0, c.0, "{at}");
                assert_ne!(b.1, c.1, "{at}: given in the fork");
                if !told && count == 1 {
                    // With a pick before the type, the forks have other cards.
                    assert_eq!(a.1, b.1, "{at}");
                }
            }
        }
    }
}

/// REQ-API-004, REQ-NFR-006. Players 2 and 3 vote, openly or in secret. A fork tells its viewer
/// their own vote only, and a fork of a fork tells no vote that one of the viewers didn't cast.
#[test]
fn req_api_004_fork_of_a_fork_tells_only_what_every_viewer_answered() {
    for hidden in [false, true] {
        let build = |votes: [bool; 2]| {
            let effect = json!([vote(&foe(), "YES_NO", hidden), may(gain(1))]);
            let mut t = Table::new(&[spell(SPELL, effect)], &[], 3);
            t.act(P1, SPELL, None);
            for (player, yes) in [P2, P3].into_iter().zip(votes) {
                t.pass_until(|_, q| !is_priority(q));
                assert_eq!(
                    (t.question().chooser, t.question().hidden),
                    (player, hidden)
                );
                t.answer(yes_or_no(yes));
            }
            t.pass_until(|_, q| q.chooser == P1 && asks(q, &R::Yes));
            t
        };
        let all = [[false, false], [false, true], [true, false], [true, true]];
        // Which of the two votes the forks tell.
        let cases: [(&[PlayerId], [bool; 2]); 9] = [
            (&[], [true, true]),
            (&[P1], [false, false]),
            (&[P2], [true, false]),
            (&[P3], [false, true]),
            (&[P2, P2], [true, false]),
            (&[P2, P3], [false, false]),
            (&[P3, P2], [false, false]),
            (&[P1, P2], [false, false]),
            (&[P2, P1], [false, false]),
        ];
        for (viewers, told) in cases {
            let parts = all.map(|votes| {
                let mut t = build(votes);
                for &viewer in viewers {
                    assert!(try_fork(&mut t, viewer, 3), "{viewers:?}");
                }
                into_restored(&mut t);
                (votes, open_part(&t))
            });
            for (a, x) in &parts {
                for (b, y) in &parts {
                    let differ = (0..2).any(|n| told[n] && a[n] != b[n]);
                    assert_eq!(x != y, differ, "{hidden} {viewers:?} {a:?} {b:?}");
                }
            }
        }
    }
}

/// The cards of player 2 in hidden zones that player 1 identifies inside the resolution, by zone
/// and definition.
fn identified(t: &Table) -> Vec<String> {
    let asked = t.session().chunk.as_ref().and_then(Chunk::pending);
    let now = t.live().unfinished(asked.unwrap()).unwrap();
    let zones = [ZoneId::Hand(P2), ZoneId::Library(P2)];
    let ids = zones.into_iter().flat_map(|zone| now.zones.contents(zone));
    let known = ids.filter(|&id| now.knowledge.can_identify(&now.zones, P1, id).unwrap());
    let mut names: Vec<_> = known
        .map(|id| {
            let o = now.zones.object(id).unwrap();
            let name = &t.live().printed_card(o.card).unwrap().card_def_id;
            format!("{:?} {name}", o.zone)
        })
        .collect();
    names.sort_unstable();
    names
}

/// REQ-API-004, CR 402.3, 701.20e. Player 2 puts three of 20 different hand cards on their library
/// in secret, and player 1 then sees them. There are 1140 ways to pick three, and only one fits.
#[test]
fn req_api_004_pick_of_several_seen_cards_is_found() {
    let mut put = one_to("TOP", &foes("HAND"));
    put["choice"]["min"] = json!({"LITERAL": 3});
    put["choice"]["max"] = json!({"LITERAL": 3});
    let effect = vec![put, look(&top(3))];
    let row = row("three on top, look", Earlier::Nothing, effect, later(1))
        .kinds(40)
        .hand(20);
    for by_spell in [false, true] {
        let (mut t, _) = play(&row, (0, 0), true, by_spell);
        let real = identified(&t);
        assert_eq!(real.len(), 3);
        for salt in 0..10 {
            let fork = sampled_as(&mut t, salt, identified);
            assert_eq!(fork.as_ref(), Some(&real), "{by_spell} {salt}");
        }
    }
}

/// REQ-API-004, CR 400.2, 402.3. What a fork tells about a card in a public zone that the view
/// doesn't show yet: the forks of matches in which equal cards were discarded have the same cards
/// everywhere before the action and discard an equal card. Only the copy differs, and it is the one
/// that player 1's own view shows in the graveyard after the resolution.
#[test]
fn req_api_004_fork_after_a_discard_has_the_card_of_the_graveyard() {
    let row = discarded();
    for by_spell in [false, true] {
        let mut copies = BTreeSet::new();
        let mut first = BTreeMap::new();
        for &secrets in &row.runs {
            let (mut t, _) = play(&row, secrets, true, by_spell);
            let real = picks(&t)[0].1.clone();
            let mut shown = BTreeSet::new();
            for salt in 0..row.salts {
                let fork = sampled_as(&mut t, salt, |t| {
                    let w = before_action(t.session().chunk.as_ref().unwrap())
                        .unwrap()
                        .0;
                    let cards = w.zones.all_object_ids().into_iter().map(|id| {
                        let o = w.zones.object(id).unwrap();
                        let name = &w.printed_card(o.card).unwrap().card_def_id;
                        format!("{id:?} {:?} {:?} {name}", o.zone, o.card)
                    });
                    let [(id, name)] = &picks(t)[..] else {
                        panic!("one card is discarded")
                    };
                    let card = format!("CARD_{}", w.zones.object(*id).unwrap().card.get());
                    (cards.collect::<Vec<_>>(), name.clone(), card)
                });
                let (cards, name, card) = fork.expect("no fork is refused");
                assert_eq!(name, real, "{by_spell} {salt}");
                shown.insert(card);
                let other = first.entry((name, salt)).or_insert_with(|| cards.clone());
                assert_eq!(*other, cards, "{by_spell} {salt}");
            }
            let yard = |t: &Table| seen(t).0["zones"]["graveyards"]["PLAYER_2"].clone();
            assert_eq!(yard(&t), json!([]), "{by_spell}: not yet in the view");
            // The first priority after the resolution.
            t.pass_until(|_, q| is_priority(q));
            let yard = yard(&t);
            let ids = yard.as_array().unwrap().iter();
            let yard: BTreeSet<_> = ids
                .map(|c| c["cardId"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(shown, yard, "{by_spell}");
            copies.extend(yard);
        }
        assert_eq!(copies.len(), row.runs.len(), "{by_spell}");
    }
}

/// Activates the unit as soon as it is offered in the turn of player 2.
fn use_in_turn_of_p2(t: &mut Table) {
    let offered = |q: &Q| match &q.payload {
        ChoicePayload::PriorityAction { actions, .. } => {
            let own = |a: &&R| matches!(a, R::Activate { ability_id, .. } if ability_id == "act");
            actions.iter().find(own).cloned()
        }
        _ => None,
    };
    t.pass_until(|t, q| t.live().game.turn().active_player() == Some(P2) && offered(q).is_some());
    let action = offered(&t.question()).unwrap();
    t.answer(action);
}

/// Three players. In the turn of player 2, player 2 or player 3 (`asked`) activates an ability
/// that has them choose one of two modes and then asks them twice whether they gain life. Player
/// `controls` decides for player 2 in that turn (CR 724.5). The match waits after the mode.
fn mode_under_control(controls: Option<PlayerId>, asked: PlayerId, second: bool) -> Table {
    let control = native("native.turn.control_player", json!({"player": 2}));
    let mind = card(OTHER, "Artifact", json!([activated("control", control)]));
    let mut asks_all = activated("act", either(gain(1), gain(5)));
    let effect = asks_all["effect"].as_array_mut().unwrap();
    effect.extend([may(gain(1)), may(gain(2))]);
    let unit = permanent(json!([asks_all]));
    let mut t = Table::new(&[spell(SPELL, json!([]))], &[mind, unit], 3);
    t.spawn(UNIT, asked);
    if let Some(controller) = controls {
        t.spawn(OTHER, controller);
        t.act(controller, OTHER, Some("control"));
        t.resolve(0);
    }
    // The one who decides is asked.
    let decides = controls.filter(|_| asked == P2).unwrap_or(asked);
    use_in_turn_of_p2(&mut t);
    let mode = R::SelectModes {
        modes: vec![second.into()],
    };
    t.pass_until(|_, q| asks(q, &mode));
    assert_eq!(t.question().chooser, decides);
    t.answer(mode);
    assert!(asks(&t.question(), &R::Yes));
    t
}

/// REQ-API-004, CR 724.4, 724.5. A fork tells an answer of the match only if its viewer decided
/// it. A viewer for whom another player decided isn't told, nor is a third player; the one who
/// decided is. The same holds for every viewer of a fork of a fork.
#[test]
fn req_api_004_fork_tells_what_the_viewer_decided_under_control() {
    for (controls, asked, viewers, told) in [
        (Some(P1), P2, &[P2][..], false),
        (Some(P1), P2, &[P1], true),
        (Some(P1), P2, &[P3], false),
        (Some(P3), P2, &[P3], true),
        (Some(P3), P2, &[P1], false),
        // The control of player 2 changes nothing for the answers of player 3.
        (Some(P3), P3, &[P3], true),
        (Some(P1), P3, &[P3], true),
        (Some(P1), P3, &[P1], false),
        (None, P2, &[P2], true),
        (None, P2, &[P1], false),
        (Some(P1), P2, &[P1, P1], true),
        (Some(P1), P2, &[P1, P2], false),
        (Some(P1), P2, &[P2, P1], false),
        (Some(P1), P2, &[P2, P2], false),
        (Some(P1), P2, &[P1, P3], false),
    ] {
        let at = format!("{controls:?} for {asked:?}, seen by {viewers:?}");
        let mut real = BTreeSet::new();
        let mut parts = BTreeSet::new();
        for second in [false, true] {
            let mut t = mode_under_control(controls, asked, second);
            real.insert(open_part(&t));
            for &viewer in viewers {
                assert!(try_fork(&mut t, viewer, 3), "{at}");
            }
            into_restored(&mut t);
            parts.insert(open_part(&t));
            gain_life(&mut t, true);
            into_restored(&mut t);
        }
        assert_eq!(real.len(), 2, "{at}");
        assert_eq!(parts.len() == 2, told, "{at}");
    }
}

/// REQ-API-004, CR 724.5. An answer given in the first fork counts as given in the match for the
/// second one: only its viewer's own decision is told there.
#[test]
fn req_api_004_fork_of_a_fork_asks_who_decided_in_the_first() {
    for (viewers, told) in [([P1, P1], true), ([P1, P2], false), ([P2, P2], false)] {
        let mut parts = BTreeSet::new();
        for yes in [false, true] {
            let mut t = mode_under_control(Some(P1), P2, false);
            assert!(try_fork(&mut t, viewers[0], 3));
            t.answer(yes_or_no(yes));
            assert!(try_fork(&mut t, viewers[1], 3));
            into_restored(&mut t);
            parts.insert(open_part(&t));
        }
        assert_eq!(parts.len() == 2, told, "{viewers:?}");
    }
}

/// REQ-API-004, CR 724.5, 800.4a. Control of a player ends inside an action when the one who
/// controls them leaves the game. Who decided stays with each answer: the earlier ones were the
/// other player's, the later ones are the viewer's own.
#[test]
fn req_api_004_control_that_ends_inside_an_action_keeps_who_decided() {
    let run = |viewer: PlayerId, second: bool, yes: bool| {
        let mut t = mode_under_control(Some(P3), P2, second);
        t.e.concede(t.id, P3).unwrap();
        assert!(asks(&t.question(), &R::Yes));
        assert!(!t.live().play.control.is_controlled(P2));
        t.answer(yes_or_no(yes));
        assert!(asks(&t.question(), &R::Yes));
        assert!(try_fork(&mut t, viewer, 3));
        into_restored(&mut t);
        open_part(&t)
    };
    let first = run(P2, false, false);
    assert_eq!(first, run(P2, true, false), "decided by player 3");
    assert_ne!(first, run(P2, false, true), "decided by the viewer");
    let other = run(P1, false, false);
    assert_eq!(other, run(P1, true, false));
    assert_eq!(other, run(P1, false, true));
}

/// REQ-API-004, CR 724.5, 800.4a. The same when the effect itself makes the controlling
/// player lose: triggers that it caused still ask before the next ordinary decision.
#[test]
fn req_api_004_control_that_ends_with_a_resolution_keeps_who_decided() {
    let run = |second: bool| {
        let control = native("native.turn.control_player", json!({"player": 2}));
        let mind = card(OTHER, "Artifact", json!([activated("control", control)]));
        let mut kills = activated("act", either(gain(1), gain(1)));
        let effect = kills["effect"].as_array_mut().unwrap();
        effect.push(json!({"op": "LOSE_LIFE", "player": foe(), "amount": {"LITERAL": 20}}));
        let trigger = json!({"kind": "TRIGGERED", "abilityId": "t",
            "trigger": {"mode": "EVENT", "event": {"kind": "LIFE_GAINED", "subject": you()}},
            "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_PLAYER"}}],
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "TARGET", "slot": 0},
                "amount": {"LITERAL": 1}}]});
        let unit = permanent(json!([kills, trigger]));
        let mut t = Table::new(&[spell(SPELL, json!([]))], &[mind, unit], 3);
        let life = SandboxCommand::MutatePlayer {
            player: P1,
            mutations: vec![PlayerMutation::SetLife(60)],
        };
        t.sandbox(life, false);
        t.spawn(UNIT, P2);
        t.spawn(OTHER, P3);
        t.act(P3, OTHER, Some("control"));
        t.resolve(0);
        use_in_turn_of_p2(&mut t);
        let mode = R::SelectModes {
            modes: vec![second.into()],
        };
        t.pass_until(|_, q| asks(q, &mode));
        assert_eq!(t.question().chooser, P3);
        assert_eq!(t.live().play.control.controller_of(P2), P3);
        t.answer(mode);
        t
    };
    let mut parts = BTreeSet::new();
    let mut real = BTreeSet::new();
    for second in [false, true] {
        let mut t = run(second);
        assert_eq!(t.question().choice_type, ChoiceType::ChooseTargets);
        assert!(!t.live().play.control.is_controlled(P2));
        real.insert(open_part(&t));
        assert!(try_fork(&mut t, P2, 3));
        into_restored(&mut t);
        parts.insert(open_part(&t));
    }
    assert_eq!(real.len(), 2);
    assert_eq!(parts.len(), 1);
}

/// Player 1 has two units and an aura on the battlefield. The aura is attached to player 1 or the
/// first unit, or to the `other` player or unit, while `node` is injected with it as the source.
/// Afterwards it is attached to the first one in either case.
fn injected_while_attached(node: &Value, to_player: bool, other: bool) -> Table {
    const AURA: &str = "test.live_aura";
    let object = if to_player {
        json!({"player": true})
    } else {
        json!({"zones": ["BATTLEFIELD"], "pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}})
    };
    let mut aura = card(
        AURA,
        "Enchantment",
        json!([{"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
            "params": {"object": object}}]),
    );
    aura.faces[0].subtypes = vec!["Aura".into()];
    let mut unit = card(UNIT, "Creature", json!([]));
    let stat = || Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
    (unit.faces[0].power, unit.faces[0].toughness) = (stat(), stat());
    let others = [aura.seal().unwrap(), unit.seal().unwrap()];
    let gain = json!([{"op": "GAIN_LIFE", "player": {"players": "ALL_PLAYERS"},
        "amount": {"LITERAL": 1}}]);
    let mut t = Table::new(&[spell(SPELL, gain)], &others, 2);
    for name in [UNIT, UNIT, AURA] {
        t.spawn(name, P1);
    }
    let on_board = t.live().zones.contents(ZoneId::Battlefield);
    let named = |name: &str| {
        let w = t.live();
        let is = |id: &&ObjectId| w.defs[&w.zones.object(**id).unwrap().card].card_def_id == name;
        on_board.iter().filter(is).copied().collect::<Vec<_>>()
    };
    let (units, aura) = (named(UNIT), named(AURA)[0]);
    let host = |other: bool| match (to_player, other) {
        (true, false) => AttachTarget::Player(P1),
        (true, true) => AttachTarget::Player(P2),
        (false, _) => AttachTarget::Permanent(units[usize::from(other)]),
    };
    let edit = |mutation| SandboxCommand::MutatePermanent {
        object: aura,
        mutations: vec![mutation],
    };
    t.sandbox(edit(PermanentMutation::Attach(host(other))), false);
    let command = SandboxCommand::InjectContinuousEffect {
        node: node.clone(),
        controller: P1,
        source: Some(aura),
    };
    t.sandbox(command, false);
    t.sandbox(edit(PermanentMutation::Detach), false);
    t.sandbox(edit(PermanentMutation::Attach(host(false))), false);
    t
}

/// REQ-NFR-006, REQ-API-003, CR 608.2h. The references of an injected effect are fixed when it is
/// injected. The same command that named another player or object then is another effect, also
/// when nothing else tells the matches apart any more.
#[test]
fn req_nfr_006_references_of_an_injected_effect_are_covered() {
    let on = |r: &str| json!({"ref": r});
    let no_gain = json!({"type": "RULE", "kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE",
        "players": on("ENCHANTED")});
    assert_covered(|other| {
        let mut t = injected_while_attached(&no_gain, true, other);
        let state = t.checkpoint();
        t.verify_replay();
        t.act(P1, SPELL, None);
        t.resolve(0);
        (state, [t.life(P1), t.life(P2)])
    });
    let no_attack = json!({"type": "RULE", "kind": "ATTACK_RESTRICTION",
        "attackers": on("ATTACHED_TO")});
    assert_covered(|other| {
        let mut t = injected_while_attached(&no_attack, false, other);
        let state = t.checkpoint();
        t.pass_until(|_, q| q.choice_type == ChoiceType::DeclareAttackers);
        (state, format!("{:?}", t.question().payload))
    });
    // The digest goes on from the commands before.
    let then_another = |other| {
        let mut t = injected_while_attached(&no_gain, true, other);
        let command = SandboxCommand::InjectTrigger {
            node: end_trigger("t", json!([])),
            controller: P1,
            source: None,
        };
        t.sandbox(command, false);
        t.checkpoint()
    };
    assert_ne!(then_another(false), then_another(true));
    // A reference inside a filter is fixed as well.
    let filtered = json!({"type": "RULE", "kind": "ATTACK_RESTRICTION",
        "attackers": {"zones": ["BATTLEFIELD"], "pred": "CONTROLLED_BY", "player": on("ENCHANTED")}});
    let state = |other| injected_while_attached(&filtered, true, other).checkpoint();
    assert_ne!(state(false), state(true));
    // Nothing reads the player effect, and the layers cover the other one.
    let mark = json!({"type": "PLAYER", "affected": on("ENCHANTED"),
        "modification": {"op": "TEST_PLAYER_OP"}});
    let pump = json!({"type": "CHAR", "layer": "7c", "affected": on("ATTACHED_TO"),
        "modification": {"op": "MODIFY_PT", "power": 1, "toughness": 1}});
    for (node, to_player) in [(mark, true), (pump, false)] {
        let state = |other| injected_while_attached(&node, to_player, other).checkpoint();
        assert_eq!(state(false), state(false), "{node}");
        assert_ne!(state(false), state(true), "{node}");
    }
}

/// REQ-API-004. No view and no event tells a player of the sandbox commands of the match, or what
/// an injected effect was fixed to. So the checkpoint of a fork doesn't either, after an edit
/// that is over and during one that asks something. The commands given in the fork are told.
#[test]
fn req_api_004_sandbox_commands_of_the_match_stay_out_of_a_fork() {
    const FIXED: &str = "fixed reference";
    let no_gain = json!({"type": "RULE", "kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE",
        "players": {"ref": "ENCHANTED"}});
    let inject = |id: &str, source, n| SandboxCommand::InjectTrigger {
        node: end_trigger(id, json!([gain(n)])),
        controller: P2,
        source,
    };
    let hidden = |t: &Table, n: usize| t.live().zones.contents(ZoneId::Hand(P2))[n];
    let hold = |ask: bool| {
        let effect = json!([may(gain(1)), may(gain(2))]);
        let mut t = Table::with(&[spell(SPELL, effect), permanent(json!([]))], &[], 2, |c| {
            c.format.starting_hand_size = 6;
        });
        t.act(P1, SPELL, None);
        if ask {
            t.pass_until(|_, q| asks(q, &R::Yes));
            t.answer(R::No);
        }
        t
    };
    let source = |ask: bool, n: usize| {
        let mut t = hold(ask);
        let command = inject("t", Some(hidden(&t, n)), 1);
        t.sandbox(command, false);
        t
    };
    let amount = |ask: bool, n: usize| {
        let mut t = hold(ask);
        t.sandbox(inject("t", None, n as i64 + 1), false);
        t
    };
    // Two cards of player 2 can stay where they are, and one is moved.
    let asking = |n: usize| {
        let mut t = hold(true);
        for n in 0..2 {
            let inject = SandboxCommand::InjectReplacementEffect {
                node: json!({"abilityId": "pause", "kind": "REPLACEMENT", "optional": true,
                    "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
                        "filters": {"to": "GRAVEYARD"}},
                    "replaceWith": [{"op": "SKIP"}]}),
                controller: P2,
                source: Some(hidden(&t, n)),
            };
            t.sandbox(inject, false);
        }
        let command = SandboxCommand::MoveObject {
            object: hidden(&t, n),
            to: ZoneId::Graveyard(P2),
            position: Position::Top,
            bypass_replacements: false,
            bypass_triggers: false,
        };
        t.sandbox(command, false);
        assert_eq!(t.question().chooser, P2);
        t
    };
    let cases: [(&str, &dyn Fn(usize) -> Table); 6] = [
        (FIXED, &|n| injected_while_attached(&no_gain, true, n == 1)),
        ("hidden source", &|n| source(false, n)),
        ("hidden source, open action", &|n| source(true, n)),
        ("amount", &|n| amount(false, n)),
        ("amount, open action", &|n| amount(true, n)),
        ("edit that asks", &asking),
    ];
    for (name, build) in cases {
        let (mut real, mut forks, mut own) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut keys = BTreeSet::new();
        for n in [0, 1] {
            let mut t = build(n);
            real.insert(t.session().match_checkpoint());
            into_fork(&mut t, 3);
            into_restored(&mut t);
            keys.insert(t.session().root.as_ref().unwrap().key.clone());
            forks.insert(t.session().match_checkpoint());
            for amount in [2, 3] {
                let fork = t.id;
                t.id = t.e.deserialize_state(&t.save(fork)).unwrap();
                t.sandbox(inject("own", None, amount), false);
                into_restored(&mut t);
                own.insert(t.session().match_checkpoint());
                // For a fork of the fork it is a command of the match.
                into_fork(&mut t, 4);
                own.insert(t.session().match_checkpoint());
                t.id = fork;
            }
        }
        assert_eq!(real.len(), 2, "{name}");
        assert_eq!(forks.len(), 1, "{name}");
        // The key has the commands, but not what the references named.
        assert_eq!(keys.len(), if name == FIXED { 1 } else { 2 }, "{name}");
        // Two with the fork's own command, and one of the forks of both.
        assert_eq!(own.len(), 3, "{name}");
    }
}

/// Three players. In the turn of player 2 their unit has a trigger with a target and one of two
/// modes. Player `controls` decides for player 2 (CR 724.5). The match waits for the target, or at
/// the next priority if `placed`. `fork_first` forks for player 1 before anything happens.
fn trigger_with_mode(
    controls: Option<PlayerId>,
    second: bool,
    placed: bool,
    fork_first: bool,
) -> Table {
    let loses = |n: i64| {
        json!([{"op": "LOSE_LIFE", "player": {"ref": "TARGET", "slot": 0},
            "amount": {"LITERAL": n}}])
    };
    let trigger = json!({"kind": "TRIGGERED", "abilityId": "t", "effect": [],
        "trigger": {"mode": "EVENT", "event": {"kind": "LIFE_GAINED", "subject": you()}},
        "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_PLAYER"}}],
        "modes": {"min": 1, "max": 1, "modes": [
            {"id": "a", "effect": loses(1)}, {"id": "b", "effect": loses(5)}]}});
    let control = native("native.turn.control_player", json!({"player": 2}));
    let mind = card(OTHER, "Artifact", json!([activated("control", control)]));
    let unit = permanent(json!([activated("act", gain(1)), trigger]));
    let mut t = Table::new(&[spell(SPELL, json!([]))], &[mind, unit], 3);
    t.spawn(UNIT, P2);
    if let Some(controller) = controls {
        t.spawn(OTHER, controller);
        t.act(controller, OTHER, Some("control"));
        t.resolve(0);
    }
    if fork_first {
        assert!(try_fork(&mut t, P1, 3));
    }
    use_in_turn_of_p2(&mut t);
    let mode = R::SelectModes {
        modes: vec![second.into()],
    };
    t.pass_until(|_, q| asks(q, &mode));
    assert_eq!(t.question().chooser, controls.unwrap_or(P2));
    t.answer(mode);
    assert_eq!(t.question().choice_type, ChoiceType::ChooseTargets);
    if placed {
        t.pass_until(|_, q| is_priority(q));
    }
    t
}

/// REQ-API-004, CR 603.3c, 724.5. The checkpoint and the key of a fork tell the mode of a trigger
/// on the stack only if every viewer chose it, and the checkpoint also if it was chosen in the fork
/// itself. While the trigger still asks for its target, the mode is an answer, which the key has.
#[test]
fn req_api_004_fork_tells_the_mode_of_a_trigger_like_an_answer() {
    for (controls, viewers, told) in [
        (None, &[P1][..], false),
        (None, &[P2], true),
        (None, &[P2, P2], true),
        (None, &[P1, P2], false),
        (None, &[P2, P1], false),
        (Some(P1), &[P1], true),
        (Some(P1), &[P2], false),
        (Some(P1), &[P3], false),
        (Some(P3), &[P1], false),
        (Some(P1), &[P1, P2], false),
    ] {
        for placed in [true, false] {
            let at = format!("controlled by {controls:?}, seen by {viewers:?}, placed {placed}");
            let (mut real, mut forks) = (BTreeSet::new(), BTreeSet::new());
            let (mut saves, mut lives) = (BTreeSet::new(), BTreeSet::new());
            let mut keys = BTreeSet::new();
            for second in [false, true] {
                let mut t = trigger_with_mode(controls, second, placed, false);
                real.insert(t.session().match_checkpoint());
                for &viewer in viewers {
                    assert!(try_fork(&mut t, viewer, 3), "{at}");
                }
                saves.insert(t.save(t.id));
                keys.insert(t.session().root.as_ref().unwrap().key.clone());
                t.pass_until(|_, q| is_priority(q));
                into_restored(&mut t);
                gain_life(&mut t, false);
                into_restored(&mut t);
                forks.insert(t.session().match_checkpoint());
                t.pass_until(|t, q| is_priority(q) && t.stack().is_empty());
                lives.insert([P1, P2, P3].map(|p| t.life(p)));
            }
            assert_eq!(real.len(), 2, "{at}");
            assert_eq!(forks.len() == 2, told, "{at}");
            assert_eq!(keys.len() == 2, told || !placed, "{at}: key");
            assert_eq!(saves.len(), keys.len(), "{at}: save");
            assert_eq!(lives.len(), 2, "{at}: goes on differently");
        }
    }
    // Chosen in the fork itself, and then in a fork of that one.
    let (mut own, mut second_fork) = (BTreeSet::new(), BTreeSet::new());
    for second in [false, true] {
        let mut t = trigger_with_mode(None, second, true, true);
        own.insert(t.session().match_checkpoint());
        assert!(try_fork(&mut t, P1, 4));
        second_fork.insert(t.session().match_checkpoint());
    }
    assert_eq!(own.len(), 2);
    assert_eq!(second_fork.len(), 1);
}

/// REQ-API-004. The checkpoint and the key of a fork take the same digest of the state. What the
/// one leaves out of the abilities on the stack, the other leaves out as well. The hash that the
/// engine compares internally has all of it.
#[test]
fn req_api_004_checkpoint_and_key_of_a_fork_have_the_same_digest() {
    // Who decides for player 2, whether it is a fork, and whether the hash tells the mode.
    for (controls, forked, told) in [
        (None, false, true),
        (Some(P1), false, true),
        (None, true, false),
        (Some(P1), true, true),
        (Some(P3), true, false),
    ] {
        let both = [false, true].map(|second| {
            let mut t = trigger_with_mode(controls, second, true, false);
            if forked {
                assert!(try_fork(&mut t, P1, 3));
            }
            t
        });
        let differ = |of: &dyn Fn(&World) -> String| {
            let [a, b] = both.each_ref().map(|t| of(t.live()));
            a != b
        };
        let at = format!("{controls:?} {forked}");
        let key = |w: &World| fork::root_key(w, both[0].session(), &[], None).unwrap();
        assert!(differ(&|w| w.state_hash().to_hex()), "{at}: full hash");
        assert_eq!(differ(&|w| w.checkpoint_hash().to_hex()), told, "{at}");
        assert_eq!(differ(&key), told, "{at}: key");
    }
}

/// REQ-API-004, REQ-API-005. Two forks that differ only in what their viewer isn't told have the
/// same key, also if they go on differently. The engine has only the later one for the saves of
/// both (#494): the save of the earlier one opens the later one, with the edits of the earlier one
/// if it had any, or is refused once the recorded game has gone another way. Nothing else happens
/// to either of them.
#[test]
fn req_api_004_forks_with_the_same_key_share_their_saves() {
    let mut t = trigger_with_mode(None, false, true, false);
    let other = trigger_with_mode(None, true, true, false);
    let first = t.id;
    let second = t.e.deserialize_state(&other.save(other.id)).unwrap();
    let key = |t: &Table| t.session().root.as_ref().unwrap().key.clone();
    let end = |t: &mut Table| {
        t.pass_until(|t, q| is_priority(q) && t.stack().is_empty());
        [P1, P2, P3].map(|p| t.life(p))
    };

    into_fork(&mut t, 3);
    let (fork, earlier) = (t.id, key(&t));
    let before = t.save(fork);
    into_restored(&mut t);
    let fork_before_edit = t.e.deserialize_state(&before).unwrap();
    let own = end(&mut t);
    t.id = fork;
    assert_eq!(end(&mut t), own);
    let after = t.save(fork);
    into_restored(&mut t);

    t.id = second;
    into_fork(&mut t, 3);
    assert_eq!(key(&t), earlier);
    let later = t.id;
    let saved = t.save(later);
    let theirs = end(&mut t);
    assert_ne!(theirs, own);
    t.id = t.e.deserialize_state(&before).unwrap();
    assert_eq!(end(&mut t), theirs);
    // With an edit it is the later fork after the same edit.
    let edited = [fork_before_edit, t.e.deserialize_state(&saved).unwrap()].map(|id| {
        t.id = id;
        gain_life(&mut t, false);
        t.save(id)
    });
    let edited = edited.map(|save| {
        t.id = t.e.deserialize_state(&save).unwrap();
        end(&mut t)
    });
    assert_eq!(edited[0], edited[1]);
    assert_ne!(edited[0], theirs);
    let refused = t.e.deserialize_state(&after);
    assert!(matches!(refused, Err(ApiError::CorruptState(_))));

    // Both forks are as they were.
    for (id, lives) in [(fork, own), (later, theirs)] {
        t.id = id;
        assert_eq!([P1, P2, P3].map(|p| t.life(p)), lives);
    }
    t.id = later;
    into_restored(&mut t);
    // A new fork of the first match makes its saves usable again.
    t.id = first;
    into_fork(&mut t, 3);
    t.id = t.e.deserialize_state(&after).unwrap();
    assert_eq!([P1, P2, P3].map(|p| t.life(p)), own);
}

/// REQ-API-004, CR-098. A determinized fork has the part `open-action-sample` in every unfinished
/// action, and never the complete part: also in one that begins in the fork, after it was made at
/// an ordinary decision or inside an earlier action, and in a fork of a fork. There the answers
/// given in the first fork are told only if every viewer decided them.
#[test]
fn req_api_004_every_open_action_of_a_fork_has_the_part_of_a_sample() {
    let has = |t: &Table, tag: &[u8]| open_part(t).windows(tag.len()).any(|w| w == tag);
    let marked = |t: &Table| has(t, b"open-action-sample") && !has(t, b"open-action\0");
    for inside in [false, true] {
        for viewers in [&[P1][..], &[P1, P2], &[P2, P1]] {
            let parts = [false, true].map(|yes| {
                let mut ability = activated("act", gain(1));
                ability["effect"] = json!([may(gain(3)), may(gain(1)), may(gain(2))]);
                let mut t = Table::new(
                    &[spell(SPELL, json!([]))],
                    &[permanent(json!([ability]))],
                    2,
                );
                t.spawn(UNIT, P2);
                let ask = |t: &mut Table| {
                    t.act(P2, UNIT, Some("act"));
                    t.pass_until(|_, q| asks(q, &R::Yes));
                };
                if inside {
                    ask(&mut t);
                    t.answer(R::Yes);
                    assert!(!has(&t, b"open-action-sample"));
                }
                into_fork_for(&mut t, viewers[0]);
                if inside {
                    assert!(marked(&t));
                    t.pass_until(|t, q| is_priority(q) && t.stack().is_empty());
                }
                assert_eq!(open_part(&t), b"");
                ask(&mut t);
                assert!(marked(&t));
                t.answer(yes_or_no(yes));
                assert!(marked(&t));
                into_restored(&mut t);
                let own = open_part(&t);
                if let Some(&next) = viewers.get(1) {
                    into_fork_for(&mut t, next);
                    assert!(marked(&t));
                }
                (own, open_part(&t))
            });
            let at = format!("{inside} {viewers:?}");
            assert_ne!(
                parts[0].0, parts[1].0,
                "{at}: an answer in the fork is told"
            );
            // Player 2 gave the answer in the first fork. Player 1 is a viewer of both.
            let told = viewers.len() == 1;
            assert_eq!(parts[0].1 != parts[1].1, told, "{at}: fork of the fork");
        }
    }
}

/// The key of the determinized fork that `t` is.
fn fork_key(t: &Table) -> String {
    t.session().root.as_ref().unwrap().key.clone()
}

/// The fork of a fork of `t`, for each of `viewers` in turn: its key, its checkpoint and itself.
fn key_of_fork(t: &mut Table, viewers: &[PlayerId]) -> (String, String, MatchSessionId) {
    let id = t.id;
    for &viewer in viewers {
        // Every unknown card can only be this one.
        let list = BTreeMap::from([(SPELL.to_owned(), 200)]);
        let players = t.live().game.turn_order().iter();
        let options = ForkOptions {
            determinize_for: Some(viewer),
            fork_salt: Some(3),
            unknown_card_prior: UnknownCardPrior {
                lists: players.map(|&p| (p, list.clone())).collect(),
            },
        };
        t.id = t.e.fork_match(t.id, options).unwrap();
    }
    let made = (fork_key(t), t.session().match_checkpoint(), t.id);
    t.id = id;
    made
}

/// REQ-API-004, REQ-API-005. The checkpoint of a fork depends on the players it was sampled for.
/// So its key names them, also if the samples don't differ, and the save of a fork for player 1
/// never opens the one for player 2, whose checkpoint tells what player 2 answered.
#[test]
fn req_api_004_key_of_a_fork_names_its_viewers() {
    // With an answer that the viewers are told differently, and with nothing left out for anybody.
    for asks_first in [true, false] {
        let mut ability = activated("act", gain(1));
        ability["effect"] = json!([may(gain(3)), may(gain(1)), may(gain(2))]);
        let unit = permanent(json!([ability]));
        let mut t = Table::with(&[spell(SPELL, json!([]))], &[unit], 2, |c| {
            c.format.deck_lists_open = false;
        });
        t.spawn(UNIT, P2);
        if asks_first {
            t.act(P2, UNIT, Some("act"));
            t.pass_until(|_, q| asks(q, &R::Yes));
            t.answer(R::Yes);
        }
        let orders: [&[PlayerId]; 8] = [
            &[P1],
            &[P1, P1],
            &[P2],
            &[P2, P2],
            &[P1, P2],
            &[P2, P1],
            &[P1, P2, P1],
            &[P1, P2, P2],
        ];
        let mut all = || {
            orders.map(|viewers| {
                let made = key_of_fork(&mut t, viewers);
                (made.0, made.1)
            })
        };
        let made = all();
        assert_eq!(made, all());
        let sets = orders.map(|viewers| BTreeSet::from_iter(viewers.iter().copied()));
        for (a, one) in made.iter().zip(&sets) {
            for (b, other) in made.iter().zip(&sets) {
                assert!(one == other || a.0 != b.0, "{one:?} {other:?}: key");
                assert!(a.0 != b.0 || a.1 == b.1, "{one:?} {other:?}: checkpoint");
            }
        }
        // Player 1 of a fork for player 2, and the other way round: nothing is sampled
        // differently, and both leave out what either of them isn't told.
        assert_eq!(made[4], made[5]);
        // The state digest is the same here: only what the key has beside it tells them apart.
        if asks_first {
            let hashes = [P1, P2].map(|viewer| {
                let real = t.id;
                t.id = key_of_fork(&mut t, &[viewer]).2;
                let hash = t.live().checkpoint_hash();
                t.id = real;
                hash
            });
            assert_eq!(hashes[0], hashes[1]);
        }
        // The save for player 1 opens its own after the one for player 2 was made.
        let real = t.id;
        let first = key_of_fork(&mut t, &[P1]);
        t.id = first.2;
        let save = t.save(t.id);
        t.id = real;
        key_of_fork(&mut t, &[P2]);
        t.id = t.e.deserialize_state(&save).unwrap();
        assert_eq!(t.session().match_checkpoint(), first.1);
    }
}

/// Four players. Player 3 or 4 leaves at the second or the third question of an unfinished action.
fn departure(variant: usize) -> Table {
    let effect = json!([may(gain(1)), may(gain(1)), may(gain(1))]);
    let mut t = Table::new(&[spell(SPELL, effect)], &[], 4);
    t.act(P1, SPELL, None);
    t.pass_until(|_, q| asks(q, &R::Yes));
    for question in 0..2 {
        t.answer(R::No);
        if question == variant % 2 {
            let player = [P3, PlayerId::new(4)][variant / 2];
            t.e.concede(t.id, player).unwrap();
        }
    }
    t
}

/// A delayed trigger of player 2 whose text nobody is told asks player 2 or player 1, and then
/// player 2. With `edit`, a sandbox edit then asks something itself, and the answer waits behind it.
fn named(variant: usize, edit: bool) -> Table {
    let vote = |who: Value| {
        json!({"op": "VOTE", "voters": who, "store": "v",
        "choice": {"chooser": who, "kind": "YES_NO"}})
    };
    let later = |who| at_end(json!([vote(who), may(gain(1))]));
    let unit = permanent(json!([activated(
        "act",
        either(later(you()), later(foe()))
    )]));
    let mut t = Table::new(&[spell(SPELL, json!([]))], &[unit], 2);
    t.spawn(UNIT, P2);
    let object = t.live().zones.contents(ZoneId::Battlefield)[0];
    if edit {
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
    }
    use_in_turn_of_p2(&mut t);
    let other = u32::from(variant == 1);
    t.play_until(|_, q| asks(q, &R::Yes), choose(other));
    assert_eq!(t.question().chooser, [P2, P1][variant]);
    t.answer(R::Yes);
    assert_eq!(t.question().chooser, P2);
    if edit {
        // It asks something itself, and the answers wait behind it.
        let command = SandboxCommand::MoveObject {
            object,
            to: ZoneId::Graveyard(P2),
            position: Position::Top,
            bypass_replacements: false,
            bypass_triggers: false,
        };
        t.sandbox(command, false);
    }
    t
}

/// Player 2 agrees to one pass, or shortens two passes to it. Player 3 is asked next.
fn shortened(variant: usize) -> Table {
    let mut t = Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 3);
    let passes = [P1, P2][..=variant].iter().map(|&p| (p, R::PassPriority));
    t.e.propose_shortcut(t.id, P1, passes.collect()).unwrap();
    t.answer(if variant == 1 {
        R::Shorten { at_index: 1 }
    } else {
        R::Accept
    });
    t
}

/// REQ-API-004, REQ-API-005. Forks for the same players of matches in which other players left or
/// were asked: their checkpoints differ, and so do their keys.
#[test]
fn req_api_004_forks_with_other_checkpoints_have_other_keys() {
    type Case<'a> = (&'a str, usize, &'a dyn Fn(usize) -> Table);
    let cases: [Case; 3] = [
        ("departure", 4, &departure),
        ("asked", 2, &|variant| named(variant, false)),
        ("asked, behind an edit", 2, &|variant| named(variant, true)),
    ];
    for (name, count, build) in cases {
        let made: Vec<_> = (0..count)
            .map(|variant| key_of_fork(&mut build(variant), &[P1]))
            .collect();
        let keys: BTreeSet<_> = made.iter().map(|m| &m.0).collect();
        let checkpoints: BTreeSet<_> = made.iter().map(|m| &m.1).collect();
        assert_eq!(checkpoints.len(), count, "{name}: checkpoint");
        assert_eq!(keys.len(), count, "{name}: key");
    }
}

/// REQ-API-004, REQ-NFR-006, CR 733.2b, 733.2c. No view and no event tells player 3 or 4 what was
/// proposed before they are asked, that player 2 shortened it, or that player 2 must now act
/// otherwise. So the checkpoint of their fork doesn't either. It tells the responses given in the
/// fork, and all of a shortcut that is proposed there. The match tells everything.
#[test]
fn req_api_004_shortcut_of_the_match_stays_out_of_the_checkpoint_of_a_fork() {
    let four = PlayerId::new(4);
    // Player 1 proposes one pass or two. Player 2 agrees to the one or cuts the two to it.
    let propose = |t: &mut Table, two: bool| {
        let passes = [P1, P2][..=usize::from(two)].iter();
        let passes = passes.map(|&p| (p, R::PassPriority)).collect();
        t.e.propose_shortcut(t.id, P1, passes).unwrap();
    };
    let cut = |t: &mut Table, two: bool| {
        t.answer(if two {
            R::Shorten { at_index: 1 }
        } else {
            R::Accept
        });
    };
    let new = || Table::new(&[spell(SPELL, json!([gain(1)]))], &[], 4);
    // How many answers were given in the match, and whether the key has the difference. It has the
    // digest of the request, and the excluded action.
    for (answers, in_the_key) in [(0, true), (1, false), (2, false), (3, true)] {
        let (mut real, mut forks) = (BTreeSet::new(), BTreeSet::new());
        let mut keys = BTreeSet::new();
        for two in [false, true] {
            let mut t = new();
            propose(&mut t, two);
            for n in 0..answers {
                if n == 0 {
                    cut(&mut t, two);
                } else {
                    t.answer(R::Accept);
                }
            }
            real.insert(t.session().match_checkpoint());
            into_fork_for(&mut t, four);
            keys.insert(fork_key(&t));
            into_restored(&mut t);
            let told = t.session().match_checkpoint();
            // It doesn't tell that something is proposed, either.
            t.e.session_mut(t.id).unwrap().shortcut = None;
            assert_eq!(told, t.session().match_checkpoint());
            forks.insert(told);
        }
        assert_eq!((real.len(), forks.len()), (2, 1), "{answers}");
        assert_eq!(keys.len() == 2, in_the_key, "{answers}: key");
    }
    // The responses in the fork.
    let responded = [None, Some(false), Some(true)].map(|two| {
        let mut t = new();
        propose(&mut t, true);
        into_fork_for(&mut t, four);
        if let Some(two) = two {
            cut(&mut t, two);
        }
        into_restored(&mut t);
        t.session().match_checkpoint()
    });
    assert_eq!(BTreeSet::from(responded).len(), 3);
    // Proposals made in the fork.
    let own = [false, true].map(|two| {
        let mut t = new();
        into_fork_for(&mut t, four);
        propose(&mut t, two);
        let proposed = t.session().match_checkpoint();
        cut(&mut t, two);
        into_restored(&mut t);
        [proposed, t.session().match_checkpoint()]
    });
    assert_eq!(BTreeSet::from_iter(own.concat()).len(), 4);
}

/// REQ-API-004, REQ-API-005. Over many matches that differ in one thing, and all requests for a
/// fork that differ in the players, the salt, the prior or the depth: two forks with equal keys
/// have equal checkpoints, and they are for the same players.
#[test]
fn req_api_004_equal_keys_have_equal_checkpoints() {
    let mut matches: Vec<Table> = (0..4).map(departure).collect();
    for second in [false, true] {
        matches.push(named(second.into(), false));
        matches.push(named(second.into(), true));
        matches.push(shortened(second.into()));
        for controls in [None, Some(P1), Some(P3)] {
            matches.push(mode_under_control(controls, P2, second));
            for placed in [false, true] {
                matches.push(trigger_with_mode(controls, second, placed, false));
            }
            // The one who decides leaves, before the last answer or after it.
            if let Some(controller) = controls {
                let mut t = mode_under_control(controls, P2, false);
                if second {
                    t.answer(R::Yes);
                }
                t.e.concede(t.id, controller).unwrap();
                if !second {
                    t.answer(R::Yes);
                }
                matches.push(t);
            }
        }
        let mut t = subgame(may(gain(1)), may(gain(1)));
        t.act(P1, SPELL, None);
        t.pass_until(|_, q| asks(q, &R::Yes));
        t.answer(yes_or_no(second));
        matches.push(t);
        matches.push(after_child(P2, second.then_some(1)));
    }
    let requests: [&[PlayerId]; 6] = [&[P1], &[P2], &[P1, P1], &[P1, P2], &[P2, P1], &[P2, P2]];
    let mut seen = BTreeMap::<String, (String, BTreeSet<PlayerId>)>::new();
    let (mut made, mut again) = (0, 0);
    for t in &mut matches {
        let real = t.id;
        for viewers in requests {
            for salt in 0..2 {
                for prior in [vec![], vec![(SPELL, 60)], vec![(SPELL, 60), (UNIT, 60)]] {
                    let list: BTreeMap<_, _> =
                        prior.iter().map(|&(n, k)| (n.to_owned(), k)).collect();
                    t.id = real;
                    let all = viewers.iter().all(|&viewer| {
                        let others = [P1, P2, P3].into_iter().filter(|&p| p != viewer);
                        let lists = others.map(|p| (p, list.clone())).collect();
                        let options = ForkOptions {
                            determinize_for: Some(viewer),
                            fork_salt: Some(salt),
                            unknown_card_prior: UnknownCardPrior { lists },
                        };
                        let fork = t.e.fork_match(t.id, options);
                        fork.map(|id| t.id = id).is_ok()
                    });
                    if !all {
                        continue;
                    }
                    made += 1;
                    let one = (
                        t.session().match_checkpoint(),
                        viewers.iter().copied().collect(),
                    );
                    if let Some(other) = seen.get(&fork_key(t)) {
                        again += 1;
                        assert_eq!(*other, one);
                    }
                    seen.insert(fork_key(t), one);
                }
            }
        }
        t.id = real;
    }
    // Most of these keys come up more than once.
    assert!(made > again && again > 100, "{made} {again}");
}

/// REQ-API-004, CR 603.3, 602.2a. Of the abilities on the stack and the waiting triggers of the
/// match, the checkpoint and the key of a fork tell nothing else than those modes. That holds for the viewer's
/// own ones too: here the text comes from a sandbox command or from a choice of player 2, or two
/// abilities stand in either order.
#[test]
fn req_api_004_abilities_of_the_match_stay_out_of_the_checkpoint_of_a_fork() {
    let cards = |unit: Value| (vec![spell(SPELL, json!([]))], vec![permanent(unit)]);
    let injected = |large: bool, controller: PlayerId, fork_first: bool| {
        let (main, others) = cards(json!([]));
        let mut t = Table::new(&main, &others, 2);
        let amount = if large { 5 } else { 1 };
        t.sandbox(
            SandboxCommand::InjectTrigger {
                node: end_trigger("t", json!([gain(amount)])),
                controller,
                source: None,
            },
            false,
        );
        if fork_first {
            into_fork(&mut t, 3);
        }
        t.pass_until(|t, q| is_priority(q) && !t.stack().is_empty());
        t
    };
    let activated_twice = |swap: bool| {
        let unit = json!([activated("one", gain(1)), activated("five", gain(5))]);
        let (main, others) = cards(unit);
        let mut t = Table::new(&main, &others, 2);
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
        t
    };
    let copied = |lower: bool| {
        let copy = json!({"kind": "ACTIVATED", "abilityId": "copy",
            "cost": [{"cost": "PAY_MANA", "mana": "{0}"}],
            "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}],
            "effect": [{"op": "COPY_SPELL_OR_ABILITY",
                "objects": {"ref": "TARGET", "slot": 0}}]});
        let unit = json!([activated("one", gain(1)), activated("five", gain(5)), copy]);
        let (main, others) = cards(unit);
        let mut t = Table::new(&main, &others, 2);
        t.spawn(UNIT, P1);
        t.act(P1, UNIT, Some("one"));
        t.act(P1, UNIT, Some("five"));
        let target = t.stack()[usize::from(lower)];
        t.act(P1, UNIT, Some("copy"));
        let targets = R::SelectTargets {
            targets: vec![vec![ChoiceTarget::Object(target)]],
        };
        t.pass_until(|_, q| asks(q, &targets));
        t.answer(targets);
        let own = t.stack();
        t.pass_until(|t, q| {
            is_priority(q) && t.stack().len() == 3 && t.stack().last() != own.last()
        });
        t
    };
    // Player 2 makes a delayed trigger that gains 1 or 5, or one that captures one or the other
    // card of their hand.
    let delayed = |second: bool, bound: bool| {
        let later = |n: i64| at_end(json!([gain(n)]));
        let mut captures = at_end(json!([gain(1)]));
        captures["captures"] = json!({"$it": {"zones": ["HAND"], "op": "AND", "conditions": [
            {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}},
            {"pred": "OWNED_BY", "player": you()}]}});
        let effect = if bound {
            captures
        } else {
            either(later(1), later(5))
        };
        let unit = permanent(json!([activated("act", effect)]));
        let hidden = card(OTHER, "Artifact", json!([]));
        let mut t = Table::new(&[spell(SPELL, json!([]))], &[unit, hidden], 2);
        t.spawn(UNIT, P2);
        if bound {
            // The same two cards, in either order.
            for name in if second {
                [OTHER, SPELL]
            } else {
                [SPELL, OTHER]
            } {
                let command = SandboxCommand::SpawnCard {
                    card_def_id: name.into(),
                    zone: ZoneId::Hand(P2),
                    position: Position::Bottom,
                    owner: P2,
                    controller: P2,
                    face_down: false,
                };
                t.sandbox(command, false);
            }
        }
        use_in_turn_of_p2(&mut t);
        t.play_until(
            |t, q| is_priority(q) && t.stack().is_empty(),
            choose(second.into()),
        );
        t.pass_until(|t, q| is_priority(q) && !t.stack().is_empty());
        t
    };
    let waiting = |large: bool| {
        let later = |n| at_end(json!([gain(n)]));
        let unit = permanent(json!([end_trigger("t", json!([gain(2)]))]));
        let main = spell(SPELL, json!([either(later(1), later(5))]));
        let mut t = Table::new(&[main], &[unit], 2);
        t.spawn(UNIT, P1);
        t.act(P1, SPELL, None);
        t.resolve(large.into());
        t.pass_until(|_, q| q.choice_type == ChoiceType::OrderSimultaneousTriggers);
        t
    };
    // Whether the key differs all the same: it has the commands of the match.
    type Case<'a> = (&'a str, bool, &'a dyn Fn(bool) -> Table);
    let cases: [Case; 9] = [
        ("one of two activated abilities copied", false, &copied),
        ("delayed trigger, text by a mode", false, &|b| {
            delayed(b, false)
        }),
        ("delayed trigger, bound to hidden cards", false, &|b| {
            delayed(b, true)
        }),
        ("trigger of player 2", false, &|b| injected(b, P2, false)),
        ("trigger of the viewer", false, &|b| injected(b, P1, false)),
        ("triggers in the fork", true, &|b| injected(b, P2, true)),
        ("viewer's own, in the fork", true, &|b| {
            injected(b, P1, true)
        }),
        ("two activated abilities", false, &activated_twice),
        ("waiting trigger", false, &waiting),
    ];
    // The key has the commands of the match and the answers of the open action, as they are.
    let in_the_key = [
        "trigger of player 2",
        "trigger of the viewer",
        "waiting trigger",
    ];
    for (name, forked, build) in cases {
        let (mut real, mut forks) = (BTreeSet::new(), BTreeSet::new());
        let (mut plain, mut keys) = (BTreeSet::new(), BTreeSet::new());
        for second in [false, true] {
            let mut t = build(second);
            if !forked {
                real.insert(t.session().match_checkpoint());
                let fork = t.fork(None);
                plain.insert(t.save(fork));
                into_fork(&mut t, 3);
                keys.insert(t.session().root.as_ref().unwrap().key.clone());
            }
            into_restored(&mut t);
            forks.insert(t.session().match_checkpoint());
        }
        assert_eq!(forks.len(), 1, "{name}");
        if !forked {
            assert_eq!(real.len(), 2, "{name}");
            assert_eq!(plain.len(), 2, "{name}: plain fork");
            let expected = if in_the_key.contains(&name) { 2 } else { 1 };
            assert_eq!(keys.len(), expected, "{name}: key");
        }
    }
}

/// REQ-API-004, CR 730.1a. The game around a child game is a sample too: when the child has ended,
/// its checkpoint tells neither the sandbox commands of the match nor the mode of a trigger.
#[test]
fn req_api_004_game_around_a_child_game_tells_no_more_than_the_fork() {
    let mut trigger = end_trigger("t", json!([]));
    trigger["trigger"] = json!({"mode": "EVENT", "event": {"kind": "LIFE_LOST", "subject": you()}});
    trigger["modes"] = json!({"min": 1, "max": 1, "modes": [
        {"id": "a", "effect": [gain(1)]}, {"id": "b", "effect": [gain(5)]}]});
    let child = native("native.subgame.start", json!({}));
    let lose = json!({"op": "LOSE_LIFE", "player": foe(), "amount": {"LITERAL": 1}});
    // The trigger of player 2 is on the stack below a second spell of player 1.
    let run = |mode: bool, amount: i64| {
        let start = json!([{"kind": "SPELL", "abilityId": "run", "effect": [child]}]);
        let mut fast = card(OTHER, "Instant", start);
        fast.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        let main = [spell(SPELL, json!([lose])), fast.seal().unwrap()];
        let mut t = Table::with(&main, &[permanent(json!([trigger]))], 2, |c| {
            c.format.format_id = "subgame".into();
            c.format.starting_hand_size = 5;
        });
        t.spawn(UNIT, P2);
        t.sandbox(
            SandboxCommand::InjectTrigger {
                node: end_trigger("later", json!([gain(amount)])),
                controller: P2,
                source: None,
            },
            false,
        );
        t.act(P1, SPELL, None);
        t.play_until(
            |t, q| is_priority(q) && q.chooser == P1 && t.life(P2) == 19,
            choose(mode.into()),
        );
        assert_eq!(t.stack().len(), 1);
        t.act(P1, OTHER, None);
        t.pass_until(|t, _| t.session().parents.len() == 1);
        t.pass_until(|_, q| is_priority(q));
        t
    };
    for (first, second) in [((false, 1), (true, 1)), ((false, 1), (false, 2))] {
        let (mut real, mut forks) = (BTreeSet::new(), BTreeSet::new());
        for (mode, amount) in [first, second] {
            for sampled in [false, true] {
                let mut t = run(mode, amount);
                if sampled {
                    into_fork(&mut t, 3);
                }
                t.e.concede(t.id, P2).unwrap();
                assert!(t.session().parents.is_empty());
                t.pass_until(|_, q| is_priority(q));
                assert_eq!(t.stack().len(), 1);
                let to = if sampled { &mut forks } else { &mut real };
                to.insert(t.session().match_checkpoint());
            }
        }
        assert_eq!(real.len(), 2, "{first:?} {second:?}");
        assert_eq!(forks.len(), 1, "{first:?} {second:?}");
    }
}

/// REQ-API-004, CR 728.1, 730.1a. A child game that starts in a determinized fork and a game that
/// restarts there are parts of the fork, for the same viewers. In the match nobody is one.
#[test]
fn req_api_004_games_that_begin_in_a_fork_belong_to_it() {
    for id in ["native.subgame.start", "native.turn.restart_game"] {
        for sampled in [false, true] {
            let begin = spell(SPELL, json!([native(id, json!({}))]));
            let mut t = Table::with(&[begin], &[], 2, |c| {
                c.format.format_id = "subgame".into();
                c.format.starting_hand_size = 2;
            });
            if sampled {
                into_fork(&mut t, 3);
                assert!(try_fork(&mut t, P2, 3));
            }
            t.act(P1, SPELL, None);
            t.pass_until(|_, q| q.choice_type == ChoiceType::MulliganDecision);
            let viewers = sampled.then(|| BTreeSet::from([P1, P2]));
            assert_eq!(t.live().play.viewers, viewers, "{id}");
            t.pass_until(|_, q| is_priority(q));
            assert_eq!(t.live().play.viewers, viewers, "{id}");
        }
    }
}

/// REQ-API-004. A run from the recorded world of a fork gets only those answers of the match that
/// this one hasn't given yet.
#[test]
fn req_api_004_answers_of_the_match_are_counted_once() {
    let mut t = mode_under_control(None, P2, false);
    let (base, answers) = {
        let chunk = t.session().chunk.as_ref().unwrap();
        (chunk.base().clone(), chunk.answers().to_vec())
    };
    let total = answers.len() + 3;
    let decided = |n: usize| crate::choice::Decided {
        chooser: P2,
        decider: PlayerId::new(n as u64),
    };
    let mut world = base;
    world.play.begin_sample(P1);
    world.play.given = (0..total).map(decided).collect();
    let tap: Tap = Default::default();
    ChoiceSession::replay(world, procedure(Arc::clone(&tap)), &answers).unwrap();
    let left = read_tap(&tap).unwrap().play.given;
    let left: Vec<_> = left.iter().map(|d| d.decider.get()).collect();
    assert_eq!(left, [total - 3, total - 2, total - 1].map(|n| n as u64));
    t.answer(R::No);
}

/// Three items of a cost that share their objects: two creatures, one creature, and one with power
/// 3 or more.
fn shared_cost() -> Value {
    let having = |more: &[Value]| {
        let conditions = [&[json!({"pred": "IS_CREATURE"})], more].concat();
        json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": conditions})
    };
    let sacrifice = |selector: Value, n: i64| json!({"cost": "SACRIFICE", "selector": selector, "count": {"LITERAL": n}});
    let strong = json!({"pred": "POWER", "cmp": "GE", "value": {"LITERAL": 3}});
    json!([
        sacrifice(having(&[]), 2),
        sacrifice(having(&[]), 1),
        sacrifice(having(&[strong]), 1)
    ])
}

/// Player 1 with a permanent and a spell that have [`shared_cost`], four 3/3 creatures, four 1/1
/// ones and another 1/1 that gives all creatures +1/+1.
fn shared_cost_table() -> Table {
    let sized = |id: &str, power: i64, abilities: Value| {
        let mut d = card(id, "Creature", abilities);
        (d.faces[0].power, d.faces[0].toughness) = (
            Some(fineprint_dsl::expr::ValueExpressionAST::Literal(power)),
            Some(fineprint_dsl::expr::ValueExpressionAST::Literal(power)),
        );
        d.seal().unwrap()
    };
    let creatures = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    let boost = json!([{"kind": "STATIC", "abilityId": "b", "effects": [{"type": "CHAR",
        "layer": "7c", "affected": creatures,
        "modification": {"op": "MODIFY_PT", "power": 1, "toughness": 1}}]}]);
    let more = json!({"kind": "STATIC", "abilityId": "more", "functionsIn": ["STACK"],
        "effects": [{"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE", "keyword": "more",
            "optional": false, "cost": shared_cost()}]});
    let cast = json!([{"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}, more]);
    let use_it = json!([{"kind": "ACTIVATED", "abilityId": "go", "cost": shared_cost(),
        "effect": [gain(1)]}]);
    let others = [
        permanent(use_it),
        sized("test.live_small", 1, json!([])),
        sized("test.live_large", 3, json!([])),
        sized("test.live_leader", 1, boost),
    ];
    let mut t = Table::new(&[card(SPELL, "Instant", cast)], &others, 2);
    t.spawn(UNIT, P1);
    let names = [
        "large", "large", "small", "leader", "small", "large", "small", "large", "small",
    ];
    for name in names {
        t.spawn(&format!("test.live_{name}"), P1);
    }
    t
}

/// The usual answer, or with `last` the highest ids that a question for objects lists.
fn pick(q: &Q, last: bool) -> R {
    match &q.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } if last => {
            let n = usize::try_from(q.min).unwrap();
            let objects = candidates[candidates.len() - n..].to_vec();
            R::SubmitObjectSelection { objects }
        }
        _ => usual(q),
    }
}

/// What the rest of a payment shows, question by question, until the stack is empty again: the
/// question with its default, the checkpoint and the hash of the state.
fn rest_of_payment(t: &mut Table, last: bool) -> Vec<(String, String, String)> {
    let mut seen = vec![];
    loop {
        let q = t.question();
        let hash = format!("{:?}", t.live().state_hash());
        assert!(t.live().play.no_cost_is_being_paid(), "live state at {q:?}");
        let (default, bounds) = (&q.default_on_timeout, (q.min, q.max));
        let shown = format!("{:?} {:?} {bounds:?} {default:?}", q.chooser, q.payload);
        seen.push((shown, t.session().match_checkpoint(), hash));
        if is_priority(&q) && q.chooser == P1 && t.stack().is_empty() {
            return seen;
        }
        let answer = pick(&q, last);
        t.answer(answer);
    }
}

/// REQ-NFR-006, REQ-API-005, REQ-API-002, REQ-CORE-006, CR 601.2h, 602.2b: a match that is saved
/// and restored at any question of a payment, or forked there, goes on like the one that wasn't:
/// the same questions and defaults, checkpoints and hashes until the ability or spell has
/// resolved. What the payment keeps only while it is made is never there at a question.
#[test]
fn req_nfr_006_payment_goes_on_after_a_restore_and_in_a_fork() {
    for ability in [Some("go"), None] {
        for last in [false, true] {
            let begin = || {
                let mut t = shared_cost_table();
                t.act(P1, ability.map_or(SPELL, |_| UNIT), ability);
                t
            };
            let mut whole = begin();
            let life = whole.life(P1);
            let expected = rest_of_payment(&mut whole, last);
            assert_eq!(
                whole.life(P1),
                life + 1,
                "{ability:?} was paid and resolved"
            );
            let asked = |(q, ..): &&(String, String, String)| q.contains("candidates");
            assert_eq!(
                expected.iter().filter(asked).count(),
                3,
                "{ability:?} {last}"
            );
            whole.verify_replay();
            for at in 0..expected.len() - 1 {
                for fork in [false, true] {
                    let mut t = begin();
                    // The earlier questions, answered as before.
                    for _ in 0..at {
                        let answer = pick(&t.question(), last);
                        t.answer(answer);
                    }
                    if fork {
                        t.id = t.fork(None);
                    } else {
                        into_restored(&mut t);
                    }
                    let rest = rest_of_payment(&mut t, last);
                    assert_eq!(rest, expected[at..], "{ability:?} {last} {at} fork {fork}");
                }
            }
        }
    }
}
