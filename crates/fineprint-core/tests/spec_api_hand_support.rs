// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A live match in which player 1 opens with a chosen hand and plays it out.
//!
//! Included with `#[path = "spec_api_hand_support.rs"] mod hand;`.

#![allow(dead_code)]

#[path = "spec_api_support.rs"]
pub mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceTarget, PendingChoiceRequest,
};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::preset;
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::*;

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);

/// A synthetic card; creatures are 2/2.
pub fn card(
    id: &str,
    kind: &str,
    subtypes: &[&str],
    cost: &str,
    abilities: Value,
) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes = subtypes.iter().map(|s| (*s).into()).collect();
    if kind != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = (kind != "Land").then(|| ManaCostDSL::parse(cost).unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

/// A free sorcery with one SPELL ability and `extra` abilities.
pub fn sorcery(id: &str, targets: Value, effect: Value, extra: &[Value]) -> CardDefinitionDSL {
    let mut spell = json!({"kind": "SPELL", "abilityId": "run", "effect": effect});
    if !targets.is_null() {
        spell["targets"] = targets;
    }
    let mut abilities = vec![spell];
    abilities.extend_from_slice(extra);
    card(id, "Sorcery", &[], "{0}", json!(abilities))
}

/// The battlefield permanents of card type `kind`.
pub fn of_type(kind: &str) -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "HAS_CARD_TYPE", "value": {"name": kind}})
}

pub struct Table {
    pub engine: RulesEngine,
    pub session: MatchSessionId,
    /// Every question other than priority: chooser, rule and payload.
    pub asked: Vec<(PlayerId, String, ChoicePayload)>,
    /// The answer to a yes or no question.
    pub accept: bool,
}

