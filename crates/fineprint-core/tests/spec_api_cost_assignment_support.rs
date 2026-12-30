// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared part of the `spec_api_cost_assignment_*` tests (issue #448; REQ-CAST-001, REQ-API-002,
//! REQ-DSL-007): which objects pay which item of a cost. Included with `#[path]`; on its own it is
//! an empty test target. Synthetic cards only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_support.rs"]
mod base;

pub use base::*;
pub use fineprint_base::ids::{ObjectId, PlayerId};
pub use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
pub use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
pub use fineprint_core::events::GameEvent;
pub use fineprint_core::sandbox::{PermanentMutation, SandboxCommand, SandboxRequest};
pub use fineprint_core::view::Viewer;
pub use fineprint_core::zones::{Position, ZoneId};
pub use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
pub use serde_json::{Value, json};

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const SOURCE: &str = "test.source";
/// A creature 2/2 and a creature 5/5.
pub const SMALL: &str = "test.small";
pub const LARGE: &str = "test.large";
/// An artifact, an artifact Food, an enchantment that taps for {C}.
pub const RELIC: &str = "test.relic";
pub const MEAL: &str = "test.meal";
pub const FONT: &str = "test.font";

// ---------------------------------------------------------------------------------------------
// Cards.

/// A card with mana cost {2}; creatures have this power and toughness.
pub fn card(
    id: &str,
    types: &[&str],
    subtypes: &[&str],
    size: i64,
    abilities: Value,
) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = types.iter().map(|t| (*t).to_owned()).collect();
    f.subtypes = subtypes.iter().map(|t| (*t).to_owned()).collect();
    let size = types
        .contains(&"Creature")
        .then(|| serde_json::from_value(lit(size)).unwrap());
    f.power.clone_from(&size);
    f.toughness = size;
    f.mana_cost = Some(ManaCostDSL::parse("{2}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}
pub fn creature(id: &str, size: i64) -> CardDefinitionDSL {
    card(id, &["Creature"], &[], size, json!([]))
}
/// The same card with another mana cost.
pub fn costing(mut d: CardDefinitionDSL, mana: &str) -> CardDefinitionDSL {
    d.faces[0].mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    d.seal().unwrap()
}
pub fn source(cost: &Value) -> CardDefinitionDSL {
    card(SOURCE, &["Enchantment"], &[], 0, json!([go(cost)]))
}
fn basics() -> Vec<CardDefinitionDSL> {
    vec![
        creature(SMALL, 2),
        creature(LARGE, 5),
        card(RELIC, &["Artifact"], &[], 0, json!([])),
        card(MEAL, &["Artifact"], &["Food"], 0, json!([])),
        card(
            FONT,
            &["Enchantment"],
            &[],
            0,
            json!([mana_ability("m", &json!([tap()]))]),
        ),
    ]
}
pub fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
/// "go": gain 1 life for `cost`.
pub fn go(cost: &Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"go","cost":cost,
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]})
}
pub fn mana_ability(id: &str, cost: &Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":cost,
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":"{C}"}}]})
}
pub fn haste() -> Value {
    json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"})
}

// ---------------------------------------------------------------------------------------------
// Selectors and costs.

