// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Forks, edits and departures at a question that a resolution asks (#420; REQ-API-003,
//! REQ-API-004, REQ-CORE-001). Synthetic cards only.
use super::*;
use crate::api::test_support::*;
use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use crate::zones::{Position, ZoneId};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

const P3: PlayerId = PlayerId::new(3);
const SPELL: &str = "test.a_resolution_spell";
/// A creature that can be cast while its owner searches their library.
const SEARCHED: &str = "test.a_searched_unit";
const CASCADER: &str = "test.a_cascade_spell";
/// A creature that can be cast from exile while its owner cascades.
const CASCADED: &str = "test.a_cascaded_unit";

fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}

fn turn_effect(name: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": format!("native.turn.{name}"), "version": 1,
        "params": params})
}

fn gain(player: Value, n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": player, "amount": {"LITERAL": n}})
}

fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": [body]})
}

fn discover() -> Value {
    json!({"op": "DISCOVER", "n": {"LITERAL": 9}})
}

fn search(player: Value, to: &str) -> Value {
    json!({"op": "SEARCH_LIBRARY", "player": player, "count": {"LITERAL": 1}, "toZone": to,
        "selector": {"zones": ["LIBRARY"], "pred": "IS_CREATURE"}})
}

fn spell(effect: Value) -> CardDefinitionDSL {
    let mut d = variant(SPELL, SupportStatus::AutoParsed);
    let f = &mut d.faces[0];
    f.name = SPELL.into();
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    (f.power, f.toughness) = (None, None);
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let ability = json!({"kind": "SPELL", "abilityId": "run", "effect": effect});
    f.abilities = vec![serde_json::from_value(ability).unwrap()];
    d.seal().unwrap()
}

/// A free creature with a permission to be cast from `zone` during `what`.
fn castable(id: &str, cost: &str, zone: &str, what: &str) -> CardDefinitionDSL {
    let mut d = variant(id, SupportStatus::AutoParsed);
    let f = &mut d.faces[0];
    f.name = id.into();
    f.mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind": "STATIC", "abilityId": "cast", "functionsIn": [zone],
            "effects": [{"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST",
                "objects": {"ref": "SELF"}, what: true, "from": [zone]}]
        }))
        .unwrap(),
    ];
    d.seal().unwrap()
}

fn cascader() -> CardDefinitionDSL {
    let mut d = spell(json!([gain(you(), 1)]));
    d.card_def_id = CASCADER.into();
    let f = &mut d.faces[0];
    f.name = CASCADER.into();
    f.mana_cost = Some(ManaCostDSL::parse("{4}").unwrap());
    let cascade = json!({"kind": "KEYWORD", "abilityId": "cascade", "keyword": "CASCADE"});
    f.abilities.push(serde_json::from_value(cascade).unwrap());
    d.seal().unwrap()
}

fn cards() -> Vec<CardDefinitionDSL> {
    vec![
        castable(SEARCHED, "{0}", "LIBRARY", "duringSearch"),
        castable(CASCADED, "{1}", "EXILE", "asYouCascade"),
        cascader(),
    ]
}

/// `spells` copies of the spell and then `rest`.
fn deck(spells: u32, rest: &[(&str, u32)]) -> DeckSubmission {
    let mut deck = deck_of(SPELL, spells);
    for &(id, n) in rest {
        deck.main.extend(deck_of(id, n).main);
    }
    deck
}

struct Table {
    e: RulesEngine,
    id: MatchSessionId,
}

impl Table {
    /// Player 1 starts and has a spell with `effect`. Everybody draws `hand` cards.
    fn new(effect: Value, decks: Vec<DeckSubmission>, hand: u32, seed: u64) -> Table {
        let mut e = engine();
        let report = e.register_card_definitions([vec![spell(effect)], cards()].concat());
        assert!(report.rejected.is_empty(), "{report:?}");
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.players.max = u64::try_from(decks.len()).unwrap().try_into().unwrap();
        cfg.format.deck.max_copies = 60;
        cfg.format.starting_hand_size = hand;
        cfg.format.deck_lists_open = true;
        cfg.format.allow_engine_undo = true;
        cfg.starting_player = Some(P1);
        cfg.decks = decks;
        let id = e.create_match(cfg, seed).unwrap();
        Table { e, id }
    }

    /// Two or more players whose whole hand is known: spells for the first, creatures for all.
    fn simple(effect: Value, players: usize) -> Table {
        let mut decks = vec![deck(20, &[])];
        decks.resize(players, deck_of(GREEN, 20));
        Table::new(effect, decks, 1, 7)
    }

    fn session(&self, id: MatchSessionId) -> &Session {
        self.e.session(id).unwrap()
    }

    /// The question in the numbering of the current run.
    fn local(&self, id: MatchSessionId) -> &PendingChoiceRequest {
        self.session(id).chunk.as_ref().unwrap().pending().unwrap()
    }

    fn at_boundary(&self, id: MatchSessionId) -> bool {
        boundary(&self.session(id).live, self.local(id))
    }

    fn answer(&mut self, id: MatchSessionId, response: ChoiceResponse) {
        let q = self.e.get_pending_choice(id).unwrap().unwrap();
        let request_id = q.request_id;
        let action = PlayerAction::Respond {
            request_id,
            response,
        };
        self.e.submit_action(id, q.chooser, action).unwrap();
    }