impl Table {
    /// Every seat plays the deck `cards` and draws it all but `library` cards.
    pub fn new(cards: &[(CardDefinitionDSL, u32)], seats: usize, library: u32) -> Table {
        Table::seeded(cards, seats, library, 7)
    }
    /// [`Table::new`] with another shuffle.
    pub fn seeded(
        cards: &[(CardDefinitionDSL, u32)],
        seats: usize,
        library: u32,
        seed: u64,
    ) -> Table {
        Table::configured(cards, seats, library, seed, false)
    }
    /// [`Table::seeded`] in a match that can be rewound.
    pub fn rewindable(cards: &[(CardDefinitionDSL, u32)], seats: usize, library: u32) -> Table {
        Table::configured(cards, seats, library, 7, true)
    }
    fn configured(
        cards: &[(CardDefinitionDSL, u32)],
        seats: usize,
        library: u32,
        seed: u64,
        undo: bool,
    ) -> Table {
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(cards.iter().map(|c| c.0.clone()).collect());
        assert!(report.rejected.is_empty(), "{report:?}");
        let total = cards.iter().map(|c| c.1).sum::<u32>();
        let mut config = if seats == 2 {
            cfg()
        } else {
            config_with(preset("multiplayer").unwrap(), vec![])
        };
        config.format.banlist_ref = None;
        config.format.deck.min_main = 1;
        config.format.deck.max_copies = 100;
        config.format.deck.max_main = Some(100);
        config.format.starting_hand_size = total - library;
        config.starting_player = Some(P1);
        if undo {
            config.format.allow_engine_undo = true;
        }
        let faults: Vec<_> = engine
            .get_card_support_report()
            .into_iter()
            .flat_map(|r| r.faults)
            .collect();
        assert!(faults.is_empty(), "{faults:?}");
        let list: Vec<_> = cards
            .iter()
            .map(|(c, n)| (c.card_def_id.as_str(), *n))
            .collect();
        config.decks = vec![deck(&list); seats];
        let session = start(&mut engine, config, seed);
        let mut table = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        table.advance_to(1, "MAIN");
        table
    }
    /// Runs a sandbox command.
    pub fn sandbox(&mut self, command: SandboxCommand) {
        self.engine
            .execute_sandbox_command(
                self.session,
                &SandboxRequest {
                    command,
                    run_sba_and_triggers_after: false,
                },
            )
            .unwrap();
    }
    /// The trusted V1 checkpoint of the match.
    pub fn checkpoint(&self) -> String {
        self.engine
            .replay_checkpoint(self.session)
            .unwrap()
            .unwrap()
    }
    /// A copy of the match restored from its save.
    pub fn restored(&mut self) -> MatchSessionId {
        let saved = bytes(&self.engine, self.session);
        self.engine.deserialize_state(&saved).unwrap()
    }
    /// A copy of the match, or a determinization for `viewer` in which every seat has `deck`.
    pub fn fork(&mut self, viewer: Option<PlayerId>, deck: &[(&str, u32)]) -> MatchSessionId {
        self.salted_fork(viewer, deck, 1)
    }
    /// [`Table::fork`] with another sample.
    pub fn salted_fork(
        &mut self,
        viewer: Option<PlayerId>,
        deck: &[(&str, u32)],
        salt: u64,
    ) -> MatchSessionId {
        let list: BTreeMap<_, _> = deck.iter().map(|&(k, n)| (k.to_owned(), n)).collect();
        let seats = self.view()["players"].as_array().unwrap().len() as u64;
        let others = (1..=seats)
            .map(PlayerId::new)
            .filter(|&p| Some(p) != viewer);
        let options = match viewer {
            None => ForkOptions::default(),
            Some(_) => ForkOptions {
                determinize_for: viewer,
                fork_salt: Some(salt),
                unknown_card_prior: UnknownCardPrior {
                    lists: others.map(|p| (p, list.clone())).collect(),
                },
            },
        };
        self.engine.fork_match(self.session, options).unwrap()
    }
    /// How many cards in the hand of `owner` `viewer` identifies as `name`.
    pub fn seen_in_hand(&self, viewer: PlayerId, owner: PlayerId, name: &str) -> usize {
        let hand = &self.hand_view(viewer)["zones"]["hands"][format!("PLAYER_{}", owner.get())];
        let cards = hand.as_array().into_iter().flatten();
        cards.filter(|o| o["cardDefId"] == name).count()
    }
    /// The number of spells and abilities on the stack.
    pub fn stack_len(&self) -> usize {
        self.view()["zones"]["stack"].as_array().unwrap().len()
    }
    pub fn view(&self) -> Value {
        json!(self.engine.get_omniscient_state(self.session).unwrap())
    }
    pub fn hand_view(&self, viewer: PlayerId) -> Value {
        json!(
            self.engine
                .get_player_view(self.session, Viewer::Player(viewer))
                .unwrap()
        )
    }
    pub fn request(&self) -> PendingChoiceRequest {
        pending(&self.engine, self.session).unwrap()
    }
    pub fn answer(&mut self, answer: R) {
        let q = self.request();
        respond(
            &mut self.engine,
            self.session,
            q.chooser,
            q.request_id,
            answer.clone(),
        )
        .unwrap_or_else(|e| panic!("{e:?}: {answer:?} to {q:?}"));
    }
    /// Answers the pending question: players and `accept`ed options first, passes priority.
    pub fn step(&mut self) {
        let q = self.request();
        let mut a = scripted_answer(&q);
        match &q.payload {
            ChoicePayload::PriorityAction { .. } => {}
            payload => self
                .asked
                .push((q.chooser, q.reason.cr.clone(), payload.clone())),
        }
        if self.accept && q.validate(&R::Yes).is_ok() {
            a = R::Yes;
        }
        if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
            a = R::SelectTargets {
                targets: slots
                    .iter()
                    .map(|s| {
                        let player = s
                            .legal
                            .iter()
                            .find(|t| matches!(t, ChoiceTarget::Player(_)));
                        vec![*player.unwrap_or(&s.legal[0])]
                    })
                    .collect(),
            };
        }
        self.answer(a);
    }
    fn open(&self) -> bool {
        matches!(self.request().payload, ChoicePayload::PriorityAction { .. })
            && self.view()["zones"]["stack"] == json!([])
    }
    /// Passes until a player has priority with an empty stack in `phase` of `turn`.
    pub fn advance_to(&mut self, turn: u64, phase: &str) {
        for _ in 0..200 {
            let info = &self.view()["turnInfo"];
            if self.open()
                && info["turnNumber"] == turn
                && info["phase"].as_str().is_some_and(|p| p.contains(phase))
            {
                return;
            }
            self.step();
        }
        panic!("not reached: {}", self.view()["turnInfo"]);
    }
    /// The definition of a visible object.
    fn name(&self, id: u64) -> String {
        fn walk(v: &Value, id: &str) -> Option<String> {
            match v {
                Value::Object(m) if m.get("objectId").is_some_and(|o| o == id) => {
                    m.get("cardDefId")?.as_str().map(str::to_owned)
                }
                Value::Object(m) => m.values().find_map(|v| walk(v, id)),
                Value::Array(a) => a.iter().find_map(|v| walk(v, id)),
                _ => None,
            }
        }
        walk(&self.view()["zones"], &format!("OBJ_{id}")).unwrap_or_default()
    }
    /// Takes the offered action on `card` (a cast, a land play, or the ability `ability`),
    /// leaving it on the stack.
    pub fn begin(&mut self, card: &str, ability: Option<&str>) {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("no priority: {:?}", self.request())
        };
        let action = actions
            .iter()
            .find(|a| match a {
                R::InitiateCast { object, .. } | R::PlayLand { object, .. } => {
                    ability.is_none() && self.name(object.get()) == card
                }
                R::Activate { object, ability_id } => {
                    ability == Some(ability_id.as_str()) && self.name(object.get()) == card
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("{card} {ability:?} not offered: {actions:?}"))
            .clone();
        self.answer(action);
        while !matches!(self.request().payload, ChoicePayload::PriorityAction { .. }) {
            self.step();
        }
    }
    /// [`Table::begin`], then resolves the stack.
    pub fn act(&mut self, card: &str, ability: Option<&str>) {
        self.begin(card, ability);
        for _ in 0..60 {
            if self.open() && self.request().chooser == P1 {
                return;
            }
            self.step();
        }
        panic!("the stack does not empty");
    }
    /// The objects of `card` in `zone` (of player 1 for a zone of a player).
    pub fn objects(&self, zone: &str, card: &str) -> Vec<Value> {
        let v = self.view();
        let z = &v["zones"][zone];
        let z = if z.is_object() { &z["PLAYER_1"] } else { z };
        z.as_array()
            .unwrap()
            .iter()
            .filter(|o| o["cardDefId"] == card)
            .cloned()
            .collect()
    }
    pub fn count(&self, zone: &str, card: &str) -> usize {
        self.objects(zone, card).len()
    }
    pub fn life(&self, player: usize) -> i64 {
        self.view()["players"][player - 1]["life"].as_i64().unwrap()
    }
}