/// The objects in `zone` that meet every condition.
pub fn within(zone: &str, conditions: &[Value]) -> Value {
    json!({"zones":[zone],"op":"AND","conditions":conditions})
}
pub fn on_board(conditions: &[Value]) -> Value {
    within("BATTLEFIELD", conditions)
}
pub fn is_creature() -> Value {
    json!({"pred":"IS_CREATURE"})
}
pub fn is(card_type: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":card_type}})
}
pub fn kind(subtype: &str) -> Value {
    json!({"pred":"HAS_SUBTYPE","value":{"name":subtype}})
}
pub fn strong(power: i64) -> Value {
    json!({"pred":"POWER","cmp":"GE","value":lit(power)})
}
/// "A creature", "a creature with power 3 or more", "an artifact".
pub fn creatures() -> Value {
    on_board(&[is_creature()])
}
pub fn big() -> Value {
    on_board(&[is_creature(), strong(3)])
}
pub fn artifacts() -> Value {
    on_board(&[is("Artifact")])
}
pub fn tap() -> Value {
    json!({"cost":"TAP_SOURCE"})
}
pub fn untap() -> Value {
    json!({"cost":"UNTAP_SOURCE"})
}
pub fn sacrifice(selector: &Value, count: i64) -> Value {
    json!({"cost":"SACRIFICE","selector":selector,"count":lit(count)})
}
pub fn tap_objects(selector: &Value, count: i64) -> Value {
    json!({"cost":"TAP_OBJECTS","selector":selector,"count":lit(count)})
}
pub fn give_back(selector: &Value) -> Value {
    json!({"cost":"RETURN_TO_HAND","selector":selector})
}
pub fn exile(zone: &str, selector: &Value, count: i64) -> Value {
    json!({"cost":"EXILE_FROM_ZONE","zone":zone,"selector":selector,"count":lit(count)})
}
pub fn discard(selector: &Value, count: i64) -> Value {
    json!({"cost":"DISCARD","selector":selector,"count":lit(count)})
}
pub fn remove(from: &Value, amount: i64) -> Value {
    json!({"cost":"REMOVE_COUNTERS","from":from,"kind":"charge","amount":lit(amount)})
}
pub fn waterbend() -> Value {
    json!({"cost":"WATERBEND","mana":"{1}"})
}
pub fn pay_mana() -> Value {
    json!({"cost":"PAY_MANA","mana":"{1}"})
}
pub fn composite(costs: &Value) -> Value {
    json!({"cost":"COMPOSITE","costs":costs})
}
/// The cost as it is, inside one COMPOSITE, and with everything after the first item in one.
pub fn shapes(cost: &Value) -> Vec<Value> {
    let items = cost.as_array().unwrap();
    let mut all = vec![cost.clone(), json!([composite(cost)])];
    if items.len() > 2 {
        all.push(json!([items[0], composite(&json!(items[1..]))]));
    }
    all
}
/// Every order of `items`.
pub fn orders<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.is_empty() {
        return vec![vec![]];
    }
    let mut all = vec![];
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut order in orders(&rest) {
            order.insert(0, first.clone());
            all.push(order);
        }
    }
    all
}

// ---------------------------------------------------------------------------------------------
// The match.

/// A match at player 1's first main phase.
pub struct Game {
    pub e: RulesEngine,
    pub s: MatchSessionId,
    /// "tap", "untap" and "move" events with their object, in order.
    pub log: Vec<(&'static str, u64)>,
}

impl Game {
    /// P1's first main phase; the battlefield is empty.
    pub fn new(cards: Vec<CardDefinitionDSL>) -> Game {
        let mut e = RulesEngine::new();
        let mut defs = library();
        defs.extend(basics());
        defs.extend(cards);
        let r = e.register_card_definitions(defs);
        assert!(r.rejected.is_empty(), "{r:?}");
        for r in e.get_card_support_report() {
            assert!(r.faults.is_empty(), "{} {:?}", r.card_def_id, r.faults);
        }
        let mut c = cfg();
        c.starting_player = Some(P1);
        let s = start(&mut e, c, 7);
        let log = vec![];
        let mut g = Game { e, s, log };
        for _ in 0..40 {
            if g.at_main() {
                return g;
            }
            let a = scripted_answer(&g.request());
            g.answer(a);
        }
        panic!("no main phase");
    }
    /// The source of "go" with `cost` (an enchantment that no pick of these tests can take), then
    /// one of each of `names`, in this entry order.
    pub fn board_of(
        cost: &Value,
        extra: &[CardDefinitionDSL],
        names: &[&str],
    ) -> (Game, ObjectId, Vec<ObjectId>) {
        let mut defs = vec![source(cost)];
        defs.extend(extra.iter().cloned());
        let mut g = Game::new(defs);
        let id = g.spawn(SOURCE);
        let ids = names.iter().map(|n| g.spawn(n)).collect();
        (g, id, ids)
    }