    /// Casts the spell and answers until a question of the resolution cites `cr`.
    fn cast_until(&mut self, cr: &str) {
        while self.local(self.id).choice_type != ChoiceType::PriorityAction
            || self.local(self.id).chooser != P1
        {
            play(&mut self.e, self.id, 1);
        }
        let crate::choice::ChoicePayload::PriorityAction { actions, .. } =
            self.local(self.id).payload.clone()
        else {
            panic!("priority");
        };
        let w = &self.session(self.id).live;
        let spell = |id| {
            let name = &w.defs[&w.zones.object(id).unwrap().card].card_def_id;
            name == SPELL || name == CASCADER
        };
        let cast = actions
            .into_iter()
            .find(|a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if spell(*object)));
        self.answer(self.id, cast.expect("castable"));
        self.until(self.id, cr);
    }

    /// Answers with yes or the default until a question cites `cr`.
    fn until(&mut self, id: MatchSessionId, cr: &str) {
        for _ in 0..40 {
            let q = self.local(id).clone();
            if q.reason.cr == cr {
                return;
            }
            let yes = q.validate(&ChoiceResponse::Yes).is_ok();
            self.answer(
                id,
                if yes {
                    ChoiceResponse::Yes
                } else {
                    q.default_on_timeout
                },
            );
        }
        panic!("{cr} not reached: {:?}", self.local(id));
    }

    fn fork(&mut self, viewer: Option<PlayerId>, salt: u64) -> MatchSessionId {
        let options = ForkOptions {
            determinize_for: viewer,
            fork_salt: Some(salt),
            ..Default::default()
        };
        self.e.fork_match(self.id, options).unwrap()
    }

    fn edit(
        &mut self,
        id: MatchSessionId,
        command: SandboxCommand,
        settle: bool,
    ) -> Result<StepResult, ApiError> {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: settle,
        };
        self.e.execute_sandbox_command(id, &request)
    }

    /// The active players of the next `n` turns that begin, the current one first.
    fn turns(&mut self, id: MatchSessionId, n: usize) -> Vec<PlayerId> {
        let mut seen = Vec::new();
        let mut out = Vec::new();
        while out.len() < n {
            let turn = self.session(id).live.game.turn();
            let number = turn.turn_number();
            if !seen.contains(&number) {
                seen.push(number);
                out.push(turn.active_player().unwrap());
            }
            play(&mut self.e, id, 1);
        }
        out
    }

    fn life(&self, id: MatchSessionId, p: PlayerId) -> i64 {
        self.session(id).live.game.player(p).unwrap().life()
    }

    fn library(&self, id: MatchSessionId, p: PlayerId) -> Vec<CardId> {
        let w = &self.session(id).live;
        let ids = w.zones.contents(ZoneId::Library(p));
        ids.iter()
            .map(|&o| w.zones.object(o).unwrap().card)
            .collect()
    }

    fn name(&self, id: MatchSessionId, card: CardId) -> String {
        self.session(id).live.defs[&card].card_def_id.clone()
    }

    fn save(&self, id: MatchSessionId) -> Vec<u8> {
        self.e.serialize_state(id).unwrap()
    }
}

fn set_life(player: PlayerId, n: i64) -> SandboxCommand {
    SandboxCommand::MutatePlayer {
        player,
        mutations: vec![PlayerMutation::SetLife(n)],
    }
}

fn verify_replay(t: &Table, id: MatchSessionId) {
    let log = t.e.export_replay_log(id).unwrap();
    let log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
    let mut cards = defs();
    cards.push(t.e.cards[SPELL].clone());
    cards.extend(self::cards());
    RulesEngine::new()
        .load_replay_log(&log, &cards, None)
        .unwrap();
}

