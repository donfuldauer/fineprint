// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How long a card in a hand stays revealed for forecast (CR 702.57b), miracle (CR 702.94b) and
//! ninjutsu (CR 702.49b), as every seat sees it (REQ-CORE-004, REQ-ZONE-001, REQ-API-004).
//! Black-box: public engine API and views only.
//!
//! Each answer runs the turn so far again, so the scenarios end turns early to stay fast.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::preset;
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{bytes, cfg, config_with, deck, scripted_answer, start};
use hand::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The card with the keyword.
const HERO: &str = "test.hero";
const PAD_A: &str = "test.pad_a";
const PAD_B: &str = "test.pad_b";
const RUNNER: &str = "test.runner";
const ROCK: &str = "test.rock";
const CONSOLE: &str = "test.console";
/// A creature with ward, for the opponents.
const GUARD: &str = "test.guard";
/// Sorceries that arrange the hands and libraries.
const DEAL: &str = "test.deal";
const TOP: &str = "test.top";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Forecast,
    /// Forecast with a target, a creature with ward that player 2 controls.
    AimedForecast,
    Miracle,
    Ninjutsu,
}
use Kind::*;
const KINDS: [Kind; 3] = [Forecast, Miracle, Ninjutsu];
const SEATS: [u64; 2] = [2, 3];

// ---------------------------------------------------------------------------------------------
// Cards.

fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn gain(n: u32) -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": n}}])
}
fn subtype(name: &str) -> Value {
    json!({"pred": "HAS_SUBTYPE", "value": {"name": name}})
}
/// One card with one of the subtypes that player 1 owns in `zone`.
fn one_of_mine(zone: &str, subtypes: &[&str]) -> Value {
    let kinds: Vec<_> = subtypes.iter().map(|s| subtype(s)).collect();
    json!({"zones": [zone], "count": {"LITERAL": 1}, "op": "AND", "conditions": [
        {"op": "OR", "conditions": kinds}, {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}]})
}
fn hero(kind: Kind) -> CardDefinitionDSL {
    let keyword = |name: &str, params: Value| json!({"kind": "KEYWORD", "abilityId": "k", "keyword": name, "params": params});
    let d = match kind {
        Forecast | AimedForecast => {
            let mut ability = json!({"kind": "ACTIVATED", "abilityId": "f", "cost": [free()],
                "effect": gain(3)});
            if kind == AimedForecast {
                ability["targets"] = json!([{"slot": 0, "min": 1, "max": 1, "selector":
                    {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}]);
            }
            let k = keyword("FORECAST", json!({"ability": ability}));
            card(HERO, "Creature", &["Elf"], "{5}", json!([k]))
        }
        Ninjutsu => {
            let k = keyword("NINJUTSU", json!({"cost": free()}));
            card(HERO, "Creature", &["Elf"], "{5}", json!([k]))
        }
        Miracle => {
            let k = keyword("MIRACLE", json!({"cost": free()}));
            let run = json!({"kind": "SPELL", "abilityId": "run", "effect": gain(3)});
            card(HERO, "Sorcery", &["Arcane"], "{5}", json!([run, k]))
        }
    };
    uncastable(d)
}
/// Without a mana cost the card cannot be cast from a hand (CR 118.6).
fn uncastable(mut d: CardDefinitionDSL) -> CardDefinitionDSL {
    d.faces[0].mana_cost = None;
    d.seal().unwrap()
}
fn mv(objects: Value, to: &str, position: &str) -> Value {
    json!({"op": "MOVE", "objects": objects, "toZone": to, "position": position})
}
/// The hero, a creature or a sorcery.
const HERO_KIN: [&str; 2] = ["Elf", "Arcane"];

/// "Each rock in a hand goes to the bottom of its owner's library, and each guard in an
/// opponent's hand enters the battlefield."
fn deal() -> CardDefinitionDSL {
    let rocks = json!({"zones": ["HAND"], "pred": "HAS_SUBTYPE", "value": {"name": "Clue"}});
    let guards = json!({"zones": ["HAND"], "op": "AND", "conditions": [subtype("Wall"),
        {"op": "NOT", "condition": {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}}]});
    let enter = json!({"op": "MOVE", "objects": guards, "toZone": "BATTLEFIELD"});
    let script = json!([mv(rocks, "LIBRARY", "BOTTOM"), enter]);
    sorcery(DEAL, Value::Null, script, &[])
}
/// "Put your older hero from your hand on top of your library."
fn top() -> CardDefinitionDSL {
    let script = json!([mv(one_of_mine("HAND", &HERO_KIN), "LIBRARY", "TOP")]);
    sorcery(TOP, Value::Null, script, &[])
}
/// An artifact with those of the free abilities below that a scenario needs. (Every ability
/// makes each priority slower.)
fn console(buttons: &[&str]) -> CardDefinitionDSL {
    let you = json!({"ref": "CONTROLLER"});
    let effect = |id: &str| {
        // The owner decides which card goes, and the opponents are not told: the modes are those
        // of [`mode_of`]. Of two copies the older one goes.
        let away = |kin: &[&str]| json!([mv(one_of_mine("HAND", kin), "LIBRARY", "BOTTOM")]);
        let stash = json!({"op": "CHOOSE_MODE", "chooser": you, "min": 1, "max": 1, "modes": [
            {"id": "a", "effect": away(&["Bear"])}, {"id": "b", "effect": away(&["Wolf"])},
            {"id": "h", "effect": away(&HERO_KIN)}]});
        let draw = |n: u32| json!({"op": "DRAW", "player": you, "count": {"LITERAL": n}});
        let show = |kin: &[&str]| json!([{"op": "REVEAL", "objects": one_of_mine("HAND", kin)}]);
        match id {
            // An unrelated hidden card leaves the hand, in two ways.
            "stash" => json!([stash]),
            "shuffle" => json!([stash, {"op": "SHUFFLE", "player": you}]),
            "draw" => json!([draw(1)]),
            "draw_two" => json!([draw(2)]),
            "draw_stash" => json!([draw(1), stash]),
            "fetch" => json!([{"op": "MOVE", "objects": one_of_mine("LIBRARY", &HERO_KIN),
                "toZone": "HAND"}]),
            "show" => show(&HERO_KIN),
            "show_pad" => show(&["Wolf"]),
            "end" => json!([{"op": "NATIVE_EFFECT", "id": "native.turn.end_turn", "version": 1,
                "params": {}}]),
            _ => panic!("no button {id}"),
        }
    };
    let all: Vec<_> = buttons
        .iter()
        .map(|id| {
            json!({"kind": "ACTIVATED", "abilityId": id, "cost": [free()],
                "effect": effect(id)})
        })
        .collect();
    card(CONSOLE, "Artifact", &[], "{0}", json!(all))
}

/// The mode of the console's "stash" that puts a card `name` away.
fn mode_of(name: &str) -> u32 {
    match name {
        PAD_A => 0,
        PAD_B => 1,
        _ => 2,
    }
}

// ---------------------------------------------------------------------------------------------
// The match.

struct Board {
    t: Table,
    kind: Kind,
    seats: u64,
    /// Of two copies, the older object is the one to be revealed.
    older: bool,
    /// Answers given so far.
    ticks: usize,
    /// The types of the domain events each seat was told, since they were last cleared.
    told: BTreeMap<u64, Vec<String>>,
}

impl Board {
    /// Player 1, in its first main phase, has the hero (twice if `twin` says whether the older
    /// copy is to be revealed), two of each pad and the console with the buttons "stash" and
    /// "end", those that `kind` needs and `extra`; the libraries hold rocks.
    fn new(kind: Kind, seats: u64, twin: Option<bool>, extra: &[&str]) -> Board {
        let older = twin == Some(true);
        let heroes = 1 + u32::from(twin.is_some());
        let mut buttons = vec!["stash", "end"];
        buttons.extend(match (kind, older) {
            (Miracle, true) => Some("draw_two"),
            (Miracle, false) => Some("draw"),
            _ => None,
        });
        buttons.extend(extra);
        let runners = u32::from(kind == Ninjutsu);
        let tops = match kind {
            Miracle => 1 + u32::from(older),
            _ => 0,
        };
        let pad = |id: &str, kin: &str| uncastable(card(id, "Creature", &[kin], "{5}", json!([])));
        let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
        let ward = json!([{"kind": "KEYWORD", "abilityId": "w", "keyword": "WARD",
            "params": {"cost": [{"cost": "PAY_MANA", "mana": "{5}"}]}}]);
        let guards = u32::from(kind == AimedForecast);
        let cards = [
            (card(GUARD, "Creature", &["Wall"], "{5}", ward), guards),
            (hero(kind), heroes),
            (pad(PAD_A, "Bear"), 2),
            (pad(PAD_B, "Wolf"), 2),
            (console(&buttons), 1),
            (deal(), 1),
            (top(), tops),
            (card(RUNNER, "Creature", &["Scout"], "{0}", haste), runners),
            (
                uncastable(card(ROCK, "Artifact", &["Clue"], "{5}", json!([]))),
                8,
            ),
        ];
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(cards.iter().map(|c| c.0.clone()).collect());
        assert!(report.rejected.is_empty(), "{report:?}");
        for r in engine.get_card_support_report() {
            assert!(r.faults.is_empty(), "{r:?}");
        }
        let mut config = if seats == 2 {
            cfg()
        } else {
            config_with(preset("multiplayer").unwrap(), vec![])
        };
        config.format.banlist_ref = None;
        config.format.deck.min_main = 1;
        config.format.deck.max_copies = 100;
        config.format.deck.max_main = Some(100);
        config.format.allow_engine_undo = true;
        // The first player of a multiplayer game draws.
        let left = u32::from(seats > 2);
        config.format.starting_hand_size = cards.iter().map(|c| c.1).sum::<u32>() - left;
        config.starting_player = Some(P1);
        let list: Vec<_> = cards
            .iter()
            .filter(|c| c.1 > 0)
            .map(|(c, n)| (c.card_def_id.as_str(), *n))
            .collect();
        config.decks = vec![deck(&list); usize::try_from(seats).unwrap()];
        let session = start(&mut engine, config, 7);
        let t = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        let mut b = Board {
            t,
            kind,
            seats,
            older,
            ticks: 0,
            told: BTreeMap::new(),
        };
        b.until("the first main phase", |b| {
            b.mine() && b.turn().1 == "PRECOMBAT_MAIN"
        });
        b.cast(DEAL);
        assert_eq!(
            b.permanents(GUARD).len(),
            (seats as usize - 1) * guards as usize
        );
        b.cast(CONSOLE);
        for _ in 0..runners {
            b.cast(RUNNER);
        }
        assert_eq!(
            b.names_in_hand().len(),
            (4 + heroes + guards + tops) as usize
        );
        for v in 2..=seats {
            assert_eq!(b.known(v), [""; 0], "nothing is known yet");
        }
        b
    }

    fn turn(&self) -> (u64, String) {
        let info = &self.t.view()["turnInfo"];
        let text = |k: &str| info[k].as_str().map(str::to_owned);
        let now = text("step").or_else(|| text("phase")).unwrap_or_default();
        (info["turnNumber"].as_u64().unwrap(), now)
    }
    fn has_priority(&self) -> bool {
        matches!(
            self.t.request().payload,
            ChoicePayload::PriorityAction { .. }
        )
    }
    /// Player 1 has priority.
    fn mine(&self) -> bool {
        self.has_priority() && self.t.request().chooser == P1
    }
    fn answer(&mut self, a: R) {
        self.t.answer(a);
        self.ticks += 1;
        for v in 1..=self.seats {
            let viewer = Viewer::Player(PlayerId::new(v));
            let events = self
                .t
                .engine
                .get_domain_events(self.t.session, viewer)
                .unwrap();
            let kinds = events
                .iter()
                .map(|e| json!(e)["type"].as_str().unwrap().to_owned());
            self.told.entry(v).or_default().extend(kinds);
        }
    }
    /// Yes to every optional question, priority passed, defaults otherwise.
    fn step(&mut self) {
        let q = self.t.request();
        let yes = q.validate(&R::Yes).is_ok();
        self.answer(if yes { R::Yes } else { scripted_answer(&q) });
    }
    fn until(&mut self, what: &str, goal: impl Fn(&Board) -> bool) {
        for _ in 0..300 {
            if goal(self) {
                return;
            }
            self.step();
        }
        panic!("not reached: {what}; {:?}", self.t.request());
    }
    fn stack(&self) -> Vec<ObjectId> {
        ids(&self.t.view()["zones"]["stack"], |_| true)
    }
    fn settle(&mut self) {
        self.until("an empty stack", |b| b.mine() && b.stack().is_empty());
    }
    /// Player 1's cards named `name` in its hand.
    fn in_hand(&self, name: &str) -> Vec<ObjectId> {
        ids(&self.t.view()["zones"]["hands"]["PLAYER_1"], |o| {
            o["cardDefId"] == name
        })
    }
    fn names_in_hand(&self) -> Vec<String> {
        let v = self.t.view();
        let all = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().iter();
        all.map(|o| o["cardDefId"].as_str().unwrap().to_owned())
            .collect()
    }
    fn permanents(&self, name: &str) -> Vec<ObjectId> {
        self.t
            .objects("battlefield", name)
            .iter()
            .map(object_id)
            .collect()
    }
    /// Player 1 casts a `name` card or uses the ability of one, leaving it on the stack.
    fn take(&mut self, name: &str, ability: Option<&str>) {
        self.until("priority of player 1", Board::mine);
        let all = if ability.is_some() && !self.permanents(name).is_empty() {
            self.permanents(name)
        } else {
            self.in_hand(name)
        };
        self.take_object(all[0], ability);
    }
    fn cast(&mut self, name: &str) {
        self.take(name, None);
        self.settle();
    }
    fn take_object(&mut self, id: ObjectId, ability: Option<&str>) {
        let q = self.t.request();
        let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
            panic!("no priority: {q:?}")
        };
        let action = actions
            .iter()
            .find(|a| match a {
                R::InitiateCast { object, .. } => ability.is_none() && *object == id,
                R::Activate { object, ability_id } => {
                    ability == Some(ability_id.as_str()) && *object == id
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("{id:?} {ability:?} not offered: {actions:?}"))
            .clone();
        self.answer(action);
        while !self.has_priority() {
            self.step();
        }
    }
    /// Player 1 uses `ability` of its console, and only that ability resolves.
    fn press(&mut self, ability: &str) {
        self.press_mode(ability, PAD_A);
    }
    fn press_mode(&mut self, ability: &str, card: &str) {
        self.until("priority of player 1", Board::mine);
        let before = self.stack();
        self.take_object(self.permanents(CONSOLE)[0], Some(ability));
        let own: Vec<_> = self
            .stack()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert_eq!(own.len(), 1, "{ability} is on the stack");
        for _ in 0..60 {
            if self.mine() && !self.stack().contains(&own[0]) {
                return;
            }
            if let ChoicePayload::ChooseModes { .. } = self.t.request().payload {
                let modes = vec![mode_of(card)];
                self.answer(R::SelectModes { modes });
            } else {
                self.step();
            }
        }
        panic!("{ability} does not resolve: {:?}", self.t.request());
    }
    /// Player 1 puts one of its `card`s from its hand into its library with the ability `how`.
    /// Returns the card that left.
    fn put_away(&mut self, how: &str, card: &str) -> ObjectId {
        let before = self.in_hand(card);
        let size = self.names_in_hand().len();
        self.press_mode(how, card);
        assert_eq!(self.names_in_hand().len(), size - 1, "one card left");
        let after = self.in_hand(card);
        let gone: Vec<_> = before.iter().filter(|id| !after.contains(id)).collect();
        assert_eq!(gone.len(), 1, "one {card} left");
        *gone[0]
    }
    /// A pad, unknown to the opponents, goes from player 1's hand into its library.
    fn stash_pad(&mut self) {
        let all = [PAD_A, PAD_B];
        let held = all.into_iter().find(|p| !self.in_hand(p).is_empty());
        self.put_away("stash", held.expect("a pad in the hand"));
    }

    /// The `cardDefId`s that `viewer` identifies in player 1's hand, sorted. Checks that every
    /// other card is an opaque slot (REQ-CORE-004).
    fn known(&self, viewer: u64) -> Vec<String> {
        let view = self.t.hand_view(PlayerId::new(viewer));
        let hand = view["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
        assert_eq!(hand.len(), self.names_in_hand().len(), "the hand size");
        let mut names = vec![];
        for o in hand {
            let name = o["cardDefId"].as_str();
            if viewer != 1 {
                assert_eq!(o["hidden"], name.is_none(), "{o}");
                assert!(o["objectId"].is_null() && o["cardId"].is_null(), "{o}");
            }
            names.extend(name.map(str::to_owned));
        }
        names.sort();
        names
    }
    /// Every opponent identifies exactly `want` in player 1's hand, and player 1 all of it.
    fn assert_known(&self, want: &[&str], when: &str) {
        let mut all = self.names_in_hand();
        all.sort();
        assert_eq!(self.known(1), all, "{:?}: the owner {when}", self.kind);
        for v in 2..=self.seats {
            assert_eq!(
                self.known(v),
                want,
                "{:?}: player {v} of {} {when}",
                self.kind,
                self.seats
            );
        }
    }
    /// What `viewer` knows to be in player 1's library.
    fn library(&self, viewer: u64) -> Vec<String> {
        let view = self.t.hand_view(PlayerId::new(viewer));
        let known = &view["zones"]["libraries"]["PLAYER_1"]["knownContents"];
        serde_json::from_value(known.clone()).unwrap()
    }
    /// The whole view of `viewer`, without what names or fingerprints the match itself.
    fn seen(&self, viewer: u64) -> Value {
        let mut v = self.t.hand_view(PlayerId::new(viewer));
        for k in ["matchId", "stateHash", "stateVersion", "sandboxed"] {
            v.as_object_mut().unwrap().remove(k).unwrap();
        }
        v
    }

    fn fork(&mut self, viewer: Option<u64>) -> MatchSessionId {
        let believed: BTreeMap<_, _> = [PAD_A, PAD_B].map(|id| (id.to_owned(), 40)).into();
        let lists = (1..=self.seats)
            .filter(|p| Some(*p) != viewer)
            .map(|p| (PlayerId::new(p), believed.clone()))
            .collect();
        let options = ForkOptions {
            determinize_for: viewer.map(PlayerId::new),
            fork_salt: Some(5),
            unknown_card_prior: UnknownCardPrior { lists },
        };
        self.t.engine.fork_match(self.t.session, options).unwrap()
    }
    /// Runs `f` in another session of the engine and comes back.
    fn within<T>(&mut self, session: MatchSessionId, f: impl FnOnce(&mut Board) -> T) -> T {
        let live = std::mem::replace(&mut self.t.session, session);
        let out = f(self);
        self.t.session = live;
        out
    }

    /// The part of [`Board::open`] before the card is revealed; the card is where it has to be.
    fn approach(&mut self) {
        match self.kind {
            Forecast | AimedForecast => {
                for _ in 0..self.seats {
                    self.end_the_turn();
                }
                assert_eq!(self.turn(), (self.seats + 1, "UPKEEP".into()));
            }
            Miracle => {
                self.cast(TOP);
                if self.older {
                    self.cast(TOP);
                }
                self.end_the_turn();
                assert_eq!(self.turn(), (2, "UPKEEP".into()));
            }
            Ninjutsu => {
                self.until("the attack", |b| {
                    matches!(
                        b.t.request().payload,
                        ChoicePayload::DeclareAttackers { .. }
                    )
                });
                let ChoicePayload::DeclareAttackers { attackers, .. } = self.t.request().payload
                else {
                    unreachable!()
                };
                self.answer(R::SubmitAttackers {
                    attacks: attackers.iter().map(|a| (a.0, a.1[0])).collect(),
                });
                self.until("declared blockers", |b| {
                    b.mine() && b.turn().1 == "DECLARE_BLOCKERS"
                });
            }
        }
    }
    /// The card is revealed and its ability is on the stack. Returns the card.
    fn open(&mut self) -> ObjectId {
        match self.kind {
            Forecast | AimedForecast | Ninjutsu => {
                let all = self.in_hand(HERO);
                let hero = if self.older {
                    all[0]
                } else {
                    all[all.len() - 1]
                };
                self.take_object(hero, Some("k.k0"));
                self.until("priority of player 1", Board::mine);
                hero
            }
            Miracle => {
                let before = self.in_hand(HERO);
                // The first card drawn is the older object.
                self.press(if self.older { "draw_two" } else { "draw" });
                let new = self.in_hand(HERO);
                *new.iter().find(|id| !before.contains(id)).unwrap()
            }
        }
    }
    /// What the opponents know in player 1's hand right after [`Board::open`]: ninjutsu returned
    /// an attacker from the battlefield (CR 702.49a), which everyone saw.
    fn at_open(&self) -> Vec<&'static str> {
        match self.kind {
            Ninjutsu => vec![HERO, RUNNER],
            _ => vec![HERO],
        }
    }
    /// The reveal ends and the card is still in the hand: the upkeep is over (forecast), the
    /// ability resolves without a cast (miracle), or the turn ends, which exiles the ability
    /// (ninjutsu).
    fn close(&mut self) {
        match self.kind {
            Forecast | AimedForecast => {
                self.until("the draw step", |b| b.mine() && b.turn().1 == "DRAW");
            }
            Miracle => self.decline(),
            Ninjutsu => self.end_the_turn(),
        }
        assert!(self.stack().is_empty());
        assert_ne!(self.in_hand(HERO), [], "it stays in the hand");
    }
    /// Resolves the stack and answers No to the question whether to cast the card (CR 702.94a).
    fn decline(&mut self) {
        while !(self.mine() && self.stack().is_empty()) {
            if self.t.request().validate(&R::Yes).is_ok() {
                self.answer(R::No);
            } else {
                self.step();
            }
        }
    }
    /// An effect ends the turn. Stops at the next priority of player 1.
    fn end_the_turn(&mut self) {
        let turn = self.turn().0;
        self.take(CONSOLE, Some("end"));
        self.until("the next turn", |b| b.mine() && b.turn().0 > turn);
    }
    fn concede(&mut self, player: u64) {
        let r = self
            .t
            .engine
            .concede(self.t.session, PlayerId::new(player))
            .unwrap();
        assert!(r.game_over.is_none(), "the game goes on");
    }
}

fn object_id(o: &Value) -> ObjectId {
    ObjectId::new(o["objectId"].as_str().unwrap()[4..].parse().unwrap())
}
fn ids(zone: &Value, want: impl Fn(&Value) -> bool) -> Vec<ObjectId> {
    let all = zone.as_array().unwrap().iter();
    all.filter(|o| want(o)).map(object_id).collect()
}

/// A match where the card is about to be revealed.
fn ready(kind: Kind, seats: u64, extra: &[&str]) -> Board {
    let mut b = Board::new(kind, seats, None, extra);
    b.approach();
    b.assert_known(&[], "before the reveal");
    b
}
/// A match in which the card is revealed, with its ability on the stack, and the card.
fn revealed(kind: Kind, seats: u64, extra: &[&str]) -> (Board, ObjectId) {
    let mut b = ready(kind, seats, extra);
    let hero = b.open();
    assert_eq!(b.stack().len(), 1);
    b.assert_known(&b.at_open(), "at the reveal");
    (b, hero)
}
/// The rest of the reveal, and after it.
fn rest_of_the_reveal(b: &mut Board, when: &str) {
    b.stash_pad();
    b.assert_known(&[HERO], &format!("while revealed, {when}"));
    b.close();
    b.assert_known(&[HERO], &format!("at the end, {when}"));
    b.stash_pad();
    b.assert_known(&[], &format!("after the end and a hidden move, {when}"));
}

// ---------------------------------------------------------------------------------------------
// Controls: the ordinary rules, without a lasting reveal.

/// REQ-CORE-004 (CR 701.20a), SRS 2.4. Control: a card that was only shown is forgotten when an
/// unseen card leaves the hand.
#[test]
fn req_core_004_control_shown_card_is_forgotten_after_a_hidden_move() {
    for seats in SEATS {
        for how in ["stash", "shuffle"] {
            let mut b = Board::new(Forecast, seats, None, &["show", "shuffle"]);
            b.press("show");
            b.assert_known(&[HERO], "after the look");
            b.put_away(how, PAD_A);
            b.assert_known(&[], how);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// While the card is revealed.

/// REQ-CORE-004, REQ-ZONE-001 (CR 702.57b, 702.94b, 702.49b, 701.20a). While the ability is on
/// the stack every seat identifies the card, whatever unseen cards leave the hand. The opponents
/// identify nothing else.
#[test]
fn req_core_004_revealed_card_outlasts_hidden_departures() {
    for seats in SEATS {
        for kind in KINDS {
            let (mut b, _) = revealed(kind, seats, &["shuffle"]);
            for (how, pad) in [("stash", PAD_A), ("shuffle", PAD_B), ("stash", PAD_A)] {
                b.put_away(how, pad);
                assert_eq!(b.stack().len(), 1, "the ability waits");
                b.assert_known(&[HERO], how);
            }
        }
    }
}

/// REQ-CORE-004, REQ-DSL-014 (CR 702.57b). The forecast card stays revealed for the rest of the
/// upkeep, after its ability resolved or was countered, and until the draw step begins. From
/// then on the players still know it, until a hidden move.
#[test]
fn req_core_004_forecast_lasts_until_the_upkeep_ends() {
    for seats in SEATS {
        for kind in [Forecast, AimedForecast] {
            let countered = kind == AimedForecast;
            let mut b = ready(kind, seats, &[]);
            b.open();
            // Ward counters the ability that player 1 does not pay for (CR 702.21a).
            assert_eq!(b.stack().len(), 1 + usize::from(countered));
            b.settle();
            assert_eq!(b.t.life(1), if countered { 20 } else { 23 });
            assert_eq!(b.turn().1, "UPKEEP");
            b.stash_pad();
            b.assert_known(&[HERO], "later in the upkeep");
            b.close();
            b.assert_known(&[HERO], "in the draw step");
            b.stash_pad();
            b.assert_known(&[], "after a hidden move in the draw step");
        }
    }
}

/// REQ-CORE-004, REQ-DSL-014 (CR 702.94b). The miracle card stays revealed until its ability
/// resolves. Declined, the players know it until a hidden move. Cast, it has left the hand.
#[test]
fn req_core_004_miracle_lasts_until_the_ability_resolves() {
    for seats in SEATS {
        let (mut b, _) = revealed(Miracle, seats, &[]);
        let cast = b.fork(None);
        rest_of_the_reveal(&mut b, "declined");
        assert_eq!(b.t.life(1), 20, "not cast");

        b.within(cast, |b| {
            b.stash_pad();
            b.settle();
            assert_eq!(b.t.life(1), 23, "cast");
            assert_eq!(b.t.count("graveyards", HERO), 1);
            b.assert_known(&[], "after the cast");
        });
    }
}

/// REQ-CORE-004 (CR 702.94b, 701.20a). The reveal covers the rest of the resolution that drew
/// the card, before the triggered ability is on the stack.
#[test]
fn req_core_004_miracle_lasts_before_the_trigger_is_on_the_stack() {
    for seats in SEATS {
        let mut b = ready(Miracle, seats, &["draw_stash"]);
        b.press("draw_stash");
        assert_eq!(b.stack().len(), 1, "the miracle ability");
        b.assert_known(&[HERO], "after a move in the same resolution");
    }
}

/// REQ-CORE-004 (CR 702.57b, 702.94b, 702.49b). An effect that ends the turn takes the ability
/// off the stack and ends the upkeep, so it ends each of the reveals.
#[test]
fn req_core_004_reveal_ends_with_the_turn() {
    // Ninjutsu: see `Board::close`.
    for kind in [Forecast, Miracle] {
        let (mut b, _) = revealed(kind, 2, &[]);
        b.stash_pad();
        b.assert_known(&[HERO], "with the ability on the stack");
        b.end_the_turn();
        assert_eq!(b.in_hand(HERO).len(), 1);
        b.assert_known(&[HERO], "in the next turn");
        b.stash_pad();
        b.assert_known(&[], "after a hidden move in the next turn");
    }
}

/// REQ-CORE-004, REQ-DSL-014 (CR 702.49a, 702.49b). Ninjutsu puts the card onto the battlefield.
/// The returned attacker is known by the ordinary rules only.
#[test]
fn req_core_004_ninjutsu_lasts_until_the_ability_resolves() {
    for seats in SEATS {
        let (mut b, _) = revealed(Ninjutsu, seats, &[]);
        b.stash_pad();
        b.assert_known(&[HERO], "with the ability on the stack");
        b.settle();
        assert_eq!(b.t.count("battlefield", HERO), 1);
        b.assert_known(&[], "after the ability resolved");
    }
}

// ---------------------------------------------------------------------------------------------
// The revealed card itself leaves the hand.

/// REQ-CORE-004, REQ-ZONE-001 (CR 701.20a, 400.7). Everyone sees that it is the revealed card
/// that leaves the hand, so they know it is in the library and still know the other card they
/// were shown. The reveal is then over.
#[test]
fn req_core_004_everyone_sees_the_revealed_card_leave() {
    for kind in KINDS {
        let (mut b, hero) = revealed(kind, 3, &["show_pad", "shuffle"]);
        b.press("show_pad");
        for how in ["stash", "shuffle"] {
            let copy = b.fork(None);
            b.within(copy, |b| {
                assert_eq!(b.put_away(how, HERO), hero);
                let mut rest = b.at_open();
                rest[0] = PAD_B;
                b.assert_known(&rest, "after the revealed card left");
                for v in 1..=b.seats {
                    let known = b.library(v);
                    assert!(
                        known.contains(&HERO.to_owned()),
                        "{kind:?}: player {v} saw the card go: {known:?}"
                    );
                }
                b.stash_pad();
                b.assert_known(&[], "after a hidden move");
            });
        }
    }
}

/// REQ-CORE-004, REQ-ZONE-001 (CR 400.7). A card that left the hand and came back is a new
/// object, which nobody revealed.
#[test]
fn req_core_004_returned_card_is_not_revealed() {
    for kind in KINDS {
        let (mut b, hero) = revealed(kind, 3, &["fetch"]);
        assert_eq!(b.put_away("stash", HERO), hero);
        b.press("fetch");
        assert_eq!(b.in_hand(HERO).len(), 1);
        assert_eq!(b.stack().len(), 1, "the ability still waits");
        b.stash_pad();
        b.assert_known(&[], "after it came back and a hidden move");
    }
}

// ---------------------------------------------------------------------------------------------
// Nothing else is told (R12).

/// What each opponent sees after player 1 stashes a `card`, in a copy of the match, and the
/// object that left.
fn after_stash(b: &mut Board, card: &str) -> (Vec<Value>, ObjectId) {
    let copy = b.fork(None);
    b.within(copy, |b| {
        let gone = b.put_away("stash", card);
        ((2..=b.seats).map(|v| b.seen(v)).collect(), gone)
    })
}

/// REQ-CORE-004 (CR 701.20a), R12. While the card is revealed, two matches that differ only in
/// which unseen card left the hand look the same to every opponent, also when the unseen card is
/// another copy of the revealed one.
#[test]
fn req_core_004_hidden_departures_look_alike_during_the_reveal() {
    for kind in KINDS {
        let mut b = Board::new(kind, 3, Some(false), &[]);
        b.approach();
        let hero = b.open();
        let [a, c, twin] = [PAD_A, PAD_B, HERO].map(|p| after_stash(&mut b, p));
        assert_ne!(twin.1, hero, "the other copy left");
        assert_eq!(a.0, c.0, "{kind:?}: the two pads");
        assert_eq!(a.0, twin.0, "{kind:?}: the other copy");
        b.put_away("stash", HERO);
        b.assert_known(&[HERO], "after the other copy left");
    }
}

/// REQ-CORE-004 (CR 702.57b, 702.94b, 702.49b), R12. Once the reveal is over, an opponent cannot
/// tell whether the revealed copy, the other copy or another card left the hand.
#[test]
fn req_core_004_after_the_reveal_the_copy_that_left_is_hidden() {
    for older in [false, true] {
        for kind in KINDS {
            let mut b = Board::new(kind, 2, Some(older), &[]);
            b.approach();
            let hero = b.open();
            b.stash_pad();
            b.close();
            b.assert_known(&[HERO], "after the reveal");
            let [copy, pad] = [HERO, PAD_B].map(|p| after_stash(&mut b, p));
            assert_eq!(copy.1 == hero, older, "the older copy left");
            assert_eq!(copy.0, pad.0, "{kind:?}: a copy or a pad");
            b.put_away("stash", HERO);
            b.assert_known(&[], "after a hidden move");
        }
    }
}

/// REQ-CORE-004, REQ-NET-004 (CR 702.57b). No event tells that the reveal is over: every seat is
/// told the same as when nothing was revealed.
#[test]
fn req_core_004_no_event_marks_the_end() {
    for seats in SEATS {
        let told = |used: bool| {
            let mut b = ready(Forecast, seats, &[]);
            if used {
                b.open();
                b.settle();
                assert_eq!(b.turn().1, "UPKEEP");
            }
            b.told.clear();
            b.close();
            b.told
        };
        assert_eq!(told(true), told(false));
    }
    for kind in [Miracle, Ninjutsu] {
        let (mut b, _) = revealed(kind, 3, &[]);
        b.told.clear();
        b.close();
        for (v, kinds) in &b.told {
            assert!(!kinds.is_empty());
            assert!(
                !kinds.iter().any(|k| k.contains("Reveal")),
                "{kind:?}: player {v}: {kinds:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Forks, saves and rewinds.

/// REQ-API-004, REQ-CORE-004 (CR 702.57b, 702.94b, 702.49b). A fork sampled for any seat shows
/// what the live match shows, and the reveal lasts and ends in it as in the live match.
#[test]
fn req_api_004_fork_keeps_the_reveal() {
    for kind in KINDS {
        let (mut b, _) = revealed(kind, 3, &[]);
        for viewer in 1..=3 {
            let live = b.seen(viewer);
            let child = b.fork(Some(viewer));
            b.within(child, |b| {
                let when = format!("in the fork for player {viewer}");
                assert_eq!(b.seen(viewer), live, "{kind:?} {when}");
                b.assert_known(&b.at_open(), &when);
                rest_of_the_reveal(b, &when);
            });
        }
        // The live match is untouched by its forks.
        b.assert_known(&b.at_open(), "in the live match");
    }
}

/// REQ-API-004, REQ-CORE-004. A fork made after the reveal is over does not bring it back.
#[test]
fn req_api_004_fork_after_the_reveal_forgets_as_usual() {
    for kind in KINDS {
        let (mut b, _) = revealed(kind, 3, &[]);
        b.stash_pad();
        b.close();
        for viewer in [None, Some(2)] {
            let child = b.fork(viewer);
            b.within(child, |b| {
                b.assert_known(&[HERO], "in the fork");
                b.stash_pad();
                b.assert_known(&[], "in the fork after a hidden move");
            });
        }
    }
}

/// REQ-CORE-007, REQ-CORE-004. A match saved during the reveal and restored goes on like the
/// original; one saved before it knows nothing of it.
#[test]
fn req_core_007_save_and_restore_keep_the_reveal() {
    for kind in KINDS {
        let mut b = ready(kind, 2, &[]);
        let before = bytes(&b.t.engine, b.t.session);
        b.open();
        let during = bytes(&b.t.engine, b.t.session);
        let copy = b.t.engine.deserialize_state(&during).unwrap();
        let finish = |b: &mut Board| {
            rest_of_the_reveal(b, "in a saved match");
            (1..=2).map(|v| b.seen(v)).collect::<Vec<_>>()
        };
        let live = finish(&mut b);
        let restored = b.within(copy, finish);
        assert_eq!(live, restored, "{kind:?}");
        let old = b.t.engine.deserialize_state(&before).unwrap();
        b.within(old, |b| {
            b.assert_known(&[], "before the reveal");
            b.open();
            rest_of_the_reveal(b, "revealed in the restored match");
        });
    }
}

fn rewind(b: &mut Board, ticks: usize) {
    let request = SandboxRequest {
        command: SandboxCommand::RewindToSnapshot { ticks },
        run_sba_and_triggers_after: false,
    };
    let engine = &mut b.t.engine;
    engine
        .execute_sandbox_command(b.t.session, &request)
        .unwrap_or_else(|e| panic!("{e:?}"));
}

/// REQ-CORE-007, REQ-API-003, REQ-CORE-004. A rewind to before the reveal restores what was
/// known then and leaves no reveal behind; one into the reveal restores it.
#[test]
fn req_core_007_rewind_restores_the_earlier_knowledge() {
    for kind in KINDS {
        // Before the reveal; the card is known because it was shown, if it is in the hand.
        let mut b = ready(kind, 2, &["show"]);
        let shown = kind != Miracle;
        if shown {
            b.press("show");
        }
        let then: Vec<_> = (1..=2).map(|v| b.seen(v)).collect();
        let at = b.ticks;
        b.open();
        b.stash_pad();
        b.assert_known(&[HERO], "during the reveal");
        let ticks = b.ticks - at;
        rewind(&mut b, ticks);
        let now: Vec<_> = (1..=2).map(|v| b.seen(v)).collect();
        assert_eq!(now, then, "{kind:?}");
        let known: &[&str] = if shown { &[HERO] } else { &[] };
        b.assert_known(known, "after the rewind");
        b.stash_pad();
        b.assert_known(&[], "after the rewind and a hidden move");

        // Into the reveal, from after its end.
        let (mut b, _) = revealed(kind, 2, &[]);
        let at = b.ticks;
        b.stash_pad();
        b.close();
        b.stash_pad();
        b.assert_known(&[], "after the reveal");
        let ticks = b.ticks - at;
        rewind(&mut b, ticks);
        b.assert_known(&b.at_open(), "after the rewind into the reveal");
        rest_of_the_reveal(&mut b, "after the rewind into the reveal");
    }
}

// ---------------------------------------------------------------------------------------------
// A player leaves.

/// REQ-CORE-004, REQ-ZONE-001 (CR 800.4a). An opponent who leaves changes nothing for the
/// others; when the owner of the revealed card leaves, the others play on.
#[test]
fn req_core_004_departures_during_the_reveal() {
    for kind in KINDS {
        let (mut b, _) = revealed(kind, 3, &[]);
        b.concede(3);
        b.seats = 2;
        b.assert_known(&b.at_open(), "after player 3 left");
        rest_of_the_reveal(&mut b, "after player 3 left");

        let (mut b, _) = revealed(kind, 3, &[]);
        b.concede(1);
        let turn = b.turn().0;
        b.until("two turns later", |b| {
            b.has_priority() && b.turn().0 >= turn + 2
        });
        for v in [2, 3] {
            let hand = &b.seen(v)["zones"]["hands"]["PLAYER_1"];
            assert!(!hand.to_string().contains(HERO), "it left the game: {hand}");
        }
    }
}