    pub fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    pub fn request(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("the match goes on")
    }
    pub fn at_main(&self) -> bool {
        let r = self.request();
        r.chooser == P1
            && matches!(r.payload, ChoicePayload::PriorityAction { .. })
            && self.view()["turnInfo"]
                .to_string()
                .contains("PRECOMBAT_MAIN")
            && self.view()["zones"]["stack"] == json!([])
    }
    pub fn note(&mut self, r: &fineprint_core::api::StepResult) {
        for event in &r.events {
            self.log.extend(match event.instance.event() {
                GameEvent::Tap { object } => Some(("tap", object.get())),
                GameEvent::Untap { object } => Some(("untap", object.get())),
                GameEvent::ZoneChange { object, .. } => Some(("move", object.get())),
                _ => None,
            });
        }
    }
    pub fn answer(&mut self, a: R) {
        let r = self.request();
        let step = respond(&mut self.e, self.s, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
        self.note(&step);
    }
    pub fn sandbox(&mut self, command: SandboxCommand) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        };
        self.e.execute_sandbox_command(self.s, &request).unwrap();
    }
    pub fn put(&mut self, name: &str, zone: ZoneId) {
        self.sandbox(SandboxCommand::SpawnCard {
            card_def_id: name.into(),
            zone,
            position: Position::Top,
            owner: P1,
            controller: P1,
            face_down: false,
        });
    }
    /// A new permanent of P1.
    pub fn spawn(&mut self, name: &str) -> ObjectId {
        self.put(name, ZoneId::Battlefield);
        *self.board(name).last().unwrap()
    }
    pub fn mutate(&mut self, object: ObjectId, mutation: PermanentMutation) {
        self.sandbox(SandboxCommand::MutatePermanent {
            object,
            mutations: vec![mutation],
        });
    }
    pub fn set_tapped(&mut self, object: ObjectId, tapped: bool) {
        self.mutate(object, PermanentMutation::SetTapped(tapped));
    }

    /// The permanents with this definition, ascending.
    pub fn board(&self, name: &str) -> Vec<ObjectId> {
        let view = self.view();
        let mut ids: Vec<_> = view["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["cardDefId"] == name)
            .map(id_of)
            .collect();
        ids.sort();
        ids
    }
    pub fn tapped(&self, id: ObjectId) -> bool {
        let view = self.view();
        let board = view["zones"]["battlefield"].as_array().unwrap();
        let object = board.iter().find(|o| id_of(o) == id).expect("in play");
        object["status"]["tapped"] == true
    }
    pub fn count(&self, zone: &str, name: &str) -> usize {
        self.view()["zones"][zone]["PLAYER_1"]
            .as_array()
            .unwrap_or_else(|| panic!("{zone}"))
            .iter()
            .filter(|o| o["cardDefId"] == name)
            .count()
    }
    pub fn exiled(&self, name: &str) -> usize {
        let view = self.view();
        let exile = view["zones"]["exile"].as_array().unwrap();
        exile.iter().filter(|o| o["cardDefId"] == name).count()
    }
    pub fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }
    /// What an undone activation must leave as it was.
    pub fn board_state(&self) -> (Value, Value) {
        let view = self.view();
        (view["zones"].clone(), view["players"].clone())
    }