fn questions() -> [(&'static str, Value); 2] {
    [
        ("CR 608.2d", may(gain(you(), 1))),
        ("CR 701.57a", discover()),
    ]
}

/// REQ-API-004, REQ-CORE-001, CR 500.7: an extra turn that the resolution added before its
/// question is taken once in a fork, a determinized fork and after a restore.
#[test]
fn req_api_004_fork_inside_resolution_adds_a_turn_once() {
    for (cr, question) in questions() {
        let mut t = Table::simple(json!([turn_effect("extra_turn", json!({})), question]), 2);
        t.cast_until(cr);
        if cr == "CR 701.57a" {
            // The offer to cast follows the choice to do so.
            t.answer(t.id, ChoiceResponse::Yes);
            assert_eq!(t.local(t.id).choice_type, ChoiceType::PriorityAction);
        }
        let asked = t.local(t.id).clone();
        let mut forks = vec![t.fork(None, 0), t.fork(Some(P1), 3), t.fork(Some(P2), 4)];
        let copy = t.e.deserialize_state(&t.save(forks[1])).unwrap();
        forks.push(copy);
        forks.push(t.id);
        for id in forks {
            let q = t.local(id);
            assert_eq!(
                (q.chooser, q.choice_type, &q.reason),
                (asked.chooser, asked.choice_type, &asked.reason)
            );
            assert!(!t.at_boundary(id));
            assert_eq!(t.turns(id, 4), [P1, P1, P2, P1], "{cr}");
        }
    }
}

/// REQ-API-003, REQ-CORE-001, CR 500.7: an edit at such a question applies once and keeps the
/// question, whether it settles or not, and the replay still verifies.
#[test]
fn req_api_003_edit_inside_resolution_keeps_the_question() {
    for settle in [false, true] {
        for (cr, question) in questions() {
            let effect = json!([turn_effect("extra_turn", json!({})), question]);
            let mut t = Table::simple(effect, 2);
            t.cast_until(cr);
            if cr == "CR 701.57a" {
                t.answer(t.id, ChoiceResponse::Yes);
            }
            let asked = t.local(t.id).clone();
            t.edit(t.id, set_life(P2, 33), settle).unwrap();
            let q = t.local(t.id);
            assert_eq!(
                (q.chooser, q.choice_type, &q.reason),
                (asked.chooser, asked.choice_type, &asked.reason)
            );
            assert_eq!(t.life(t.id, P2), 33);
            let copy = t.e.deserialize_state(&t.save(t.id)).unwrap();
            for id in [copy, t.id] {
                assert_eq!(t.turns(id, 4), [P1, P1, P2, P1], "{cr} {settle}");
            }
            verify_replay(&t, t.id);
        }
    }
}

/// REQ-API-003: a settled edit that would put something else on top of the stack is refused at
/// a question of the resolution, and the match goes on as if nothing had happened.
#[test]
fn req_api_003_refused_edit_leaves_the_resolution_alone() {
    let mut t = Table::simple(json!([may(gain(you(), 1))]), 2);
    play(&mut t.e, t.id, 2);
    let spawn = SandboxCommand::SpawnCard {
        card_def_id: GREEN.into(),
        zone: ZoneId::Battlefield,
        position: Position::Bottom,
        owner: P2,
        controller: P2,
        face_down: false,
    };
    t.edit(t.id, spawn, false).unwrap();
    let object = t.session(t.id).live.zones.contents(ZoneId::Battlefield)[0];
    let inject = SandboxCommand::InjectTrigger {
        node: json!({"abilityId": "dies", "kind": "TRIGGERED",
            "trigger": {"mode": "EVENT", "event": {"kind": "DIES", "subject": {"ref": "SELF"}}},
            "effect": [may(gain(you(), 5))]}),
        controller: P1,
        source: Some(object),
    };
    t.edit(t.id, inject, false).unwrap();
    t.cast_until("CR 608.2d");
    let before = t.local(t.id).clone();
    let view = t.e.get_omniscient_state(t.id).unwrap();
    let moved = SandboxCommand::MoveObject {
        object,
        to: ZoneId::Graveyard(P2),
        position: Position::Top,
        bypass_replacements: true,
        bypass_triggers: false,
    };
    let refused = t.edit(t.id, moved, true).unwrap_err();
    assert!(
        matches!(refused, ApiError::IllegalResponse(_)),
        "{refused:?}"
    );
    assert_eq!(t.local(t.id), &before);
    assert_eq!(t.e.get_omniscient_state(t.id).unwrap(), view);
    t.answer(t.id, ChoiceResponse::Yes);
    assert_eq!(t.life(t.id, P1), 21);
    assert!(t.at_boundary(t.id));
}

/// REQ-API-003, REQ-FMT-003, CR 800.4a: a player who concedes at another player's question is
/// out at once, the question stays, and the resolution goes on, also in a fork and after an
/// edit made at that question. This covers the windows that look like a priority grant.
#[test]
fn req_api_003_departure_inside_resolution_is_kept() {
    // Player 3 gave the pass that started the resolution, which an edit resumes.
    for (edited, leaver) in [None, Some(false), Some(true)]
        .into_iter()
        .flat_map(|e| [(e, P2), (e, P3)])
    {
        let other = if leaver == P2 { P3 } else { P2 };
        for (cr, question) in questions() {
            let effect = json!([turn_effect("extra_turn", json!({})), question]);
            let mut t = Table::simple(effect, 3);
            t.cast_until(cr);
            if cr == "CR 701.57a" {
                t.answer(t.id, ChoiceResponse::Yes);
            }
            let asked = t.local(t.id).reason.clone();
            if let Some(settle) = edited {
                t.edit(t.id, set_life(other, 33), settle).unwrap();
            }
            t.e.concede(t.id, leaver).unwrap();
            assert_eq!(t.local(t.id).reason, asked);
            let fork = t.fork(Some(P1), 5);
            let copy = t.e.deserialize_state(&t.save(t.id)).unwrap();
            for id in [fork, copy, t.id] {
                assert_eq!(t.local(id).reason, asked);
                assert!(t.session(id).live.eliminated(leaver), "{cr} {edited:?}");
                assert_eq!(t.turns(id, 3), [P1, P1, other], "{cr} {edited:?}");
                assert!(t.session(id).live.eliminated(leaver));
            }
            verify_replay(&t, t.id);
        }
    }
}

/// REQ-API-003, REQ-API-004, REQ-TURN-003, CR 728.1: the mulligans of a game that restarts
/// inside a resolution are not those of the match, so an edit and a departure there continue
/// the resolution.
#[test]
fn req_api_003_mulligans_of_a_restarted_game_are_nested() {
    for what in 0..3 {
        let mut t = Table::simple(json!([turn_effect("restart_game", json!({}))]), 3);
        assert_eq!(t.local(t.id).choice_type, ChoiceType::MulliganDecision);
        assert!(ordinary(&t.session(t.id).live, t.local(t.id)));
        t.cast_until("103.5");
        assert_eq!(t.local(t.id).choice_type, ChoiceType::MulliganDecision);
        assert!(!ordinary(&t.session(t.id).live, t.local(t.id)));
        let chooser = t.local(t.id).chooser;
        match what {
            0 => t.e.concede(t.id, P3).map(|_| ()).unwrap(),
            1 => t.edit(t.id, set_life(P2, 33), true).map(|_| ()).unwrap(),
            _ => t.edit(t.id, set_life(P2, 33), false).map(|_| ()).unwrap(),
        }
        assert_eq!(t.local(t.id).choice_type, ChoiceType::MulliganDecision);
        assert_eq!(t.local(t.id).chooser, chooser);
        let copy = t.e.deserialize_state(&t.save(t.id)).unwrap();
        for id in [copy, t.id] {
            while !t.at_boundary(id) {
                play(&mut t.e, id, 1);
            }
            assert_eq!(t.session(id).live.game.turn().turn_number(), 1);
            assert_eq!(t.session(id).live.eliminated(P3), what == 0);
        }
        verify_replay(&t, t.id);
    }
}

/// REQ-API-004, CR 701.57a: cards that the resolution exiled face up keep their identity and
/// library index in a sample, so the viewer is asked about the same card.
#[test]
fn req_api_004_shown_cards_keep_identity_and_index() {
    let library = [(GREEN, 6), (RED, 6), (BLUE, 6), (BLACK, 6)];
    for viewer in [P1, P2] {
        for seed in 1..6 {
            let decks = vec![deck(8, &library), deck_of(GREEN, 9)];
            let effect = json!([gain(you(), 1), discover()]);
            let mut t = Table::new(effect, decks, 7, seed);
            t.cast_until("CR 701.57a");
            t.answer(t.id, ChoiceResponse::Yes);
            let before = t.library(t.id, P1);
            let exiled = t.local(t.id).reason.source.unwrap();
            let s = t.session(t.id);
            let now = s.live.unfinished(t.local(t.id)).unwrap();
            let last = now.zones.object(exiled).unwrap().card;
            let shown = before.iter().position(|&c| c == last).unwrap() + 1;
            let known = Shown::of(&s.live, Some(t.local(t.id)), viewer);
            assert_eq!(known.cards.len(), shown);
            let mut moved = false;
            for salt in 0..6 {
                let f = t.fork(Some(viewer), salt);
                assert_eq!(t.local(f).reason.source, Some(exiled));
                let sampled = t.library(f, P1);
                for (&card, &same) in before[..shown].iter().zip(&sampled) {
                    assert_eq!(card, same);
                    assert_eq!(t.name(f, card), t.name(t.id, card));
                }
                moved |= sampled[shown..] != before[shown..];
            }
            assert!(moved, "the rest stays hidden");
        }
    }
}

/// REQ-API-002, REQ-CORE-004, CR 608.2d, CR 701.17a: the advice names the cards that the
/// resolution moved before its question, which the player view does not hold yet.
#[test]
fn req_api_002_advice_shows_cards_moved_by_the_resolution() {
    let milled = json!({"conditions": [{"pred": "SAME_AS", "ref": "BOUND", "var": "$moved"},
        {"pred": "IS_CREATURE"}], "op": "AND", "zones": ["GRAVEYARD"]});
    let effect = json!([{"op": "FOLLOW_MOVE", "bind": "$moved", "body": [
        {"op": "MILL", "player": you(), "count": {"LITERAL": 3}},
        {"op": "CHOOSE_FROM", "bind": "$taken", "body": [
            {"op": "MOVE", "objects": {"ref": "BOUND", "var": "$taken"}, "toZone": "HAND"}],
            "choice": {"kind": "OBJECTS", "chooser": you(), "min": {"LITERAL": 0},
                "max": {"LITERAL": 1}, "candidates": {"SELECTOR": milled}}}]}]);
    let decks = vec![deck(4, &[(GREEN, 20)]), deck_of(GREEN, 20)];
    let mut t = Table::new(effect, decks, 7, 3);
    t.cast_until("CR 608.2d");
    let q = t.e.get_pending_choice(t.id).unwrap().unwrap();
    let crate::choice::ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload else {
        panic!("{q:?}");
    };
    assert!(!candidates.is_empty());
    let advice = t.e.choice_advice(t.id, P1, q.request_id).unwrap();
    assert_eq!(advice.shown.len(), 3);
    assert!(
        advice
            .shown
            .iter()
            .all(|s| s.zone == "graveyards" && s.card.card_def_id.is_some())
    );
    let view = t.e.get_player_view(t.id, Viewer::Player(P1)).unwrap();
    let view = json!(view).to_string();
    for id in candidates {
        let id = crate::view::object_wire(*id);
        assert!(advice.shown.iter().any(|s| s.card.object_id == id));
        assert!(!view.contains(&format!("\"{id}\"")));
    }
}

/// REQ-API-002, REQ-CORE-004, CR 701.9b, CR 701.20a: the advice shows a hand that was revealed to
/// the chooser, with the object ids of the candidates only, and nothing of a hand that was not.
#[test]
fn req_api_002_advice_shows_only_a_revealed_hand() {
    let foe = json!({"ref": "EACH_OPPONENT"});
    let hand = json!({"player": foe, "pred": "OWNED_BY"});
    let creatures =
        json!({"op": "AND", "zones": ["HAND"], "conditions": [hand, {"pred": "IS_CREATURE"}]});
    let discard = json!({"op": "DISCARD", "player": foe, "count": {"LITERAL": 1}, "choice": {
        "kind": "OBJECTS", "chooser": you(), "min": {"LITERAL": 1}, "max": {"LITERAL": 1},
        "candidates": {"SELECTOR": creatures}}});
    let reveal = json!({"op": "REVEAL",
        "objects": {"player": foe, "pred": "OWNED_BY", "zones": ["HAND"]}});
    for (seed, revealed) in [(1, true), (3, true), (1, false)] {
        let effect = if revealed {
            json!([reveal, discard])
        } else {
            json!([discard])
        };
        let mut mixed = deck_of(GREEN, 10);
        mixed.main.extend(deck_of(CASCADER, 10).main);
        let mut t = Table::new(effect, vec![deck(20, &[]), mixed], 6, seed);
        t.cast_until("CR 701.9b");
        let q = t.e.get_pending_choice(t.id).unwrap().unwrap();
        let crate::choice::ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload else {
            panic!("{q:?}");
        };
        let shown = t.e.choice_advice(t.id, P1, q.request_id).unwrap().shown;
        if !revealed {
            assert!(shown.is_empty(), "{shown:?}");
            continue;
        }
        let in_hand = t.session(t.id).live.zones.contents(ZoneId::Hand(P2)).len();
        assert_eq!(shown.len(), in_hand);
        assert!(
            shown
                .iter()
                .all(|s| s.zone == "hands" && s.card.card_def_id.is_some())
        );
        let named: BTreeSet<_> = shown
            .iter()
            .map(|s| s.card.object_id.clone())
            .filter(|id| id.starts_with("OBJ_"))
            .collect();
        let asked: BTreeSet<_> = candidates
            .iter()
            .map(|&id| crate::view::object_wire(id))
            .collect();
        assert_eq!(named, asked);
    }
}

/// REQ-API-004, CR 734.1, CR 701.23a: the window of another player's search is hidden. A sample
/// continues at the next question if it has no such window, passes one that only it has, and
/// never tells which of both the match had.
#[test]
fn req_api_004_hidden_search_window_neither_fails_nor_leaks() {
    let effect = json!([
        turn_effect("extra_turn", json!({})),
        search(json!({"players": "ALL_PLAYERS"}), "GRAVEYARD"),
        may(gain(you(), 1))
    ]);
    // Whether the match had the window, and whether the sample did.
    let mut seen = BTreeSet::new();
    let window = |t: &Table, id| {
        let answers = t.session(id).chunk.as_ref().unwrap().answers();
        let passes = answers
            .iter()
            .rev()
            .take_while(|a| **a != ChoiceResponse::Yes);
        // The first pass starts the resolution.
        passes
            .filter(|a| **a == ChoiceResponse::PassPriority)
            .count()
    };
    for seed in 0..12 {
        let mut theirs = deck_of(GREEN, 8);
        theirs.main.extend(deck_of(SEARCHED, 1).main);
        let mut t = Table::new(effect.clone(), vec![deck(11, &[]), theirs], 4, seed);
        t.cast_until("CR 608.2d");
        let held = t.session(t.id).live.zones.contents(ZoneId::Hand(P2));
        let live = &t.session(t.id).live;
        let had = !held
            .iter()
            .any(|&o| live.defs[&live.zones.object(o).unwrap().card].card_def_id == SEARCHED);
        assert!(window(&t, t.id) >= usize::from(had));
        for salt in 0..6 {
            let f = t.fork(Some(P1), salt);
            assert_eq!(t.local(f).reason.cr, "CR 608.2d");
            assert_eq!(t.local(f).chooser, P1);
            seen.insert((had, window(&t, f)));
            assert_eq!(t.turns(f, 3), [P1, P1, P2]);
        }
    }
    let all = [(false, 1), (false, 2), (true, 1), (true, 2)];
    assert_eq!(seen, BTreeSet::from(all));
}

/// REQ-API-004, REQ-FMT-003, CR 800.4a, CR 734.1: a departure at a question of the resolution
/// stays at that question in a sample with a window more or less than the match.
#[test]
fn req_api_004_departure_after_a_hidden_window_keeps_its_place() {
    let effect = json!([
        search(json!({"ref": "EACH_OPPONENT"}), "GRAVEYARD"),
        may(gain(you(), 1)),
        may(gain(json!({"ref": "EACH_OPPONENT"}), 2))
    ]);
    for seed in 0..6 {
        let mut theirs = deck_of(GREEN, 8);
        theirs.main.extend(deck_of(SEARCHED, 1).main);
        let decks = vec![deck(11, &[]), theirs, deck(9, &[])];
        let mut t = Table::new(effect.clone(), decks, 4, seed);
        t.cast_until("CR 608.2d");
        t.e.concede(t.id, P3).unwrap();
        t.answer(t.id, ChoiceResponse::Yes);
        assert_eq!(t.local(t.id).reason.cr, "CR 608.2d");
        for salt in 0..6 {
            let f = t.fork(Some(P1), salt);
            assert!(t.session(f).live.eliminated(P3));
            t.answer(f, ChoiceResponse::Yes);
            assert!(t.at_boundary(f));
            assert_eq!((t.life(f, P1), t.life(f, P2)), (21, 22));
        }
    }
}

/// REQ-CORE-001, CR 500.7: the recorded turn plan is the one before the resolution, both when
/// the resolution waits for an answer and when it fails.
#[test]
fn req_core_001_recorded_plan_excludes_the_unfinished_resolution() {
    use crate::choice::{ChoiceContext, Interrupt};
    use crate::turn::HeartbeatHost;
    let effect = json!([turn_effect("extra_turn", json!({})), may(gain(you(), 1))]);
    let mut t = Table::simple(effect, 2);
    t.cast_until("CR 117.3");
    let plan = |w: &World| format!("{:?}", w.scheduler);
    let before = plan(&t.session(t.id).live);
    t.until(t.id, "CR 608.2d");
    assert_eq!(plan(&t.session(t.id).live), before);

    let mut w = t.session(t.id).live.clone();
    let mut choices = ChoiceContext::interactive();
    choices.plan = w.scheduler.clone();
    let result = w.resolve_top(&mut choices);
    assert!(matches!(result, Err(Interrupt::Pending(_))), "{result:?}");
    assert_eq!(format!("{:?}", choices.plan), before);
    // The context doesn't accept another question once one is open.
    let result = w.resolve_top(&mut choices);
    assert!(matches!(result, Err(Interrupt::Error(_))), "{result:?}");
    assert_eq!(format!("{:?}", choices.plan), before);
}

/// REQ-API-004, CR 701.57a, CR 702.85b, CR 734.1: a window of a resolution that looks like a
/// priority grant is no place to continue from, and neither is a later question of the same
/// resolution. A fork still asks the same question.
#[test]
fn req_api_004_windows_of_a_resolution_are_no_boundary() {
    let search = json!([search(you(), "GRAVEYARD"), may(gain(you(), 1))]);
    let discover = json!([discover(), may(gain(you(), 1))]);
    let plain = deck_of(GREEN, 9);
    for (cr, effect, library) in [
        ("CR 734.1", search, deck(9, &[(SEARCHED, 9)])),
        ("CR 701.57a", discover, deck(20, &[])),
        ("CR 702.85b", json!([gain(you(), 1)]), {
            let mut d = deck_of(CASCADER, 7);
            d.main.extend(deck_of(CASCADED, 7).main);
            d
        }),
    ] {
        let mut t = Table::new(effect, vec![library, plain.clone()], 7, 3);
        if cr == "CR 702.85b" {
            use crate::mana::{ManaType, ManaUnit};
            play(&mut t.e, t.id, 2);
            let unit = ManaUnit::new(ManaType::Colorless, ObjectId::new(5));
            let pool = SandboxCommand::MutatePlayer {
                player: P1,
                mutations: vec![PlayerMutation::SetManaPool(vec![unit; 4])],
            };
            t.edit(t.id, pool, false).unwrap();
        }
        assert!(t.at_boundary(t.id) || t.local(t.id).choice_type == ChoiceType::MulliganDecision);
        t.cast_until(cr);
        while t.local(t.id).choice_type != ChoiceType::PriorityAction {
            t.answer(t.id, ChoiceResponse::Yes);
        }
        assert_eq!(t.local(t.id).reason.cr, cr);
        for next in [cr, "CR 608.2d"] {
            if next != cr {
                if cr == "CR 702.85b" {
                    break;
                }
                t.answer(t.id, ChoiceResponse::PassPriority);
                t.until(t.id, next);
            }
            assert!(!t.at_boundary(t.id), "{cr} {next}");
            for viewer in [None, Some(P1), Some(P2)] {
                let f = t.fork(viewer, 9);
                assert_eq!(t.local(f).reason.cr, next, "{cr} {viewer:?}");
                assert_eq!(t.local(f).chooser, P1);
                assert!(!t.at_boundary(f));
            }
        }
        while !t.at_boundary(t.id) {
            play(&mut t.e, t.id, 1);
        }
    }
}

/// REQ-API-004, CR 734.1: a fork made while another player looks through their library shows no
/// difference between a sample with the window and one without it: both fork.
#[test]
fn req_api_004_fork_at_a_hidden_window_goes_on_without_it() {
    let effect = json!([
        turn_effect("extra_turn", json!({})),
        search(json!({"ref": "EACH_OPPONENT"}), "GRAVEYARD"),
        may(gain(you(), 1))
    ]);
    let mut reached = BTreeSet::new();
    for seed in 0..12 {
        let mut theirs = deck_of(GREEN, 6);
        theirs.main.extend(deck_of(SEARCHED, 1).main);
        let mut t = Table::new(effect.clone(), vec![deck(11, &[]), theirs], 4, seed);
        let hand = t.session(t.id).live.zones.contents(ZoneId::Hand(P2));
        let live = &t.session(t.id).live;
        let held = hand
            .iter()
            .any(|&o| live.defs[&live.zones.object(o).unwrap().card].card_def_id == SEARCHED);
        if held {
            continue;
        }
        t.cast_until("CR 734.1");
        for salt in 0..8 {
            let f = t.fork(Some(P1), salt);
            let q = t.local(f);
            assert_eq!(q.chooser, P2);
            assert!(!t.at_boundary(f));
            reached.insert(q.reason.cr.clone());
            assert_eq!(t.turns(f, 3), [P1, P1, P2]);
        }
        // The searcher is asked about the same card.
        let f = t.fork(Some(P2), 3);
        assert_eq!(t.local(f).payload, t.local(t.id).payload);
    }
    let both = ["CR 701.23a", "CR 734.1"].map(str::to_owned);
    assert_eq!(reached, BTreeSet::from(both));
}

/// REQ-API-004, CR 701.23a: a card that another player chose in secret and brought out is chosen
/// again in the sample; a choice that shows nothing is made anew.
#[test]
fn req_api_004_secret_choice_that_brought_a_card_out_is_repeated() {
    let opponent = json!({"ref": "EACH_OPPONENT"});
    for to in ["GRAVEYARD", "HAND"] {
        let mut effect = search(opponent.clone(), to);
        effect["choice"] = json!({"chooser": opponent, "kind": "OBJECTS", "hidden": true});
        let theirs = [(RED, 4), (BLUE, 4), (GREEN, 4)];
        let mut other = deck_of(BLACK, 1);
        for (id, n) in theirs {
            other.main.extend(deck_of(id, n).main);
        }
        let effect = json!([effect, may(gain(you(), 1))]);
        let mut t = Table::new(effect, vec![deck(11, &[]), other], 4, 5);
        t.cast_until("CR 701.23a");
        assert_eq!(t.local(t.id).chooser, P2);
        let library = t.session(t.id).live.zones.contents(ZoneId::Library(P2));
        let hand = t.session(t.id).live.zones.len(ZoneId::Hand(P2));
        let card = t.session(t.id).live.zones.object(library[3]).unwrap().card;
        t.answer(
            t.id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![library[3]],
            },
        );
        for salt in 0..6 {
            let f = t.fork(Some(P1), salt);
            assert_eq!(t.local(f).reason.cr, "CR 608.2d");
            let now = t.session(f).live.unfinished(t.local(f)).unwrap();
            let zone = now.zones.object(now.zones.object_of_card(card).unwrap());
            let zone = zone.unwrap().zone;
            if to == "GRAVEYARD" {
                assert_eq!(zone, ZoneId::Graveyard(P2));
                assert_eq!(t.name(f, card), t.name(t.id, card));
            } else {
                // Which card it was stays hidden, but not that one card came to the hand.
                assert!(matches!(zone, ZoneId::Library(P2) | ZoneId::Hand(P2)));
                assert_eq!(now.zones.len(ZoneId::Hand(P2)), hand + 1);
            }
        }
    }
}

