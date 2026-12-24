// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A match that player 1 stages from one artifact, and keeps the domain events of: shared by the
//! spec tests of issue #384 (REQ-TEST-001). Black-box: public engine API and DSL 2.0 JSON only.
//! Included with `#[path]`; on its own it is an empty test target.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, StepResult};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

pub use hand::support::{respond, scripted_answer};
pub use hand::{P1, P2, Table, card, of_type, sorcery};

pub const P3: PlayerId = PlayerId::new(3);
/// The artifact whose free abilities stage every scenario.
pub const CONSOLE: &str = "test.console";

// ---------------------------------------------------------------------------------------------
// DSL.

pub fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
pub fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
pub fn itself() -> Value {
    json!({"ref": "SELF"})
}
pub fn target(slot: u32) -> Value {
    json!({"ref": "TARGET", "slot": slot})
}
pub fn bound(var: &str) -> Value {
    json!({"ref": "BOUND", "var": var})
}
pub fn has_subtype(name: &str) -> Value {
    json!({"pred": "HAS_SUBTYPE", "value": {"name": name}})
}
/// The battlefield permanents with subtype `name`.
pub fn kin(name: &str) -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"name": name}})
}
pub fn all_of(conditions: Value) -> Value {
    json!({"op": "AND", "conditions": conditions})
}
/// `{"ATTR": ...}` of an object reference.
pub fn attr(mut reference: Value, attr: Value) -> Value {
    reference["attr"] = attr;
    json!({ "ATTR": reference })
}
pub fn power_of(reference: Value) -> Value {
    attr(reference, json!("POWER"))
}
pub fn gain(amount: Value) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": amount})
}
pub fn move_to(objects: Value, zone: &str) -> Value {
    json!({"op": "MOVE", "objects": objects, "toZone": zone})
}
pub fn counters(objects: Value, kind: &str, n: i64) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": objects, "kind": kind, "count": lit(n)})
}
pub fn attach(what: Value, to: Value) -> Value {
    json!({"op": "ATTACH", "objects": what, "to": to})
}
pub fn lasting(duration: &str, effects: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": duration}, "effects": effects})
}
pub fn char_effect(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": layer, "affected": affected, "modification": modification})
}
pub fn triggered(id: &str, trigger: Value, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "trigger": trigger, "effect": effect})
}
pub fn on_event(kind: &str, subject: Value) -> Value {
    json!({"mode": "EVENT", "event": {"kind": kind, "subject": subject}})
}
/// A free activated ability; `targets` holds one selector per slot, each with one target.
pub fn button(id: &str, targets: &[Value], effect: Value) -> Value {
    let mut a = json!({"kind": "ACTIVATED", "abilityId": id,
        "cost": [{"cost": "PAY_MANA", "mana": "{0}"}], "effect": effect});
    if !targets.is_empty() {
        a["targets"] = targets
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"slot": i, "min": 1, "max": 1, "selector": s}))
            .collect();
    }
    a
}
pub fn a_player() -> Value {
    json!({"pred": "IS_PLAYER"})
}
/// "Put the `subtype` card target player owns in hand or library onto the battlefield under the
/// control of target player."
pub fn deploy(id: &str, subtype: &str) -> Value {
    let cards = json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
        has_subtype(subtype), {"pred": "OWNED_BY", "player": target(0)}]});
    let mut put = move_to(cards, "BATTLEFIELD");
    put["underControlOf"] = target(1);
    button(id, &[a_player(), a_player()], json!([put]))
}

// ---------------------------------------------------------------------------------------------
// The match.

pub struct Game {
    pub t: Table,
    /// The domain events of every answer and departure since the console was cast.
    pub events: Vec<Value>,
    /// The next answers to target slots: a card on the battlefield, or `PLAYER_<n>`.
    aim: Vec<String>,
    /// The next answer to X.
    pub x: u64,
    /// Put waiting triggers on the stack in the reverse of the offered order.
    pub reverse: bool,
}