    /// The whole view of P1 with its state hash. Only the two numbers that count questions and
    /// answers are left out: an undone activation still asked them.
    pub fn whole_view(&self) -> Value {
        fn strip(value: &mut Value) {
            match value {
                Value::Object(members) => {
                    members.remove("requestId");
                    members.remove("stateVersion");
                    members.values_mut().for_each(strip);
                }
                Value::Array(items) => items.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut view = self.view();
        assert!(view["stateHash"].is_string());
        strip(&mut view);
        view
    }

    pub fn offered(&self, id: ObjectId, ability: &str) -> bool {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("not priority: {:?}", self.request())
        };
        actions.iter().any(
            |a| matches!(a, R::Activate { object, ability_id } if *object == id && ability_id == ability),
        )
    }
    /// Activates "go", which must be offered, and returns the next question.
    pub fn begin(&mut self, id: ObjectId) -> PendingChoiceRequest {
        assert!(self.offered(id, "go"), "not offered: {:?}", self.request());
        self.log.clear();
        self.answer(R::Activate {
            object: id,
            ability_id: "go".into(),
        });
        self.request()
    }
    /// One answer of [`Game::settle`].
    pub fn nudge(&mut self) {
        let r = self.request();
        let mut a = scripted_answer(&r);
        if let ChoicePayload::PayManaAndCosts {
            auto_pay: false,
            mana_abilities,
            ..
        } = &r.payload
        {
            let fonts = self.board(FONT);
            a = R::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: mana_abilities
                    .iter()
                    .filter(|m| fonts.contains(&m.0))
                    .cloned()
                    .collect(),
            };
        }
        self.answer(a);
    }
    /// Answers with the defaults, except that a mana window that can't pay yet gets the mana of
    /// every font, until P1 has priority and the stack is empty.
    pub fn settle(&mut self) {
        for _ in 0..40 {
            if self.at_main() {
                return;
            }
            self.nudge();
        }
        panic!("did not settle: {:?}", self.request());
    }
    /// Activates "go" with default answers: it is paid and resolves.
    pub fn pay(&mut self, id: ObjectId) {
        let life = self.life();
        self.begin(id);
        self.settle();
        assert_eq!(self.life(), life + 1, "paid and resolved");
    }
    /// Answers questions with [`Game::settle`]'s rule until one asks for objects; `None` when the
    /// player has priority instead (paid or reversed).
    pub fn next_pick(&mut self) -> Option<PendingChoiceRequest> {
        for _ in 0..20 {
            let r = self.request();
            if is_pick(&r) {
                return Some(r);
            }
            if matches!(r.payload, ChoicePayload::PriorityAction { .. }) {
                return None;
            }
            self.nudge();
        }
        panic!("endless questions: {:?}", self.request());
    }
    pub fn set_counters(&mut self, object: ObjectId, amount: i64) {
        let kind = "charge".to_owned();
        self.mutate(object, PermanentMutation::SetCounter { kind, amount });
    }
    pub fn counters(&self, id: ObjectId) -> i64 {
        let view = self.view();
        let board = view["zones"]["battlefield"].as_array().unwrap();
        let object = board.iter().find(|o| id_of(o) == id).expect("in play");
        object["counters"]["charge"].as_i64().unwrap_or(0)
    }
    pub fn in_play(&self, id: ObjectId) -> bool {
        let view = self.view();
        view["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| id_of(o) == id)
    }
    /// The newest object with this definition in a zone of player 1.
    pub fn newest(&self, zone: &str, name: &str) -> ObjectId {
        let view = self.view();
        let all = view["zones"][zone]["PLAYER_1"].as_array().unwrap();
        all.iter()
            .filter(|o| o["cardDefId"] == name)
            .map(id_of)
            .max()
            .expect("there")
    }
    pub fn put_new(&mut self, name: &str, zone: ZoneId, key: &str) -> ObjectId {
        self.put(name, zone);
        self.newest(key, name)
    }
    pub fn state_hash(&self) -> String {
        self.view()["stateHash"].as_str().unwrap().to_owned()
    }
    /// The events of `id` since the activation.
    pub fn events_of(&self, id: ObjectId) -> Vec<&'static str> {
        let own = self.log.iter().filter(|e| e.1 == id.get());
        own.map(|e| e.0).collect()
    }
}

pub fn id_of(o: &Value) -> ObjectId {
    let text = o["objectId"].as_str().expect("id");
    ObjectId::new(text.trim_start_matches("OBJ_").parse().expect("number"))
}

pub fn candidates(r: &PendingChoiceRequest) -> Vec<ObjectId> {
    match &r.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
        _ => panic!("no pick: {r:?}"),
    }
}

pub fn pick(objects: &[ObjectId]) -> R {
    R::SubmitObjectSelection {
        objects: objects.to_vec(),
    }
}

/// Whether the question asks for objects.
pub fn is_pick(r: &PendingChoiceRequest) -> bool {
    matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. })
}

/// The objects of the events of this kind, in order.
pub fn moved(g: &Game, event: &str) -> Vec<u64> {
    g.log.iter().filter(|e| e.0 == event).map(|e| e.1).collect()
}