/// REQ-API-004: a random result with few possible outcomes that the viewer saw during the
/// resolution is the same in the sample.
#[test]
fn req_api_004_random_result_of_the_resolution_is_kept() {
    let discard = json!({"op": "DISCARD", "player": {"ref": "EACH_OPPONENT"},
        "count": {"LITERAL": 1}, "choice": {"chooser": {"ref": "EACH_OPPONENT"},
            "kind": "OBJECTS", "random": true}});
    let effect = json!([discard, may(gain(you(), 1))]);
    let mut other = deck_of(RED, 5);
    other.main.extend(deck_of(BLUE, 5).main);
    let mut t = Table::new(effect, vec![deck(9, &[]), other], 3, 5);
    t.cast_until("CR 608.2d");
    let shown = Shown::of(&t.session(t.id).live, Some(t.local(t.id)), P1);
    let (&card, (_, zone)) = shown.cards.first_key_value().unwrap();
    assert_eq!((shown.cards.len(), *zone), (1, ZoneId::Graveyard(P2)));
    for salt in 0..12 {
        let f = t.fork(Some(P1), salt);
        assert!(shown.reached(&t.session(f).live, Some(t.local(f))));
        assert_eq!(t.name(f, card), t.name(t.id, card));
    }
    assert!(!shown.reached(&t.session(t.id).live, None));
}