impl Game {
    /// Every seat plays one of each of `cards`. Player 1 has a console with `buttons` and has
    /// priority in the first main phase.
    pub fn new(seats: usize, cards: Vec<CardDefinitionDSL>, buttons: Vec<Value>) -> Game {
        // Player 1 may not have seen `LIBRARY` of its cards, so it plays more consoles than that.
        const LIBRARY: u32 = 4;
        let console = card(CONSOLE, "Artifact", &[], "{0}", json!(buttons));
        let mut list: Vec<_> = cards.into_iter().map(|c| (c, 1)).collect();
        list.push((console, LIBRARY + 1));
        let mut game = Game {
            t: Table::new(&list, seats, LIBRARY),
            events: vec![],
            aim: vec![],
            x: 0,
            reverse: false,
        };
        game.t.begin(CONSOLE, None);
        game.settle();
        game.events.clear();
        game
    }

    fn keep(&mut self, r: &StepResult) {
        self.events.extend(r.domain_events.iter().map(|e| json!(e)));
    }
    pub fn answer(&mut self, a: R) {
        let q = self.t.request();
        let r = respond(
            &mut self.t.engine,
            self.t.session,
            q.chooser,
            q.request_id,
            a.clone(),
        )
        .unwrap_or_else(|e| panic!("{e:?}: {a:?} to {q:?}"));
        self.keep(&r);
    }
    /// `player` leaves and the game goes on.
    pub fn concede(&mut self, player: PlayerId) {
        let r = self.t.engine.concede(self.t.session, player).unwrap();
        assert!(r.game_over.is_none(), "the game goes on");
        self.keep(&r);
    }

    pub fn has_priority(&self) -> bool {
        matches!(
            self.t.request().payload,
            ChoicePayload::PriorityAction { .. }
        )
    }
    /// Answers the pending question; passes priority.
    pub fn step(&mut self) {
        let q = self.t.request();
        let a = match &q.payload {
            ChoicePayload::ChooseTargets { slots, .. } => {
                let targets = slots
                    .iter()
                    .map(|s| {
                        assert!(!self.aim.is_empty(), "no target named for {q:?}");
                        let name = self.aim.remove(0);
                        let want = self.as_target(&name);
                        assert!(s.legal.contains(&want), "{name} is no legal target: {q:?}");
                        vec![want]
                    })
                    .collect();
                R::SelectTargets { targets }
            }
            ChoicePayload::ChooseCostsAndX { x_range, .. } => R::ConfigureCosts {
                alternative: None,
                additional: vec![],
                x: x_range.map(|_| self.x),
                symbol_options: vec![],
                harmonize: None,
            },
            ChoicePayload::PayManaAndCosts {
                auto_pay,
                mana_abilities,
                ..
            } => R::PayCosts {
                auto_pay: *auto_pay,
                methods: vec![],
                mana_abilities: if *auto_pay {
                    vec![]
                } else {
                    mana_abilities.clone()
                },
            },
            ChoicePayload::OrderSimultaneousTriggers { triggers } => {
                let mut order: Vec<u32> = (0..triggers.len() as u32).collect();
                if self.reverse {
                    order.reverse();
                }
                R::OrderTriggers { order }
            }
            _ if q.validate(&R::Yes).is_ok() => R::Yes,
            _ => scripted_answer(&q),
        };
        self.answer(a);
    }
    fn as_target(&self, name: &str) -> ChoiceTarget {
        match name.strip_prefix("PLAYER_") {
            Some(n) => ChoiceTarget::Player(PlayerId::new(n.parse().unwrap())),
            None => ChoiceTarget::Object(self.id(name)),
        }
    }