/// REQ-API-004, CR 901.4: a plane that the resolution turned up stays the same plane in a
/// sample, although the recorded world still has it in the hidden deck.
#[test]
fn req_api_004_plane_turned_up_by_the_resolution_is_kept() {
    let plane = |i: u32| format!("test.a_plane_{i:02}");
    let base = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/layouts/plane_empty.json"
    ))
    .unwrap();
    let travel = json!({"op": "NATIVE_EFFECT", "id": "native.action.travel", "version": 1,
        "params": {}});
    let mut e = engine();
    let mut cards: Vec<_> = (0..10)
        .map(|i| {
            let mut d = base.clone();
            d.card_def_id = plane(i);
            d.faces[0].name = plane(i);
            d.seal().unwrap()
        })
        .collect();
    cards.push(spell(json!([travel, may(gain(you(), 1))])));
    let report = e.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format = crate::format::world_tour::preset();
    cfg.format.deck_lists_open = true;
    cfg.format.deck.min_main = 20;
    cfg.format.deck.max_copies = 60;
    for deck in &mut cfg.decks {
        *deck = deck_of(SPELL, 60);
        deck.command_zone = (0..10).map(plane).collect();
    }
    cfg.starting_player = Some(P1);
    let id = e.create_match(cfg, 11).unwrap();
    let mut t = Table { e, id };
    t.cast_until("CR 608.2d");
    let up = |t: &Table, id| {
        let w = &t.session(id).live;
        let card = *w.play.variants.decks[&P1].last().unwrap();
        (card, t.name(id, card))
    };
    let expected = up(&t, t.id);
    let mut rest = BTreeSet::new();
    for viewer in [P1, P2] {
        for salt in 0..6 {
            let f = t.fork(Some(viewer), salt);
            assert_eq!(up(&t, f), expected);
            let deck = t.session(f).live.play.variants.decks[&P1].clone();
            rest.insert(deck.iter().map(|&c| t.name(f, c)).collect::<Vec<_>>());
        }
    }
    assert!(rest.len() > 1, "the rest stays hidden");
}

/// REQ-API-004, CR 103.5, 103.6, 117.3, 508.1, 509.1, 514.1: every ordinary decision records the
/// state it starts from. A match continues from there, except before the first turn.
#[test]
fn req_api_004_ordinary_decisions_are_marked() {
    use crate::choice::{ChoicePayload, ChoiceTarget};
    let mut starter = variant("test.a_starting_unit", SupportStatus::AutoParsed);
    let keyword = json!({"abilityId": "begin", "kind": "KEYWORD",
        "keyword": "BEGIN_ON_BATTLEFIELD", "params": {}});
    let abilities = &mut starter.faces[0].abilities;
    abilities.push(serde_json::from_value(keyword).unwrap());
    let starter = starter.seal().unwrap();
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format.deck.max_copies = 60;
    cfg.format.starting_hand_size = 9;
    cfg.starting_player = Some(P1);
    cfg.decks = vec![deck_of(&starter.card_def_id, 20); 2];
    let mut e = engine();
    let report = e.register_card_definitions(vec![starter]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let id = e.create_match(cfg, 3).unwrap();
    let mut t = Table { e, id };
    let mut seen = BTreeSet::new();
    for _ in 0..60 {
        let q = t.local(t.id).clone();
        // CR 404.3. The order of cards put into a graveyard belongs to the action before it.
        let nested = q.choice_type == ChoiceType::OrderCards;
        assert_eq!(ordinary(&t.session(t.id).live, &q), !nested, "{q:?}");
        if nested {
            play(&mut t.e, t.id, 1);
            continue;
        }
        let opening = matches!(
            q.choice_type,
            ChoiceType::MulliganDecision | ChoiceType::PregameAction
        );
        assert_eq!(t.at_boundary(t.id), !opening);
        seen.insert(q.choice_type);
        let f = t.fork(None, 0);
        assert_eq!(t.local(f).choice_type, q.choice_type);
        assert_eq!(t.local(f).payload, q.payload);
        match &q.payload {
            ChoicePayload::PregameAction { eligible } => {
                let objects = vec![eligible[0]];
                t.answer(t.id, ChoiceResponse::SubmitPregame { objects });
            }
            ChoicePayload::DeclareAttackers { attackers, .. } if q.chooser == P1 => {
                let attacks = vec![(attackers[0].0, ChoiceTarget::Player(P2))];
                t.answer(t.id, ChoiceResponse::SubmitAttackers { attacks });
            }
            _ => drop(play(&mut t.e, t.id, 1)),
        }
    }
    let all = [
        ChoiceType::MulliganDecision,
        ChoiceType::PregameAction,
        ChoiceType::PriorityAction,
        ChoiceType::DeclareAttackers,
        ChoiceType::DeclareBlockers,
        ChoiceType::SelectObjectsFromZone,
    ];
    assert_eq!(seen, BTreeSet::from(all));
}

/// REQ-API-004, REQ-CORE-001, CR 500.7: a random result with so many possible outcomes that some
/// samples never show it again doesn't make the fork fail. It asks the same question, the shown
/// card keeps its identity and the turn is added once.
#[test]
fn req_api_004_random_result_that_does_not_recur_still_forks() {
    let discard = json!({"op": "DISCARD", "player": {"ref": "EACH_OPPONENT"},
        "count": {"LITERAL": 1}, "choice": {"chooser": {"ref": "EACH_OPPONENT"},
            "kind": "OBJECTS", "random": true}});
    let extra = turn_effect("extra_turn", json!({}));
    let effect = json!([extra, discard, may(gain(you(), 1))]);
    let mut other = deck_of(RED, 30);
    other.main.extend(deck_of(BLUE, 30).main);
    let mut t = Table::new(effect, vec![deck(60, &[]), other], 40, 5);
    t.cast_until("CR 608.2d");
    let asked = t.local(t.id).clone();
    let shown = Shown::of(&t.session(t.id).live, Some(&asked), P1);
    let (&card, _) = shown.cards.first_key_value().unwrap();
    let mut other_result = 0;
    for salt in 0..12 {
        let f = t.fork(Some(P1), salt);
        let q = t.local(f);
        assert_eq!(
            (q.chooser, q.choice_type, &q.reason),
            (asked.chooser, asked.choice_type, &asked.reason)
        );
        assert!(!t.at_boundary(f));
        assert_eq!(t.name(f, card), t.name(t.id, card));
        if !shown.reached(&t.session(f).live, Some(q)) {
            other_result += 1;
            if other_result == 1 {
                assert_eq!(t.turns(f, 3), [P1, P1, P2]);
            }
        }
    }
    assert!(other_result > 0, "the fallback was used");
}