    /// Player 1 uses `ability` of its console with these targets and leaves it on the stack.
    pub fn begin(&mut self, ability: &str, aim: &[&str]) {
        self.take(CONSOLE, Some(ability), aim);
    }
    /// Player 1 casts `name` (`ability` none) or uses its `ability`, and leaves it on the stack.
    /// Names left over in `aim` answer the questions of its resolution, such as an Aura's host.
    pub fn take(&mut self, name: &str, ability: Option<&str>, aim: &[&str]) {
        self.until("priority of player 1", |g| {
            g.has_priority() && g.t.request().chooser == P1
        });
        self.aim = aim.iter().map(|s| (*s).to_owned()).collect();
        let q = self.t.request();
        let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
            unreachable!()
        };
        let action = actions
            .iter()
            .find(|a| match a {
                R::InitiateCast { object, .. } => {
                    ability.is_none() && self.name_of(*object) == name
                }
                R::Activate { object, ability_id } => {
                    ability == Some(ability_id.as_str()) && self.name_of(*object) == name
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("{name} {ability:?} not offered: {actions:?}"))
            .clone();
        self.answer(action);
        while !self.has_priority() {
            self.step();
        }
    }
    /// [`Game::begin`], then resolves only that ability; what triggered is on the stack.
    pub fn press(&mut self, ability: &str, aim: &[&str]) {
        let before = self.stack();
        self.begin(ability, aim);
        let own: Vec<String> = self
            .stack()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert_eq!(own.len(), 1, "{ability} is on the stack");
        self.until("its resolution", |g| {
            g.has_priority() && !g.stack().contains(&own[0])
        });
        assert!(self.aim.is_empty(), "unused targets {:?}", self.aim);
    }
    /// [`Game::begin`], then resolves the whole stack.
    pub fn run(&mut self, ability: &str, aim: &[&str]) {
        self.begin(ability, aim);
        self.settle();
    }
    /// Resolves the object on top of the stack.
    pub fn resolve_top(&mut self) {
        let top = self
            .stack()
            .first()
            .expect("an object on the stack")
            .clone();
        self.until("the resolution of the top object", |g| {
            g.has_priority() && !g.stack().contains(&top)
        });
    }
    /// Resolves the stack.
    pub fn settle(&mut self) {
        self.until("an empty stack", |g| {
            g.has_priority() && g.stack().is_empty()
        });
    }
    pub fn until(&mut self, what: &str, goal: impl Fn(&Game) -> bool) {
        for _ in 0..200 {
            if goal(self) {
                return;
            }
            self.step();
        }
        panic!("not reached: {what}; {:?}", self.t.request());
    }
    /// The first priority of `player` with an empty stack in a main phase of its own turn.
    pub fn main_of(&mut self, player: PlayerId) {
        let id = format!("PLAYER_{}", player.get());
        self.until("a main phase", |g| {
            if !g.has_priority() || g.t.request().chooser != player {
                return false;
            }
            let v = g.t.view();
            v["turnInfo"]["activePlayerId"] == id.as_str()
                && v["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
                && v["zones"]["stack"] == json!([])
        });
    }

    /// The ids of the stack, the top one first.
    pub fn stack(&self) -> Vec<String> {
        let v = self.t.view();
        let all = v["zones"]["stack"].as_array().unwrap().iter();
        all.map(|o| o["objectId"].as_str().unwrap().to_owned())
            .collect()
    }
    /// The permanents of the card `name`.
    pub fn permanents(&self, name: &str) -> Vec<Value> {
        self.t.objects("battlefield", name)
    }
    /// The one permanent of the card `name`.
    pub fn permanent(&self, name: &str) -> Value {
        let all = self.permanents(name);
        assert_eq!(all.len(), 1, "one {name}: {all:?}");
        all[0].clone()
    }
    pub fn id(&self, name: &str) -> ObjectId {
        let o = self.permanent(name);
        let id = o["objectId"].as_str().unwrap();
        ObjectId::new(id[4..].parse().unwrap())
    }
    /// `OBJ_<n>` of the one permanent of the card `name`.
    pub fn wire(&self, name: &str) -> String {
        format!("OBJ_{}", self.id(name).get())
    }
    pub fn power(&self, name: &str) -> i64 {
        let p = &self.permanent(name)["evaluatedCharacteristics"]["power"];
        p.as_i64().unwrap_or_else(|| panic!("{p}"))
    }
    /// How many `name` cards `player` has in `zone` (`hands` or `graveyards`).
    pub fn held(&self, zone: &str, player: usize, name: &str) -> usize {
        let v = self.t.view();
        let all = v["zones"][zone][format!("PLAYER_{player}")].as_array();
        all.unwrap()
            .iter()
            .filter(|o| o["cardDefId"] == name)
            .count()
    }
    pub fn life(&self, player: usize) -> i64 {
        self.t.life(player)
    }
    fn name_of(&self, id: ObjectId) -> String {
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
        walk(&self.t.view()["zones"], &format!("OBJ_{}", id.get())).unwrap_or_default()
    }
}
