// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cost is payable if some choice of objects pays all of its items (issue #448; REQ-CAST-001,
//! REQ-API-002, REQ-DSL-007; CR 601.2h, 602.2b, 118.3, 701.67a, 734.1), driven through the public
//! match API. Synthetic cards only.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::hash::sha256;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceTarget, PendingChoiceRequest,
};
use fineprint_core::events::GameEvent;
use fineprint_core::sandbox::{PermanentMutation, SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const PROBE: &str = "test.probe";
const FONT: &str = "test.font";
/// Creatures.
const SMALL: &str = "test.small";
const LARGE: &str = "test.large";
/// Artifacts.
const OTHER: &str = "test.other";
const FOOD: &str = "test.food";
/// A 2/2 and a 5/5 artifact creature.
const GEAR: &str = "test.gear";
const FRAME: &str = "test.frame";

// ---------------------------------------------------------------------------------------------
// Cards and costs.

fn card(id: &str, types: &[&str], subtypes: &[&str], abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = types.iter().map(|t| (*t).to_owned()).collect();
    f.subtypes = subtypes.iter().map(|t| (*t).to_owned()).collect();
    if !types.contains(&"Creature") {
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = Some(ManaCostDSL::parse("{2}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}
/// `card` as a 5/5.
fn five(mut card: CardDefinitionDSL) -> CardDefinitionDSL {
    let f = &mut card.faces[0];
    f.power = serde_json::from_value(lit(5)).unwrap();
    f.toughness = serde_json::from_value(lit(5)).unwrap();
    card.seal().unwrap()
}
fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
fn gain() -> Value {
    json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}])
}
/// "go": gain 1 life for `cost`.
fn go(cost: &Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"go","cost":cost,"effect":gain()})
}
fn haste() -> Value {
    json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"})
}
fn mana_ability() -> Value {
    json!({"kind":"ACTIVATED","abilityId":"m","isManaAbility":true,"cost":[tap()],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":"{C}"}}]})
}
fn others() -> Vec<CardDefinitionDSL> {
    vec![
        card(FONT, &["Enchantment"], &[], json!([mana_ability()])),
        card(SMALL, &["Creature"], &[], json!([])),
        five(card(LARGE, &["Creature"], &[], json!([]))),
        card(OTHER, &["Artifact"], &[], json!([])),
        card(FOOD, &["Artifact"], &["Food"], json!([])),
        card(GEAR, &["Artifact", "Creature"], &[], json!([])),
        five(card(FRAME, &["Artifact", "Creature"], &[], json!([]))),
    ]
}

/// The permanents that all `conditions` hold for.
fn permanents(conditions: Value) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions})
}
fn artifact() -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}})
}
fn creature() -> Value {
    json!({"pred":"IS_CREATURE"})
}
fn power(cmp: &str, n: i64) -> Value {
    json!({"pred":"POWER","cmp":cmp,"value":lit(n)})
}
fn artifacts() -> Value {
    permanents(json!([artifact()]))
}
fn creatures() -> Value {
    permanents(json!([creature()]))
}
fn strong() -> Value {
    permanents(json!([creature(), power("GE", 3)]))
}
fn tap() -> Value {
    json!({"cost":"TAP_SOURCE"})
}
fn untap() -> Value {
    json!({"cost":"UNTAP_SOURCE"})
}
fn sacrifice(selector: Value) -> Value {
    sacrifice_n(selector, 1)
}
fn sacrifice_n(selector: Value, count: i64) -> Value {
    json!({"cost":"SACRIFICE","selector":selector,"count":lit(count)})
}
fn tap_objects(selector: Value) -> Value {
    json!({"cost":"TAP_OBJECTS","selector":selector,"count":lit(1)})
}
fn return_to_hand(selector: Value) -> Value {
    json!({"cost":"RETURN_TO_HAND","selector":selector})
}
fn exile_n(selector: Value, count: i64) -> Value {
    json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":selector,"count":lit(count)})
}
fn discard(selector: Value) -> Value {
    json!({"cost":"DISCARD","selector":selector,"count":lit(1)})
}
fn remove_counters(selector: Value, amount: i64) -> Value {
    json!({"cost":"REMOVE_COUNTERS","from":selector,"kind":"charge","amount":lit(amount)})
}
fn waterbend() -> Value {
    json!({"cost":"WATERBEND","mana":"{1}"})
}
fn composite(costs: Value) -> Value {
    json!({"cost":"COMPOSITE","costs":costs})
}

// ---------------------------------------------------------------------------------------------
// The match.

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
    /// "tap", "untap" and "move" events with their object, in order.
    log: Vec<(&'static str, u64)>,
}

impl Game {
    /// P1's first main phase; the battlefield is empty.
    fn new(cards: Vec<CardDefinitionDSL>) -> Game {
        let mut e = RulesEngine::new();
        let mut defs = library();
        defs.extend(others());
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
    /// An enchantment with "go" for `cost`, in play. It fits no selector of these tests.
    fn probe(cost: &Value) -> (Game, ObjectId) {
        let mut g = Game::new(vec![card(PROBE, &["Enchantment"], &[], json!([go(cost)]))]);
        let id = g.spawn(PROBE);
        (g, id)
    }

    fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    fn request(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("the match goes on")
    }
    fn at_main(&self) -> bool {
        let r = self.request();
        r.chooser == P1
            && matches!(r.payload, ChoicePayload::PriorityAction { .. })
            && self.view()["turnInfo"]
                .to_string()
                .contains("PRECOMBAT_MAIN")
            && self.view()["zones"]["stack"] == json!([])
    }
    fn note(&mut self, r: &fineprint_core::api::StepResult) {
        for event in &r.events {
            self.log.extend(match event.instance.event() {
                GameEvent::Tap { object } => Some(("tap", object.get())),
                GameEvent::Untap { object } => Some(("untap", object.get())),
                GameEvent::ZoneChange { object, .. } => Some(("move", object.get())),
                _ => None,
            });
        }
    }
    fn answer(&mut self, a: R) {
        let r = self.request();
        let step = respond(&mut self.e, self.s, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
        self.note(&step);
    }
    fn sandbox(&mut self, command: SandboxCommand) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        };
        self.e.execute_sandbox_command(self.s, &request).unwrap();
    }
    fn put(&mut self, name: &str, zone: ZoneId) {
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
    fn spawn(&mut self, name: &str) -> ObjectId {
        self.put(name, ZoneId::Battlefield);
        *self.board(name).last().unwrap()
    }
    fn mutate(&mut self, object: ObjectId, mutation: PermanentMutation) {
        self.sandbox(SandboxCommand::MutatePermanent {
            object,
            mutations: vec![mutation],
        });
    }
    fn set_tapped(&mut self, object: ObjectId, tapped: bool) {
        self.mutate(object, PermanentMutation::SetTapped(tapped));
    }

    /// The permanents with this definition, ascending.
    fn board(&self, name: &str) -> Vec<ObjectId> {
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
    fn tapped(&self, id: ObjectId) -> bool {
        let view = self.view();
        let board = view["zones"]["battlefield"].as_array().unwrap();
        let object = board.iter().find(|o| id_of(o) == id).expect("in play");
        object["status"]["tapped"] == true
    }
    fn count(&self, zone: &str, name: &str) -> usize {
        self.view()["zones"][zone]["PLAYER_1"]
            .as_array()
            .unwrap_or_else(|| panic!("{zone}"))
            .iter()
            .filter(|o| o["cardDefId"] == name)
            .count()
    }
    fn exiled(&self, name: &str) -> usize {
        let view = self.view();
        let exile = view["zones"]["exile"].as_array().unwrap();
        exile.iter().filter(|o| o["cardDefId"] == name).count()
    }
    fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }
    /// The state hash with the zones and players that P1 sees, as one digest.
    fn digest(&self) -> String {
        let view = self.view();
        assert!(view["stateHash"].is_string());
        let parts = ["stateHash", "zones", "players"].map(|part| view[part].to_string());
        sha256(parts.concat().as_bytes()).to_hex()
    }
    /// What an undone activation must leave as it was.
    fn board_state(&self) -> (Value, Value) {
        let view = self.view();
        (view["zones"].clone(), view["players"].clone())
    }

    fn offered(&self, id: ObjectId, ability: &str) -> bool {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("not priority: {:?}", self.request())
        };
        actions.iter().any(
            |a| matches!(a, R::Activate { object, ability_id } if *object == id && ability_id == ability),
        )
    }
    /// Activates "go", which must be offered, and returns the next question.
    fn begin(&mut self, id: ObjectId) -> PendingChoiceRequest {
        assert!(self.offered(id, "go"), "not offered: {:?}", self.request());
        self.log.clear();
        self.answer(R::Activate {
            object: id,
            ability_id: "go".into(),
        });
        self.request()
    }
    /// Answers with the defaults, except that a mana window that can't pay yet gets the mana of
    /// every font, until P1 has priority and the stack is empty.
    fn settle(&mut self) {
        for _ in 0..200 {
            if self.at_main() {
                return;
            }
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
        panic!("did not settle: {:?}", self.request());
    }
    /// Cards that reach a graveyard together are put there in the default order.
    fn order_cards(&mut self) {
        while matches!(self.request().payload, ChoicePayload::OrderCards { .. }) {
            let r = self.request();
            self.answer(r.default_on_timeout);
        }
    }
    /// Activates "go" with default answers: it is paid and resolves.
    fn pay(&mut self, id: ObjectId) {
        let life = self.life();
        self.begin(id);
        self.settle();
        assert_eq!(self.life(), life + 1, "paid and resolved");
    }
}

fn id_of(o: &Value) -> ObjectId {
    let text = o["objectId"].as_str().expect("id");
    ObjectId::new(text.trim_start_matches("OBJ_").parse().expect("number"))
}

fn candidates(r: &PendingChoiceRequest) -> Vec<ObjectId> {
    match &r.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
        _ => panic!("no pick: {r:?}"),
    }
}

fn pick(objects: &[ObjectId]) -> R {
    R::SubmitObjectSelection {
        objects: objects.to_vec(),
    }
}

/// A match with the probe for `cost` and these permanents of P1, in this order.
fn board(cost: &Value, names: &[&str]) -> (Game, ObjectId, Vec<ObjectId>) {
    let (mut g, id) = Game::probe(cost);
    let ids = names.iter().map(|name| g.spawn(name)).collect();
    (g, id, ids)
}

/// Every order of `items`.
fn orders<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.is_empty() {
        return vec![vec![]];
    }
    let mut all = Vec::new();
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

/// `items` as the cost, and as a COMPOSITE.
fn shapes(items: Value) -> [Value; 2] {
    [items.clone(), json!([composite(items)])]
}

// ---------------------------------------------------------------------------------------------
// The offer.

/// REQ-CAST-001, REQ-API-002, REQ-DSL-007, CR 601.2h, 602.2b, 118.3: "a creature" and "a creature
/// with power 3 or more", whichever entered first and whichever item is listed first. The default
/// answers pay it, and nobody is asked about a creature that would leave the rest unpayable.
#[test]
fn req_cast_001_entry_order_does_not_matter() {
    type Item = fn(Value) -> Value;
    let exile: Item = |s| exile_n(s, 1);
    let pairs: [(Item, Item); 6] = [
        (sacrifice, sacrifice),
        (tap_objects, tap_objects),
        (return_to_hand, return_to_hand),
        (sacrifice, return_to_hand),
        (exile, sacrifice),
        (return_to_hand, exile),
    ];
    for (first, second) in pairs {
        for items in [
            json!([first(creatures()), second(strong())]),
            json!([first(strong()), second(creatures())]),
        ] {
            for cost in shapes(items) {
                for names in [[SMALL, LARGE], [LARGE, SMALL]] {
                    let (mut g, id, ids) = board(&cost, &names);
                    let r = g.begin(id);
                    assert!(
                        !matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. }),
                        "one choice only: {names:?} {cost}: {r:?}"
                    );
                    g.settle();
                    assert_eq!(g.life(), 21, "{names:?} {cost}");
                    let used = ids
                        .iter()
                        .filter(|id| g.log.iter().any(|e| e.1 == id.get()));
                    assert_eq!(used.count(), 2, "{names:?} {cost}");
                }
                // One creature is not enough for both items.
                for alone in [SMALL, LARGE] {
                    assert!(!offered_with(&cost, &[alone]), "{alone} {cost}");
                }
                assert!(!offered_with(&cost, &[SMALL, SMALL]), "{cost}");
            }
        }
    }
}

fn offered_with(cost: &Value, names: &[&str]) -> bool {
    let (g, id, _) = board(cost, names);
    g.offered(id, "go")
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: three items of which each pair overlaps, and counts above
/// one, in every order of entry.
#[test]
fn req_cast_001_overlapping_items_find_their_objects() {
    let both = || permanents(json!([artifact(), creature()]));
    let three = json!([
        sacrifice(artifacts()),
        sacrifice(creatures()),
        sacrifice(both())
    ]);
    let many = json!([sacrifice_n(creatures(), 2), exile_n(strong(), 1)]);
    for cost in [shapes(three.clone()), shapes(many.clone())].concat() {
        let of_three = cost.to_string().contains("Artifact");
        let names: &[&str] = match of_three {
            true => &[OTHER, SMALL, GEAR],
            false => &[SMALL, LARGE, SMALL],
        };
        for names in orders(names) {
            let (mut g, id, ids) = board(&cost, &names);
            g.pay(id);
            assert!(
                ids.iter().all(|id| g.log.contains(&("move", id.get()))),
                "{names:?} {cost}"
            );
        }
        // One object less, whichever: nothing pays it.
        for missing in 0..names.len() {
            let mut names = names.to_vec();
            names.remove(missing);
            assert!(!offered_with(&cost, &names), "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, CR 601.2f, 601.2h: the additional costs of a spell.
#[test]
fn req_cast_001_a_spell_with_two_additional_costs() {
    const SPELL: &str = "test.spell";
    let more = |id: &str, cost: Value| {
        json!({"kind":"STATIC","abilityId":id,"functionsIn":["STACK"],"effects":[{"type":"RULE",
            "kind":"ADDITIONAL_COST_REQUIRE","keyword":id,"optional":false,"cost":cost}]})
    };
    let abilities = json!([
        {"kind":"SPELL","abilityId":"s","effect":gain()},
        more("a", json!([sacrifice(creatures())])),
        more("b", json!([sacrifice(strong())])),
    ]);
    let mut spell = card(SPELL, &["Sorcery"], &[], abilities);
    spell.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    for names in [[SMALL, LARGE], [LARGE, SMALL]] {
        let mut g = Game::new(vec![spell.clone().seal().unwrap()]);
        g.put(SPELL, ZoneId::Hand(P1));
        let cast = |g: &Game| {
            let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
                panic!("not priority")
            };
            let mut casts = actions
                .into_iter()
                .filter(|a| matches!(a, R::InitiateCast { .. }));
            casts.next()
        };
        let first = g.spawn(names[0]);
        assert_eq!(cast(&g), None);
        let second = g.spawn(names[1]);
        let action = cast(&g).expect("offered");
        g.answer(action);
        g.settle();
        assert_eq!(g.life(), 21, "{names:?}");
        assert!(
            g.board(SMALL).is_empty() && g.board(LARGE).is_empty(),
            "{first:?} {second:?}"
        );
    }
}

/// REQ-CAST-001, REQ-API-002, CR 116.2, 601.2h: a special action whose cost picks twice.
#[test]
fn req_cast_001_a_special_action_with_two_picks() {
    const LATER: &str = "test.later";
    for cost in shapes(json!([sacrifice(creatures()), sacrifice(strong())])) {
        let plot =
            json!({"kind":"KEYWORD","abilityId":"p","keyword":"PLOT","params":{"cost":cost}});
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let spell = json!({"kind":"SPELL","abilityId":"s","effect":gain()});
            let mut g = Game::new(vec![card(LATER, &["Sorcery"], &[], json!([spell, plot]))]);
            g.put(LATER, ZoneId::Hand(P1));
            let special = |g: &Game| {
                let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
                    panic!("not priority")
                };
                let mut found = actions
                    .into_iter()
                    .filter(|a| matches!(a, R::SpecialAction { .. }));
                found.next()
            };
            g.spawn(names[0]);
            assert_eq!(special(&g), None);
            g.spawn(names[1]);
            let action = special(&g).unwrap_or_else(|| panic!("not offered: {names:?} {cost}"));
            g.answer(action);
            g.settle();
            assert_eq!(g.exiled(LATER), 1, "{names:?} {cost}");
            assert!(g.board(SMALL).is_empty() && g.board(LARGE).is_empty());
        }
    }
}

/// A sorcery in P1's hand, or in the graveyard, with a mana cost and more abilities.
const SPELL: &str = "test.spell";
/// An artifact with "sacrifice this: add {C}".
const BURST: &str = "test.burst";
/// An artifact with "{T}: add {C}".
const ROCK: &str = "test.rock";
/// A 5/5 for {5} and a 2/2 for {0}; the other permanents cost {2}.
const BIG: &str = "test.big";
const FREE: &str = "test.free";

fn mana_part(mana: &str) -> Value {
    json!({"cost":"PAY_MANA","mana":mana})
}
fn keyword(word: &str, params: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"k","keyword":word,"params":params})
}
fn additional(cost: &Value) -> Value {
    json!({"kind":"STATIC","abilityId":"more","functionsIn":["STACK"],"effects":[{"type":"RULE",
        "kind":"ADDITIONAL_COST_REQUIRE","keyword":"more","optional":false,"cost":cost}]})
}
fn spell_board(mana: &str, abilities: &[Value], from: ZoneId, names: &[&str]) -> Game {
    spell_board_with(mana, abilities, from, names, vec![])
}
fn spell_board_with(
    mana: &str,
    abilities: &[Value],
    from: ZoneId,
    names: &[&str],
    more: Vec<CardDefinitionDSL>,
) -> Game {
    let priced = |mut card: CardDefinitionDSL, mana: &str| {
        card.faces[0].mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
        card.seal().unwrap()
    };
    let mut all = vec![json!({"kind":"SPELL","abilityId":"s","effect":gain()})];
    all.extend_from_slice(abilities);
    let mut burst = mana_ability();
    burst["cost"] = json!([sacrifice(json!({"ref":"SELF"}))]);
    let mut cards = vec![
        priced(card(SPELL, &["Sorcery"], &[], json!(all)), mana),
        priced(five(card(BIG, &["Creature"], &[], json!([]))), "{5}"),
        priced(card(FREE, &["Creature"], &[], json!([])), "{0}"),
        card(BURST, &["Artifact"], &[], json!([burst])),
        card(ROCK, &["Artifact"], &[], json!([mana_ability()])),
    ];
    cards.extend(more);
    let mut g = Game::new(cards);
    g.put(SPELL, from);
    for name in names {
        g.spawn(name);
    }
    g
}

impl Game {
    /// The first offered way to cast or plot [`SPELL`].
    fn start_of_spell(&self) -> Option<R> {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("not priority: {:?}", self.request())
        };
        actions
            .into_iter()
            .find(|a| matches!(a, R::InitiateCast { .. } | R::SpecialAction { .. }))
    }
    /// Starts [`SPELL`] with every alternative and additional cost it has, and announces the
    /// sacrifice of `object`.
    fn start_and_announce(&mut self, object: ObjectId) {
        let action = self.start_of_spell().expect("offered");
        self.answer(action);
        if let ChoicePayload::ChooseCostsAndX {
            alternative_costs,
            additional_costs,
            ..
        } = self.request().payload
        {
            self.answer(R::ConfigureCosts {
                alternative: (!alternative_costs.is_empty()).then_some(0),
                additional: additional_costs.iter().map(|_| 0).collect(),
                x: None,
                symbol_options: vec![],
                harmonize: None,
            });
        }
        let r = self.until_asked();
        assert!(candidates(&r).contains(&object), "{r:?}");
        self.answer(pick(&[object]));
    }
    /// Pays what is asked for while something resolves, with the default picks.
    fn accept_payment(&mut self) {
        for _ in 0..20 {
            if self.at_main() {
                return;
            }
            let r = self.request();
            self.answer(match r.payload {
                ChoicePayload::PayManaAndCosts { .. } => R::PayCosts {
                    auto_pay: true,
                    methods: vec![],
                    mana_abilities: vec![],
                },
                _ => scripted_answer(&r),
            });
        }
        panic!("did not settle: {:?}", self.request());
    }
    /// Gives default answers until P1 is asked for objects or for mana.
    fn until_asked(&mut self) -> PendingChoiceRequest {
        for _ in 0..20 {
            let r = self.request();
            if matches!(
                r.payload,
                ChoicePayload::SelectObjectsFromZone { .. } | ChoicePayload::PayManaAndCosts { .. }
            ) {
                return r;
            }
            self.answer(r.default_on_timeout);
        }
        panic!("nobody was asked: {:?}", self.request());
    }
    /// Activates these mana abilities in the mana window.
    fn make_mana(&mut self, sources: &[ObjectId]) {
        self.answer(R::PayCosts {
            auto_pay: false,
            methods: vec![],
            mana_abilities: sources.iter().map(|&id| (id, "m".to_owned())).collect(),
        });
    }
}

/// The two keywords that announce a sacrifice whose mana value reduces the cost: a spell for {9}
/// with emerge {5}, and one for {5} with offering.
fn announcing() -> [(&'static str, Value); 2] {
    [
        ("{9}", keyword("EMERGE", json!({"cost":mana_part("{5}")}))),
        ("{5}", keyword("OFFERING", json!({"quality":creature()}))),
    ]
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2f, 601.2h: without mana only the 5/5 for {5} can be
/// announced, so another permanent has to pay "sacrifice a creature with power 3 or more".
#[test]
fn req_cast_001_an_announced_sacrifice_pays_no_other_item() {
    let cards = json!({"zones":["HAND"]});
    for (mana, word) in announcing() {
        for extra in [
            json!([sacrifice(strong())]),
            json!([discard(cards.clone()), sacrifice(strong())]),
        ] {
            for (names, payable) in [
                (vec![BIG], false),
                (vec![BIG, FREE], false),
                (vec![BIG, LARGE], true),
                (vec![BIG, FREE, LARGE], true),
            ] {
                for names in orders(&names) {
                    let abilities = [word.clone(), additional(&extra)];
                    let mut g = spell_board(mana, &abilities, ZoneId::Hand(P1), &names);
                    g.put(OTHER, ZoneId::Hand(P1));
                    let context = format!("{word} {extra} {names:?}");
                    assert_eq!(g.start_of_spell().is_some(), payable, "{context}");
                    if !payable {
                        continue;
                    }
                    let big = g.board(BIG)[0];
                    g.start_and_announce(big);
                    // Only for the discard is there a choice left.
                    while !g.at_main() {
                        let r = g.request();
                        let asked =
                            matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. });
                        assert!(!asked || r.hidden, "{context}: {r:?}");
                        g.answer(scripted_answer(&r));
                    }
                    assert_eq!(g.life(), 21, "{context}");
                    let left = [BIG, LARGE, FREE].map(|name| g.board(name).len());
                    let free = usize::from(names.contains(&FREE));
                    assert_eq!(left, [0, 0, free], "{context}");
                }
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2h: an announced sacrifice is no candidate for another
/// item, however many others there are.
#[test]
fn req_cast_001_an_announced_sacrifice_is_not_listed_again() {
    for (mana, word) in announcing() {
        let more = additional(&json!([sacrifice(creatures())]));
        for (names, word_first) in orders(&[BIG, LARGE, SMALL])
            .into_iter()
            .flat_map(|names| [(names.clone(), true), (names, false)])
        {
            let mut abilities = [word.clone(), more.clone()];
            abilities.sort_by_key(|ability| (*ability == word) != word_first);
            let mut g = spell_board(mana, &abilities, ZoneId::Hand(P1), &names);
            let big = g.board(BIG)[0];
            g.start_and_announce(big);
            let r = g.until_asked();
            let mut listed = vec![g.board(LARGE)[0], g.board(SMALL)[0]];
            listed.sort();
            assert_eq!(candidates(&r), listed, "{word} {names:?}");
            g.settle();
            assert_eq!((g.life(), g.board(BIG).len()), (21, 0), "{word} {names:?}");
        }
    }
}

/// "If a creature would be put into a graveyard, you gain 1 life instead."
fn keeps_creatures(id: &str) -> CardDefinitionDSL {
    let stays = json!({"kind":"REPLACEMENT","abilityId":"r",
        "match":{"event":"ZONE_CHANGE","affected":creatures(),"filters":{"to":"GRAVEYARD"}},
        "replaceWith":[{"op":"INSTEAD","instructions":gain()}]});
    card(id, &["Enchantment"], &[], json!([stays]))
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2f, 118.11: emerge {9} and offering announce two
/// permanents. One that an effect would keep can't be announced for both, so that it alone doesn't
/// take {10} off.
#[test]
fn req_cast_001_two_announced_sacrifices_are_two_permanents() {
    let emerge = keyword("EMERGE", json!({"cost":mana_part("{9}")}));
    let mut offering = keyword("OFFERING", json!({"quality":creature()}));
    offering["abilityId"] = json!("o");
    let abilities = [emerge, offering];
    for (names, payable) in [
        (vec![BIG], false),
        (vec![BIG, FREE], false),
        (vec![BIG, BIG], true),
    ] {
        for names in orders(&names) {
            let mut g = spell_board_with(
                "{20}",
                &abilities,
                ZoneId::Hand(P1),
                &names,
                vec![keeps_creatures("test.keeper")],
            );
            g.spawn("test.keeper");
            assert_eq!(g.start_of_spell().is_some(), payable, "{names:?}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 118.11, 614.6: the announced 5/5 pays "tap a creature with
/// power 3 or more" too if an effect keeps it, so the spell is offered.
#[test]
fn req_cast_001_an_announced_sacrifice_that_stays_pays_again() {
    let tapping = additional(&json!([tap_objects(strong())]));
    for (mana, word) in announcing() {
        for (names, kept) in orders(&[BIG, FREE])
            .into_iter()
            .flat_map(|names| [(names.clone(), true), (names, false)])
        {
            let abilities = [word.clone(), tapping.clone()];
            let more = vec![keeps_creatures("test.keeper")];
            let hand = ZoneId::Hand(P1);
            let mut g = spell_board_with(mana, &abilities, hand, &names, more);
            if kept {
                g.spawn("test.keeper");
            }
            assert_eq!(g.start_of_spell().is_some(), kept, "{word} {names:?}");
            if kept {
                let big = g.board(BIG)[0];
                g.start_and_announce(big);
                g.settle();
                assert!(g.tapped(big), "{word} {names:?}");
                assert_eq!(g.life(), 22, "resolved, and the creature stayed");
            }
        }
    }
}

/// Starts [`SPELL`] and returns the alternative cost that the default answer names.
fn default_alternative(g: &mut Game) -> Option<u32> {
    let action = g.start_of_spell().expect("offered");
    g.answer(action);
    let r = g.request();
    let R::ConfigureCosts {
        alternative,
        additional,
        ..
    } = &r.default_on_timeout
    else {
        panic!("not asked for the costs: {r:?}")
    };
    assert_eq!(*additional, Vec::<u32>::new());
    *alternative
}
/// [`keyword`] for each of these costs, with an ability id of its own.
fn alternatives(word: &str, costs: &[Value]) -> Vec<Value> {
    let ability = |(i, cost): (usize, &Value)| {
        let mut ability = keyword(word, json!({"cost":cost}));
        ability["abilityId"] = json!(format!("k{i}"));
        ability
    };
    costs.iter().enumerate().map(ability).collect()
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2g: "{7}, tap three untapped artifacts" with six
/// artifacts and three enchantments for mana can't be paid, but there are more ways to make {7}
/// than a preview looks at. So it is offered, but it isn't the default if another cost can be paid.
#[test]
fn req_cast_001_the_default_cost_is_shown_to_be_payable() {
    let mut three = tap_objects(artifacts());
    three["count"] = lit(3);
    let doubtful = json!([mana_part("{7}"), three]);
    let simple = json!([mana_part("{1}")]);
    let names = [&[ROCK; 6][..], &[FONT; 3]].concat();
    let from = || ZoneId::Graveyard(P1);
    let alone = alternatives("FLASHBACK", std::slice::from_ref(&doubtful));
    let g = spell_board("{9}", &alone, from(), &names);
    assert!(g.start_of_spell().is_some(), "undecided");
    for (costs, expected) in [
        ([doubtful.clone(), simple.clone()], 1),
        ([simple, doubtful], 0),
    ] {
        let mut g = spell_board("{9}", &alternatives("FLASHBACK", &costs), from(), &names);
        assert_eq!(default_alternative(&mut g), Some(expected));
        g.settle();
        assert_eq!((g.life(), g.exiled(SPELL)), (21, 1), "cast and exiled");
    }
}

/// REQ-CAST-001, REQ-CORE-006, CR 601.2b, 601.2h: the same for a cost that no search of 4096 states
/// decides: twelve creatures that each lack one of twelve counters, and one that has them all.
#[test]
fn req_cast_001_a_cost_beyond_the_bound_is_no_default() {
    let has = |kind: &str| json!({"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":lit(1)});
    let kinds: Vec<String> = (0..12).map(|i| format!("k{i}")).collect();
    let mut doubtful: Vec<Value> = kinds
        .iter()
        .map(|kind| sacrifice(permanents(json!([creature(), has(kind)]))))
        .collect();
    doubtful.push(sacrifice(permanents(json!([
        creature(),
        has("k0"),
        has("k1")
    ]))));
    let costs = [json!(doubtful), json!([mana_part("{1}")])];
    let abilities = alternatives("FLASHBACK", &costs);
    let mut g = spell_board("{9}", &abilities, ZoneId::Graveyard(P1), &[SMALL; 12]);
    g.spawn(FONT);
    for (i, object) in g.board(SMALL).into_iter().enumerate() {
        for (_, kind) in kinds.iter().enumerate().filter(|(k, _)| *k != i) {
            let kind = kind.clone();
            g.mutate(object, PermanentMutation::SetCounter { kind, amount: 1 });
        }
    }
    assert_eq!(default_alternative(&mut g), Some(1));
    g.settle();
    assert_eq!((g.life(), g.board(SMALL).len()), (21, 12));
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 702.48a: the default names no additional cost, so an
/// alternative that only an offering makes payable isn't the default if another can be paid.
#[test]
fn req_cast_001_the_default_cost_needs_no_offering() {
    let mut offering = keyword("OFFERING", json!({"quality":creature()}));
    offering["abilityId"] = json!("o");
    let costs = ["{6}", "{1}"].map(|mana| json!([mana_part(mana)]));
    let with = |costs: &[Value]| {
        let mut all = alternatives("FLASHBACK", costs);
        all.push(offering.clone());
        spell_board("{9}", &all, ZoneId::Graveyard(P1), &[BIG, FONT])
    };
    assert!(with(&costs[..1]).start_of_spell().is_some());
    let mut g = with(&costs);
    assert_eq!(default_alternative(&mut g), Some(1));
    g.settle();
    assert_eq!((g.life(), g.board(BIG).len()), (21, 1));
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 118.11: emerge {9} or {5} and "tap a creature with power 3
/// or more" with a 5/5 for {5}, a 2/2 for {0} and five mana. The {9} needs the 5/5 twice. An effect
/// can keep it, so that is offered, but the default is the {5}, which is paid with both.
#[test]
fn req_cast_001_the_default_cost_uses_an_announced_creature_once() {
    let tapping = additional(&json!([tap_objects(strong())]));
    for kept in [false, true] {
        for names in orders(&[BIG, FREE]) {
            let names = [&names[..], &[FONT; 5]].concat();
            let with = |costs: &[&str]| {
                let costs: Vec<Value> = costs.iter().map(|mana| mana_part(mana)).collect();
                let mut all = alternatives("EMERGE", &costs);
                all.push(tapping.clone());
                let more = vec![keeps_creatures("test.keeper")];
                let mut g = spell_board_with("{20}", &all, ZoneId::Hand(P1), &names, more);
                if kept {
                    g.spawn("test.keeper");
                }
                g
            };
            assert_eq!(with(&["{9}"]).start_of_spell().is_some(), kept);
            let mut g = with(&["{9}", "{5}"]);
            assert_eq!(default_alternative(&mut g), Some(1), "{kept} {names:?}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2f, 601.2g, 702.119a: the sacrifice for emerge {1} takes the
/// whole {1} off, so no mana is made that would tap a creature for "exile a tapped creature".
#[test]
fn req_cast_001_emerge_makes_no_mana_that_its_sacrifice_takes_off() {
    const DORK: &str = "test.dork";
    let emerge = keyword("EMERGE", json!({"cost":mana_part("{1}")}));
    let tapped = permanents(json!([creature(), {"pred":"TAPPED"}]));
    let abilities = [emerge, additional(&json!([exile_n(tapped, 1)]))];
    for (names, payable) in [
        (vec![DORK, DORK], false),
        // Only the one for {0} leaves the {1} to be paid.
        (vec![DORK, FREE], true),
        (vec![FREE, DORK], true),
    ] {
        let dork = card(DORK, &["Creature"], &[], json!([haste(), mana_ability()]));
        let mut g = spell_board_with("{9}", &abilities, ZoneId::Hand(P1), &names, vec![dork]);
        assert_eq!(g.start_of_spell().is_some(), payable, "{names:?}");
        if payable {
            let (free, dork) = (g.board(FREE)[0], g.board(DORK)[0]);
            g.start_and_announce(free);
            g.until_asked();
            g.make_mana(&[dork]);
            g.settle();
            assert_eq!((g.life(), g.exiled(DORK)), (21, 1), "{names:?}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2f: there are 25 times 24 ways to announce two
/// permanents, and only those with the last two pay. An offer that doesn't look at all of them is
/// made anyway, also if none pays.
#[test]
fn req_cast_001_more_announcements_than_are_looked_at() {
    let emerge = keyword("EMERGE", json!({"cost":mana_part("{9}")}));
    let mut offering = keyword("OFFERING", json!({"quality":creature()}));
    offering["abilityId"] = json!("o");
    let abilities = [emerge, offering];
    for names in [[vec![FREE; 23], vec![BIG; 2]].concat(), vec![FREE; 25]] {
        let g = spell_board("{20}", &abilities, ZoneId::Hand(P1), &names);
        assert!(g.start_of_spell().is_some(), "{names:?}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2f: no two of ten creatures without a mana value take
/// anything off, and all 90 pairs are looked at. With two that do, the spell is offered.
#[test]
fn req_cast_001_every_pair_of_ten_announcements_is_looked_at() {
    let emerge = keyword("EMERGE", json!({"cost":mana_part("{9}")}));
    let mut offering = keyword("OFFERING", json!({"quality":creature()}));
    offering["abilityId"] = json!("o");
    let abilities = [emerge, offering];
    for (names, payable) in [
        (vec![FREE; 10], false),
        ([vec![FREE; 8], vec![BIG; 2]].concat(), true),
        ([vec![BIG; 2], vec![FREE; 8]].concat(), true),
    ] {
        let g = spell_board("{20}", &abilities, ZoneId::Hand(P1), &names);
        assert_eq!(g.start_of_spell().is_some(), payable, "{names:?}");
    }
}

/// A 2/2 that gives the other creatures +1/+1.
fn leader(id: &str) -> CardDefinitionDSL {
    let others = permanents(json!([creature(),
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]));
    let boost = json!({"type":"CHAR","layer":"7c","affected":others,
        "modification":{"op":"MODIFY_PT","power":1,"toughness":1}});
    let ability = json!({"kind":"STATIC","abilityId":"b","effects":[boost]});
    card(id, &["Creature"], &[], json!([ability]))
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2h, 702.119a: the creature that gives the others power
/// is announced for emerge or for offering. What was announced for one item is not looked for in
/// another once that creature has left, so the rest of the cost is paid.
#[test]
fn req_cast_001_a_booster_can_be_an_announced_sacrifice() {
    let having = |n: i64| permanents(json!([creature(), power("GE", n)]));
    let mut offering = keyword("OFFERING", json!({"quality":creature()}));
    offering["abilityId"] = json!("o");
    let extras = [
        sacrifice(having(3)),
        sacrifice(having(2)),
        sacrifice(creatures()),
        tap_objects(having(2)),
    ];
    for (extra, both) in extras.iter().flat_map(|e| [(e, true), (e, false)]) {
        // Two creatures take {2} off each, one takes {2} off.
        let emerge = keyword(
            "EMERGE",
            json!({"cost":mana_part(if both { "{4}" } else { "{2}" })}),
        );
        let mut abilities = vec![emerge, additional(&json!([extra]))];
        abilities.extend(both.then(|| offering.clone()));
        for first in [true, false] {
            let hand = ZoneId::Hand(P1);
            let mut g = spell_board_with("{30}", &abilities, hand, &[], vec![leader("test.lead")]);
            let lead = g.spawn("test.lead");
            g.spawn(SMALL);
            let large = g.spawn(LARGE);
            g.spawn(LARGE);
            let announced = if first { [lead, large] } else { [large, lead] };
            g.start_and_announce(announced[0]);
            if both {
                let r = g.until_asked();
                assert!(candidates(&r).contains(&announced[1]), "{r:?}");
                g.answer(pick(&[announced[1]]));
            }
            let life = g.life();
            g.accept_payment();
            assert_eq!(
                g.life(),
                life + 1,
                "{extra} {both} {first}: paid and resolved"
            );
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: "sacrifice an artifact, sacrifice a creature, sacrifice a
/// creature with power 3 or more" with a 2/2, a 2/2 artifact, two other artifacts and a creature that
/// gives the others +1/+1, which has to stay to the end. So both 2/2s are needed for the others.
#[test]
fn req_api_002_what_changes_others_is_kept_for_the_last_item() {
    let cost = json!([
        sacrifice(artifacts()),
        sacrifice(creatures()),
        sacrifice(strong())
    ]);
    let leader = leader("test.banner");
    for names in orders(&[GEAR, OTHER, OTHER, SMALL, "test.banner"]) {
        for (cost, names, usable) in [
            (cost.clone(), names.clone(), vec![OTHER]),
            // Two items: everything but the creature that changes the others.
            (
                json!([sacrifice(creatures()), sacrifice(strong())]),
                names.clone(),
                vec![GEAR, SMALL],
            ),
        ] {
            let source = card(PROBE, &["Enchantment"], &[], json!([go(&cost)]));
            let mut g = Game::new(vec![source, leader.clone()]);
            let id = g.spawn(PROBE);
            for name in &names {
                g.spawn(name);
            }
            let r = g.begin(id);
            let mut expected: Vec<ObjectId> =
                usable.iter().flat_map(|name| g.board(name)).collect();
            expected.sort();
            assert_eq!(candidates(&r), expected, "{names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: "return a creature, tap an untapped creature, return a
/// tapped creature": the second item has creatures enough, but the third needs the one it taps.
#[test]
fn req_cast_001_an_item_with_enough_objects_taps_one_for_another() {
    let tapped = permanents(json!([creature(), {"pred":"TAPPED"}]));
    for cost in shapes(json!([
        return_to_hand(creatures()),
        tap_objects(creatures()),
        return_to_hand(tapped)
    ])) {
        let (mut g, id, ids) = board(&cost, &[SMALL, LARGE, SMALL, SMALL]);
        let r = g.begin(id);
        assert_eq!(candidates(&r), ids, "{cost}");
        g.settle();
        assert_eq!((g.life(), g.board(SMALL).len()), (21, 2), "{cost}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: "discard a card, discard an artifact card, reveal an
/// artifact card": of two artifact cards neither can be spared, though each item alone finds
/// enough.
#[test]
fn req_cast_001_a_discard_leaves_a_card_to_reveal() {
    let in_hand = json!({"zones":["HAND"],"op":"AND","conditions":[artifact()]});
    let any = discard(json!({"zones":["HAND"]}));
    let reveal = json!({"cost":"REVEAL","selector":in_hand});
    for cost in shapes(json!([any, discard(in_hand.clone()), reveal])) {
        let (mut g, id) = Game::probe(&cost);
        assert!(!g.offered(id, "go"), "{cost}");
        g.put(OTHER, ZoneId::Hand(P1));
        assert!(!g.offered(id, "go"), "{cost}");
        g.put(OTHER, ZoneId::Hand(P1));
        let r = g.begin(id);
        assert_eq!(candidates(&r).len(), 3, "the creature cards: {cost}");
        g.settle();
        assert_eq!((g.life(), g.count("hands", OTHER)), (21, 1), "{cost}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: "discard a card, discard an artifact card, reveal an
/// artifact card with power 3 or more, reveal a Food card": the hand has three artifact cards, but
/// two of them are revealed, so the third is kept for the second item.
#[test]
fn req_cast_001_a_discard_leaves_two_cards_to_reveal() {
    let in_hand = |conditions| json!({"zones":["HAND"],"op":"AND","conditions":conditions});
    let reveal = |conditions| json!({"cost":"REVEAL","selector":in_hand(conditions)});
    let food = json!({"pred":"HAS_SUBTYPE","value":{"name":"Food"}});
    let cost = json!([
        discard(json!({"zones":["HAND"]})),
        discard(in_hand(json!([artifact()]))),
        reveal(json!([artifact(), power("GE", 3)])),
        reveal(json!([food]))
    ]);
    for cost in shapes(cost) {
        for names in orders(&[FRAME, FOOD, OTHER]) {
            let (mut g, id) = Game::probe(&cost);
            for name in &names {
                g.put(name, ZoneId::Hand(P1));
            }
            let r = g.begin(id);
            let hand = g.view()["zones"]["hands"]["PLAYER_1"].clone();
            let others: Vec<ObjectId> = hand
                .as_array()
                .expect("own hand")
                .iter()
                .filter(|o| !names.iter().any(|name| o["cardDefId"] == *name))
                .map(id_of)
                .collect();
            assert_eq!(candidates(&r), others, "{names:?} {cost}");
            g.settle();
            let left = [FRAME, FOOD, OTHER].map(|name| g.count("hands", name));
            assert_eq!((g.life(), left), (21, [1, 1, 0]), "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, CR 116.2, 601.2g, 601.2h: a special action makes no mana that is there already,
/// so nothing gets tapped for it that an item wants tapped. What makes the mana can put a card
/// where an item looks for it.
#[test]
fn req_cast_001_a_special_action_makes_only_the_mana_it_needs() {
    let tapped = permanents(json!([artifact(), {"pred":"TAPPED"}]));
    let cost = json!([mana_part("{1}"), sacrifice(tapped)]);
    for (rock_first, rock_tapped) in [(true, false), (false, false), (true, true)] {
        let names = if rock_first {
            [ROCK, FONT]
        } else {
            [FONT, ROCK]
        };
        let mut g = spell_board("{9}", &plot(&cost), ZoneId::Hand(P1), &names);
        assert!(g.start_of_spell().is_some(), "its mana taps the artifact");
        let (font, rock) = (g.board(FONT)[0], g.board(ROCK)[0]);
        g.set_tapped(rock, rock_tapped);
        g.answer(R::Activate {
            object: font,
            ability_id: "m".into(),
        });
        assert_eq!(g.start_of_spell().is_some(), rock_tapped);
    }
    let cards = json!({"zones":["GRAVEYARD"],"pred":"IS_CARD_OR_TOKEN"});
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":cards,
        "count":lit(1)});
    let cost = json!([mana_part("{1}"), exile]);
    for (name, payable) in [(BURST, true), (ROCK, false)] {
        let mut g = spell_board("{9}", &plot(&cost), ZoneId::Hand(P1), &[name]);
        let action = g.start_of_spell();
        assert_eq!(action.is_some(), payable, "{name}");
        let Some(action) = action else { continue };
        g.answer(action);
        g.until_asked();
        let source = g.board(name)[0];
        g.make_mana(&[source]);
        g.settle();
        assert_eq!((g.exiled(SPELL), g.exiled(name)), (1, 1));
    }
}

/// REQ-CAST-001, CR 601.2b, 601.2h, 702.180a: the creature tapped for harmonize {2} is tapped when
/// "tap an untapped creature" is paid.
#[test]
fn req_cast_001_a_creature_tapped_for_harmonize_pays_no_other_item() {
    let harmonize = keyword("HARMONIZE", json!({"cost":[mana_part("{2}")]}));
    let more = additional(&json!([tap_objects(creatures())]));
    for (names, payable) in [
        (vec![SMALL], false),
        (vec![SMALL, SMALL], true),
        (vec![SMALL, LARGE], true),
        (vec![LARGE, SMALL], true),
    ] {
        let abilities = [harmonize.clone(), more.clone()];
        let mut g = spell_board("{9}", &abilities, ZoneId::Graveyard(P1), &names);
        let action = g.start_of_spell();
        assert_eq!(action.is_some(), payable, "{names:?}");
        let Some(action) = action else { continue };
        g.answer(action);
        let ChoicePayload::ChooseCostsAndX {
            harmonize_candidates,
            ..
        } = g.request().payload
        else {
            panic!("no costs to choose: {:?}", g.request())
        };
        g.answer(R::ConfigureCosts {
            alternative: Some(0),
            additional: vec![],
            x: None,
            symbol_options: vec![],
            harmonize: harmonize_candidates.first().copied(),
        });
        g.settle();
        assert_eq!(g.life(), 21, "{names:?}");
    }
}

fn plot(cost: &Value) -> [Value; 1] {
    [keyword("PLOT", json!({"cost":cost}))]
}

/// REQ-CAST-001, REQ-API-002, CR 116.2, 601.2g, 601.2h, 701.67a: a special action makes its mana
/// first, also the mana for waterbend, and what is used up for it pays no other item.
#[test]
fn req_cast_001_a_special_action_makes_its_mana_first() {
    let bend = json!([waterbend()]);
    let both = json!([sacrifice(artifacts()), waterbend()]);
    let tapping = json!([mana_part("{1}"), tap_objects(artifacts())]);
    let sacrificing = json!([mana_part("{1}"), sacrifice(artifacts())]);
    for (cost, names, payable) in [
        (&bend, vec![FONT], true),
        (&bend, vec![OTHER], true),
        (&bend, vec![SMALL], true),
        (&bend, vec![], false),
        (&both, vec![OTHER, FONT], true),
        (&both, vec![OTHER, SMALL], true),
        (&both, vec![FONT], false),
        (&both, vec![BURST], false),
        // The sacrifice comes first, but the mana before both.
        (&both, vec![OTHER], false),
        (&both, vec![ROCK], true),
        (&tapping, vec![BURST], false),
        (&tapping, vec![ROCK], false),
        (&tapping, vec![BURST, OTHER], true),
        (&tapping, vec![BURST, BURST], true),
        (&tapping, vec![FONT, OTHER], true),
        (&sacrificing, vec![ROCK], true),
        (&sacrificing, vec![BURST], false),
    ] {
        for names in orders(&names) {
            let mut g = spell_board("{9}", &plot(cost), ZoneId::Hand(P1), &names);
            let action = g.start_of_spell();
            assert_eq!(action.is_some(), payable, "{names:?} {cost}");
            let Some(action) = action else { continue };
            g.answer(action);
            for _ in 0..10 {
                if g.at_main() {
                    break;
                }
                let r = g.request();
                match &r.payload {
                    ChoicePayload::PayManaAndCosts {
                        auto_pay: false,
                        mana_abilities,
                        ..
                    } => {
                        let made = mana_abilities.first().expect("a mana ability").0;
                        g.make_mana(&[made]);
                    }
                    _ => g.answer(scripted_answer(&r)),
                }
            }
            assert_eq!(g.exiled(SPELL), 1, "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, CR 116.2, 601.2g: a special action makes no mana if the pool has it all, so
/// nothing is left that could tap the only artifact or use it up.
#[test]
fn req_cast_001_a_special_action_with_the_mana_in_the_pool() {
    for cost in [
        json!([mana_part("{1}"), tap_objects(artifacts())]),
        json!([waterbend(), tap_objects(artifacts())]),
    ] {
        let mut g = spell_board("{9}", &plot(&cost), ZoneId::Hand(P1), &[FONT, BURST]);
        let font = g.board(FONT)[0];
        g.answer(R::Activate {
            object: font,
            ability_id: "m".into(),
        });
        let action = g.start_of_spell().expect("offered");
        g.answer(action);
        g.settle();
        assert_eq!((g.exiled(SPELL), g.board(BURST).len()), (1, 1), "{cost}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2g, 601.2h: "{4}, tap three untapped artifacts" with three
/// artifacts and four enchantments for mana. Of the 35 ways to make {4} one leaves the artifacts
/// untapped, and whether a preview gets to it or not, the action is offered and can be paid.
#[test]
fn req_cast_001_more_ways_to_make_mana_than_are_looked_at() {
    let mut three = tap_objects(artifacts());
    three["count"] = lit(3);
    let cost = json!([mana_part("{4}"), three]);
    let rocks = [ROCK; 3];
    let fonts = [FONT; 4];
    for names in [
        [&rocks[..], &fonts[..]].concat(),
        [&fonts[..], &rocks[..]].concat(),
    ] {
        let mut g = spell_board("{9}", &plot(&cost), ZoneId::Hand(P1), &names);
        let action = g.start_of_spell().expect("offered");
        g.answer(action);
        g.until_asked();
        let fonts = g.board(FONT);
        g.make_mana(&fonts);
        g.settle();
        assert_eq!(g.exiled(SPELL), 1, "{names:?}");

        let source = card(PROBE, &["Enchantment"], &[], json!([go(&cost)]));
        let rock = card(ROCK, &["Artifact"], &[], json!([mana_ability()]));
        let mut g = Game::new(vec![source, rock]);
        let id = g.spawn(PROBE);
        for name in &names {
            g.spawn(name);
        }
        g.begin(id);
        let fonts = g.board(FONT);
        g.make_mana(&fonts);
        g.settle();
        assert_eq!(g.life(), 21, "{names:?}");
    }
    // With one artifact less there is no way at all, and with one enchantment less neither.
    for names in [
        [&rocks[1..], &fonts[..]].concat(),
        [&rocks[..], &fonts[1..]].concat(),
        [&rocks[1..], &fonts[..], &[FONT]].concat(),
    ] {
        let g = spell_board("{9}", &plot(&cost), ZoneId::Hand(P1), &names);
        assert_eq!(g.start_of_spell(), None, "{names:?}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2g, 601.2h, 701.67a: "{2}, tap three untapped artifacts,
/// waterbend {2}" with three artifacts and four enchantments for mana. Only the four enchantments
/// leave the artifacts untapped. Whether a preview gets to them or not, the ability is offered.
#[test]
fn req_cast_001_more_ways_to_make_waterbend_mana_than_are_looked_at() {
    let mut three = tap_objects(artifacts());
    three["count"] = lit(3);
    let bend = json!({"cost":"WATERBEND","mana":"{2}"});
    let mana = mana_part("{2}");
    for cost in [json!([mana, three, bend]), json!([mana, bend, three])] {
        for names in [
            [ROCK, ROCK, ROCK, FONT, FONT, FONT, FONT],
            [FONT, FONT, FONT, FONT, ROCK, ROCK, ROCK],
            [ROCK, FONT, ROCK, FONT, FONT, ROCK, FONT],
        ] {
            let source = card(PROBE, &["Enchantment"], &[], json!([go(&cost)]));
            let rock = card(ROCK, &["Artifact"], &[], json!([mana_ability()]));
            let mut g = Game::new(vec![source, rock]);
            let id = g.spawn(PROBE);
            for name in &names {
                g.spawn(name);
            }
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            g.begin(id);
            let fonts = g.board(FONT);
            g.make_mana(&fonts);
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, REQ-TURN-002, CR 508.1h, 508.1i, 601.2h: an attack cost with two overlapping
/// items. Nobody is offered the 5/5 for the first, because only it can pay the second.
#[test]
fn req_cast_001_an_attack_cost_with_two_picks() {
    const STRIKER: &str = "test.striker";
    let big = permanents(json!([creature(), power("GE", 4)]));
    let cost = json!([sacrifice(creatures()), sacrifice(big)]);
    let toll = json!({"kind":"STATIC","abilityId":"toll","effects":[{"type":"RULE",
        "kind":"ATTACK_COST","attackers":{"ref":"SELF"},"cost":cost}]});
    for names in orders(&[LARGE, SMALL, STRIKER]) {
        let abilities = json!([haste(), toll]);
        let mut g = Game::new(vec![card(STRIKER, &["Creature"], &[], abilities)]);
        for name in &names {
            g.spawn(name);
        }
        let ids = |g: &Game, name: &str| g.board(name)[0];
        let (large, small, striker) = (ids(&g, LARGE), ids(&g, SMALL), ids(&g, STRIKER));
        for _ in 0..20 {
            if matches!(g.request().payload, ChoicePayload::DeclareAttackers { .. }) {
                break;
            }
            let r = g.request();
            g.answer(scripted_answer(&r));
        }
        g.answer(R::SubmitAttackers {
            attacks: vec![(striker, ChoiceTarget::Player(P2))],
        });
        let r = g.until_asked();
        let mut listed = vec![small, striker];
        listed.sort();
        assert_eq!(candidates(&r), listed, "{names:?}");
        g.log.clear();
        g.answer(pick(&[small]));
        g.order_cards();
        let r = g.request();
        assert!(
            matches!(r.payload, ChoicePayload::PriorityAction { .. }),
            "{names:?}: {r:?}"
        );
        let moved: Vec<u64> = g
            .log
            .iter()
            .filter(|e| e.0 == "move")
            .map(|e| e.1)
            .collect();
        assert_eq!(moved, [small.get(), large.get()], "{names:?}");
        assert!(g.tapped(striker), "{names:?} attacks");
    }
}

/// "Creatures get +1/+1."
fn boost(id: &str, types: &[&str]) -> CardDefinitionDSL {
    let boost = json!({"type":"CHAR","layer":"7c","affected":creatures(),
        "modification":{"op":"MODIFY_PT","power":1,"toughness":1}});
    let ability = json!({"kind":"STATIC","abilityId":"b","effects":[boost]});
    card(id, types, &[], json!([ability]))
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 604.3: the power of a card in a hand or a graveyard can
/// depend on what an earlier item does.
#[test]
fn req_cast_001_an_item_can_change_a_card_in_another_zone() {
    const GROWING: &str = "test.growing";
    let artifacts_in_play = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE",
        "value":{"name":"Artifact"}}});
    let sized = json!({"kind":"STATIC","abilityId":"s","effects":[{"type":"CHAR","layer":"7a",
        "affected":{"ref":"SELF"},"isCDA":true,
        "modification":{"op":"SET_BASE_PT","power":artifacts_in_play,"toughness":1}}]});
    let growing = card(
        GROWING,
        &["Artifact", "Creature"],
        &["Food"],
        json!([sized]),
    );
    let food = json!({"pred":"HAS_SUBTYPE","value":{"name":"Food"}});
    let shrunk = |zone: &str| json!({"zones":[zone],"op":"AND","conditions":[food,power("LE", 0)]});
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD",
        "selector":shrunk("GRAVEYARD"),"count":lit(1)});
    for (item, zone) in [
        (discard(shrunk("HAND")), ZoneId::Hand(P1)),
        (exile, ZoneId::Graveyard(P1)),
    ] {
        for cost in shapes(json!([exile_n(artifacts(), 1), item])) {
            let mut g = Game::new(vec![
                card(PROBE, &["Enchantment"], &[], json!([go(&cost)])),
                growing.clone(),
            ]);
            let id = g.spawn(PROBE);
            g.spawn(OTHER);
            assert!(!g.offered(id, "go"), "{cost}");
            g.put(GROWING, zone);
            assert!(g.offered(id, "go"), "{cost}");
            g.pay(id);
            assert!(g.board(OTHER).is_empty(), "{cost}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2f, 601.2h, 702.122a: abilities cost another item more, so the
/// creatures tapped for crew 2 have to leave something for it. The default taps no creature that
/// adds no power.
#[test]
fn req_cast_001_crew_leaves_what_an_increase_needs() {
    const VEHICLE: &str = "test.vehicle";
    const WALL: &str = "test.wall";
    let game = |more: Value, names: &[&str]| {
        let mut wall = card(WALL, &["Creature"], &[], json!([]));
        wall.faces[0].power = serde_json::from_value(lit(0)).unwrap();
        let crew = json!([keyword("CREW", json!({"n":2}))]);
        let law = json!([{"kind":"STATIC","abilityId":"law","effects":[{"type":"RULE",
            "kind":"COST_INCREASE","cost":[more]}]}]);
        let mut g = Game::new(vec![
            wall.seal().unwrap(),
            card(VEHICLE, &["Artifact"], &["Vehicle"], crew),
            card("test.law", &["Enchantment"], &[], law),
        ]);
        g.spawn("test.law");
        let font = g.spawn(FONT);
        g.spawn(VEHICLE);
        // Rules are looked at again after an action.
        g.answer(R::Activate {
            object: font,
            ability_id: "m".into(),
        });
        for name in names {
            g.spawn(name);
        }
        g
    };
    let crewing = |g: &Game| {
        let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
            panic!("not priority")
        };
        let vehicle = g.board(VEHICLE)[0];
        actions
            .into_iter()
            .find(|a| matches!(a, R::Activate { object, .. } if *object == vehicle))
    };
    let is_paid = |mut g: Game, context: &str| {
        for _ in 0..20 {
            if g.at_main() {
                break;
            }
            let r = g.request();
            g.answer(scripted_answer(&r));
        }
        let tapped = g.log.iter().filter(|e| e.0 == "tap").count();
        assert!(tapped > 0, "{context}: reversed");
        g
    };
    // One of the two has to be left for the other item.
    let tapping = tap_objects(creatures());
    assert_eq!(crewing(&game(tapping.clone(), &[LARGE])), None);
    for names in [[SMALL, LARGE], [LARGE, SMALL]] {
        let mut g = game(tapping.clone(), &names);
        g.answer(crewing(&g).expect("offered"));
        let r = g.until_asked();
        let R::SubmitObjectSelection { objects } = &r.default_on_timeout else {
            panic!("{r:?}")
        };
        assert_eq!((candidates(&r).len(), objects.len()), (2, 1), "{names:?}");
        g.log.clear();
        let g = is_paid(g, "crew");
        assert!(g.tapped(g.board(SMALL)[0]) && g.tapped(g.board(LARGE)[0]));
    }
    assert_eq!(crewing(&game(tapping.clone(), &[LARGE])), None);
    assert_eq!(crewing(&game(tapping, &[WALL, WALL])), None);
    // Nothing is in the way of the default: all with power.
    for names in [[SMALL, WALL], [WALL, SMALL]] {
        let mut g = game(sacrifice(artifacts()), &names);
        g.spawn(OTHER);
        g.answer(crewing(&g).expect("offered"));
        let r = g.until_asked();
        assert_eq!(r.default_on_timeout, pick(&g.board(SMALL)), "{names:?}");
        g.log.clear();
        is_paid(g, "default");
    }
}

/// REQ-CAST-001, CR 107.6, 601.2g, 701.67a: "waterbend {1}, {Q}" and "{1}, {Q}" with the mana in
/// the pool: the untapped source can still be tapped for mana that nothing needs. Another mana
/// source that entered first doesn't help.
#[test]
fn req_cast_001_a_source_is_tapped_for_mana_that_nothing_needs() {
    for first in [waterbend(), mana_part("{1}")] {
        for cost in [
            json!([first, untap()]),
            json!([untap(), first]),
            json!([first, composite(json!([untap()]))]),
        ] {
            for own_mana in [true, false] {
                let mut abilities = vec![go(&cost)];
                if own_mana {
                    let mut own = mana_ability();
                    own["abilityId"] = json!("own");
                    abilities.push(own);
                }
                // Not something that waterbend can tap.
                let source = card(PROBE, &["Enchantment"], &[], json!(abilities));
                let mut g = Game::new(vec![source]);
                let fonts = [g.spawn(FONT), g.spawn(FONT)];
                let id = g.spawn(PROBE);
                g.answer(R::Activate {
                    object: fonts[1],
                    ability_id: "m".into(),
                });
                assert_eq!(g.offered(id, "go"), own_mana, "{cost}");
                if !own_mana {
                    continue;
                }
                let r = g.begin(id);
                let ChoicePayload::PayManaAndCosts { auto_pay, .. } = r.payload else {
                    panic!("no mana window: {r:?}")
                };
                assert!(!auto_pay, "{cost}");
                g.answer(R::PayCosts {
                    auto_pay: false,
                    methods: vec![],
                    mana_abilities: vec![(id, "own".into())],
                });
                g.settle();
                assert_eq!((g.life(), g.tapped(id)), (21, false), "{cost}");
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, REQ-DSL-007, CR 601.2h: a COMPOSITE that isn't the last item. The
/// questions for its parts leave what follows it payable, and so do those after it. Its random
/// discard comes after its other parts, wherever it is listed.
#[test]
fn req_api_002_questions_in_and_after_a_composite() {
    let random = json!({"cost":"DISCARD","selector":{"zones":["HAND"]},"count":lit(1),
        "random":true});
    let more = [sacrifice(creatures()), sacrifice(strong())];
    for first in [
        json!([sacrifice(creatures()), sacrifice(artifacts())]),
        json!([random, sacrifice(creatures())]),
    ] {
        let cost = json!([composite(first), more[0], more[1]]);
        for names in orders(&[LARGE, SMALL, SMALL, SMALL]) {
            let (mut g, id, _) = board(&cost, &names);
            g.spawn(OTHER);
            let mut r = g.begin(id);
            // The default is the first of them.
            let mut left = g.board(SMALL);
            for _ in 0..2 {
                assert_eq!(candidates(&r), left, "{names:?} {cost}");
                g.answer(pick(&[left.remove(0)]));
                g.order_cards();
                r = g.request();
            }
            g.settle();
            assert_eq!((g.life(), g.board(SMALL).len()), (21, 1), "{names:?}");
        }
    }
    // The random discard is listed first of all parts, and paid last.
    let parts = json!([random, sacrifice(creatures()), sacrifice(strong())]);
    let cost = json!([composite(parts)]);
    for names in orders(&[LARGE, SMALL, SMALL]) {
        let (mut g, id, _) = board(&cost, &names);
        let r = g.begin(id);
        assert_eq!(candidates(&r), g.board(SMALL), "{names:?}");
        g.settle();
        assert_eq!(g.life(), 21, "{names:?}");
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: a source that one item of its own cost needs is not taken
/// for another. Without a symbol of its own it is listed by its id.
#[test]
fn req_cast_001_the_source_is_kept_for_the_item_that_needs_it() {
    let me = || json!({"ref":"SELF"});
    for cost in [
        json!([sacrifice(creatures()), sacrifice(me())]),
        json!([return_to_hand(creatures()), exile_n(strong(), 1)]),
        json!([
            tap_objects(creatures()),
            sacrifice(creatures()),
            tap_objects(strong())
        ]),
    ] {
        for source_first in [true, false] {
            let mut g = Game::new(vec![five(card(
                PROBE,
                &["Creature"],
                &[],
                json!([go(&cost)]),
            ))]);
            let id = if source_first {
                g.spawn(PROBE)
            } else {
                g.spawn(SMALL);
                g.spawn(PROBE)
            };
            if source_first {
                assert!(!g.offered(id, "go"), "{cost}");
                g.spawn(SMALL);
            }
            g.pay(id);
            assert!(g.log.iter().any(|e| e.1 == id.get()), "{cost}");
        }
    }
    let cost = json!([sacrifice(creatures())]);
    let source = card(PROBE, &["Creature"], &[], json!([go(&cost)]));
    let mut g = Game::new(vec![source]);
    let id = g.spawn(PROBE);
    let small = g.spawn(SMALL);
    let r = g.begin(id);
    assert_eq!(candidates(&r), [id, small]);
    assert_eq!(r.default_on_timeout, pick(&[id]));
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 107.5: "{T}, sacrifice a creature, sacrifice an artifact"
/// with the source as the oldest creature and one artifact creature. Once the {T} is paid the
/// source still comes last, but only it leaves the artifact creature for the artifact.
#[test]
fn req_cast_001_the_source_is_picked_last_after_its_tap() {
    for cost in shapes(json!([
        tap(),
        sacrifice(creatures()),
        sacrifice(artifacts())
    ])) {
        let source = card(PROBE, &["Creature"], &[], json!([go(&cost), haste()]));
        let mut g = Game::new(vec![source]);
        let id = g.spawn(PROBE);
        assert!(!g.offered(id, "go"));
        let gear = g.spawn(GEAR);
        g.pay(id);
        assert!(g.board(PROBE).is_empty() && g.board(GEAR).is_empty());
        let events = [("tap", id), ("move", id), ("move", gear)];
        assert_eq!(g.log[..3], events.map(|(e, id)| (e, id.get())), "{cost}");
        // With another creature the source is only the last choice.
        let mut g = Game::new(vec![card(
            PROBE,
            &["Creature"],
            &[],
            json!([go(&cost), haste()]),
        )]);
        let id = g.spawn(PROBE);
        let (_, small) = (g.spawn(GEAR), g.spawn(SMALL));
        let r = g.begin(id);
        assert_eq!(candidates(&r), [small, id], "{cost}");
        assert_eq!(r.default_on_timeout, pick(&[small]));
        g.settle();
        assert_eq!(g.board(PROBE), [id], "{cost}");
    }
}

// ---------------------------------------------------------------------------------------------
// What one object can do.

/// REQ-DSL-007, CR 601.2h, 118.3: one creature is tapped and then sacrificed, exiled or returned.
/// It isn't tapped twice, and once it has moved nothing can tap it.
#[test]
fn req_dsl_007_one_creature_is_tapped_and_then_moved() {
    for moving in [
        sacrifice(creatures()),
        exile_n(creatures(), 1),
        return_to_hand(creatures()),
    ] {
        for cost in shapes(json!([tap_objects(creatures()), moving])) {
            let (mut g, id, ids) = board(&cost, &[SMALL]);
            g.pay(id);
            let only = ids[0].get();
            assert_eq!(g.log[..2], [("tap", only), ("move", only)], "{cost}");
        }
        for cost in shapes(json!([moving, tap_objects(creatures())])) {
            assert!(!offered_with(&cost, &[SMALL]), "{cost}");
            assert!(offered_with(&cost, &[SMALL, SMALL]), "{cost}");
        }
    }
    let twice = json!([tap_objects(creatures()), tap_objects(creatures())]);
    assert!(!offered_with(&twice, &[SMALL]));
    // A tapped creature can still be sacrificed, so the untapped one is left for the other item.
    let cost = json!([sacrifice(creatures()), tap_objects(creatures())]);
    for tapped in [0, 1] {
        let (mut g, id, ids) = board(&cost, &[SMALL, SMALL]);
        g.set_tapped(ids[tapped], true);
        g.pay(id);
        let events = [("move", ids[tapped]), ("tap", ids[1 - tapped])];
        assert_eq!(g.log[..2], events.map(|(e, id)| (e, id.get())));
    }
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h: an item can want an object tapped that an earlier item
/// taps, or untapped, so that the earlier one has to take another.
#[test]
fn req_dsl_007_an_item_can_depend_on_the_status() {
    let status = |status: &str| permanents(json!([creature(), {"pred":status}]));
    for cost in shapes(json!([
        tap_objects(creatures()),
        sacrifice(status("TAPPED"))
    ])) {
        let (mut g, id, ids) = board(&cost, &[SMALL]);
        g.pay(id);
        assert_eq!(g.log[1], ("move", ids[0].get()), "{cost}");
    }
    for cost in shapes(json!([
        tap_objects(creatures()),
        sacrifice(permanents(
            json!([creature(), power("GE", 3), {"pred":"UNTAPPED"}])
        ))
    ])) {
        assert!(!offered_with(&cost, &[LARGE]), "{cost}");
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let (mut g, id, _) = board(&cost, &names);
            g.pay(id);
            assert!(g.board(LARGE).is_empty(), "{names:?} {cost}");
        }
    }
}

/// REQ-DSL-007, CR 601.2h, 122.1: two items that remove counters share those of one object, and the
/// first leaves the second what it needs.
#[test]
fn req_dsl_007_counters_are_counted_for_every_item() {
    let charge = |g: &mut Game, id: ObjectId, amount: i64| {
        let kind = "charge".to_owned();
        g.mutate(id, PermanentMutation::SetCounter { kind, amount });
    };
    let both = || permanents(json!([artifact(), creature()]));
    for cost in shapes(json!([
        remove_counters(artifacts(), 1),
        remove_counters(both(), 2)
    ])) {
        for (gear, other, offered) in [(3, 0, true), (2, 1, true), (2, 0, false), (1, 5, false)] {
            for gear_first in [true, false] {
                let (mut g, id, _) = board(&cost, &[]);
                let names = if gear_first {
                    [GEAR, OTHER]
                } else {
                    [OTHER, GEAR]
                };
                for name in names {
                    let object = g.spawn(name);
                    charge(&mut g, object, if name == GEAR { gear } else { other });
                }
                assert_eq!(g.offered(id, "go"), offered, "{gear} {other} {cost}");
                if offered {
                    g.pay(id);
                }
            }
        }
    }
    // A counter put for one item can be removed for the next.
    let put = json!({"cost":"PUT_COUNTERS","on":artifacts(),"kind":"charge","amount":lit(1)});
    for cost in shapes(json!([put, remove_counters(both(), 1)])) {
        for names in [[OTHER, GEAR], [GEAR, OTHER]] {
            let (mut g, id, _) = board(&cost, &names);
            g.pay(id);
        }
        assert!(!offered_with(&cost, &[OTHER]), "{cost}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 613.1: a creature that makes the others stronger. Whether
/// it leaves first decides which creatures fit the second item, so the candidates of one board
/// don't settle it.
#[test]
fn req_cast_001_a_permanent_that_changes_others() {
    const BANNER: &str = "test.banner";
    let boost = json!({"type":"CHAR","layer":"7c",
        "affected":permanents(json!([creature(),
            {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}])),
        "modification":{"op":"MODIFY_PT","power":1,"toughness":1}});
    let banner = || {
        card(
            BANNER,
            &["Creature"],
            &[],
            json!([{"kind":"STATIC","abilityId":"b","effects":[boost]}]),
        )
    };
    let probe = |cost: &Value| card(PROBE, &["Enchantment"], &[], json!([go(cost)]));
    let run = |cost: &Value, names: &[&str]| {
        let mut g = Game::new(vec![probe(cost), banner()]);
        let id = g.spawn(PROBE);
        let ids: Vec<_> = names.iter().map(|name| g.spawn(name)).collect();
        let offered = g.offered(id, "go");
        if offered {
            g.pay(id);
        }
        (offered, ids, g)
    };
    // A 2/2 has power 2 or less only once the banner is gone.
    let weak = permanents(json!([creature(), power("LE", 2)]));
    for cost in shapes(json!([sacrifice(creatures()), sacrifice(weak)])) {
        for names in [[SMALL, BANNER], [BANNER, SMALL]] {
            let (offered, _, g) = run(&cost, &names);
            assert!(offered, "{names:?} {cost}");
            let first = g.log.iter().find(|e| e.0 == "move").expect("sacrificed");
            assert!(g.board(SMALL).is_empty() && g.board(BANNER).is_empty());
            assert!(first.1 > 0);
        }
    }
    // It has power 3 or more only while the banner is there.
    for cost in shapes(json!([sacrifice(creatures()), sacrifice(strong())])) {
        for names in orders(&[SMALL, SMALL, BANNER]) {
            let (offered, ids, g) = run(&cost, &names);
            assert!(offered, "{names:?} {cost}");
            assert_eq!(g.board(BANNER).len(), 1, "{names:?} {cost}");
            assert_eq!(ids.len(), 3);
        }
        assert!(!run(&cost, &[SMALL, BANNER]).0, "{cost}");
    }
}

/// REQ-CAST-001, CR 118.11, 614.6, 601.2h: a payment that the search takes for impossible goes on
/// while an effect may keep an object: the one that stayed pays the next item too.
#[test]
fn req_cast_001_an_object_that_stays_pays_again() {
    let gears = permanents(json!([artifact(), creature()]));
    let stays = json!({"kind":"REPLACEMENT","abilityId":"r",
        "match":{"event":"ZONE_CHANGE","affected":gears,"filters":{"to":"GRAVEYARD"}},
        "replaceWith":[{"op":"INSTEAD","instructions":gain()}]});
    let cost = json!([
        sacrifice(creatures()),
        sacrifice(strong()),
        sacrifice(strong())
    ]);
    let mut g = Game::new(vec![
        card(PROBE, &["Enchantment"], &[], json!([go(&cost)])),
        card("test.ward", &["Enchantment"], &[], json!([stays])),
    ]);
    let id = g.spawn(PROBE);
    g.spawn("test.ward");
    let ids = [LARGE, SMALL, FRAME].map(|name| g.spawn(name));
    g.begin(id);
    g.answer(pick(&ids[..1]));
    g.settle();
    assert_eq!(g.life(), 23, "stayed twice, and resolved");
    assert_eq!((g.board(FRAME).len(), g.board(SMALL).len()), (1, 1));
}

/// A board and a cost, and which of the candidates of its first item leave the rest payable.
struct Switched<'a> {
    label: &'a str,
    cards: Vec<CardDefinitionDSL>,
    names: &'a [&'a str],
    /// Whether an ability of the source is activated first.
    prepared: Option<Value>,
    cost: Value,
    usable: &'a [usize],
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 118.3, 613.1: an effect that ends, or changes, when a cost
/// taps or moves an object that isn't its source. The question for the first item knows it.
#[test]
fn req_cast_001_effects_that_a_payment_switches() {
    const AURA: &str = "test.aura";
    const STAR: &str = "test.star";
    let count = |selector: Value| json!({ "COUNT": selector });
    let at_least =
        |n: i64| json!({"pred":"COMPARE","cmp":"GE","lhs":count(creatures()),"rhs":lit(n)});
    let boost = |affected: Value, power: Value, toughness: Value| {
        json!({"type":"CHAR","layer":"7c","affected":affected,
            "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}})
    };
    let fixed = |effect: Value| json!({"kind":"STATIC","abilityId":"b","effects":[effect]});
    let aura = |abilities: Value| card(AURA, &["Enchantment"], &[], abilities);
    let all = || boost(creatures(), json!(1), json!(1));
    let until = |duration: Value, effect: Value| json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[effect]}]);
    let two = |second: Value| json!([sacrifice(creatures()), sacrifice(second)]);
    let four = &[LARGE, SMALL, SMALL, SMALL];
    let mut star = card(STAR, &["Creature"], &[], json!([]));
    star.faces[0].power = serde_json::from_value(count(creatures())).unwrap();
    star.faces[0].toughness = star.faces[0].power.clone();
    let star = star.seal().unwrap();
    let case = |label, cards, names, cost, usable| Switched {
        label,
        cards,
        names,
        prepared: None,
        cost,
        usable,
    };
    let small = &[1usize, 2, 3];
    let cases = [
        case(
            "an amount that counts",
            vec![aura(json!([fixed(boost(
                creatures(),
                count(artifacts()),
                json!(0)
            ))]))],
            &[GEAR, SMALL, SMALL],
            two(strong()),
            &[1, 2],
        ),
        case(
            "a number of picks that counts",
            vec![],
            &[GEAR, SMALL, OTHER],
            json!([sacrifice(creatures()),
                {"cost":"SACRIFICE","selector":artifacts(),"count":count(creatures())}]),
            &[0, 1],
        ),
        case(
            "a printed power that counts",
            vec![star],
            &[LARGE, SMALL, STAR],
            two(strong()),
            &[1, 2],
        ),
        Switched {
            prepared: Some(until(
                json!({"kind":"FOR_AS_LONG_AS","predicate":at_least(4)}),
                all(),
            )),
            ..case("a duration", vec![], four, two(strong()), small)
        },
    ];
    for Switched {
        label,
        mut cards,
        names,
        prepared,
        cost,
        usable,
    } in cases
    {
        let mut abilities = vec![go(&cost)];
        if let Some(effect) = &prepared {
            let life = json!([{"cost":"PAY_LIFE","amount":lit(1)}]);
            abilities.push(json!({"kind":"ACTIVATED","abilityId":"prepare","cost":life,
                "effect":effect}));
        }
        let has_aura = cards.iter().any(|c| c.card_def_id == AURA);
        cards.push(card(PROBE, &["Enchantment"], &[], json!(abilities)));
        let start = || {
            let mut g = Game::new(cards.clone());
            let id = g.spawn(PROBE);
            if has_aura {
                g.spawn(AURA);
            }
            let ids: Vec<_> = names.iter().map(|name| g.spawn(name)).collect();
            if prepared.is_some() {
                g.answer(R::Activate {
                    object: id,
                    ability_id: "prepare".into(),
                });
                g.settle();
            }
            (g, id, ids)
        };
        let (mut g, id, ids) = start();
        assert_eq!(g.offered(id, "go"), !usable.is_empty(), "{label}");
        if usable.is_empty() {
            continue;
        }
        let r = g.begin(id);
        let listed = candidates(&r);
        let want: Vec<_> = usable.iter().map(|&i| ids[i]).collect();
        assert_eq!(listed, want, "{label}");
        for choice in listed {
            let (mut g, id, _) = start();
            let life = g.life();
            g.begin(id);
            g.answer(pick(&[choice]));
            g.settle();
            assert_eq!(g.life(), life + 1, "{label} {choice:?}");
        }
    }
}

/// REQ-API-002, REQ-CAST-001, CR 118.11, 614.6, 601.2h: while an effect can keep an object that a
/// cost moves or taps, the question lists every candidate: the picked one may stay.
#[test]
fn req_api_002_replaced_payments_list_every_candidate() {
    const WARD: &str = "test.ward";
    let instead = json!([{"op":"INSTEAD","instructions":gain()}]);
    let stays = json!({"kind":"REPLACEMENT","abilityId":"r",
        "match":{"event":"ZONE_CHANGE","affected":creatures(),"filters":{"to":"GRAVEYARD"}},
        "replaceWith":instead});
    let elsewhere = {
        let mut other = stays.clone();
        other["replaceWith"] = json!([{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]);
        other
    };
    let untapped = json!({"kind":"REPLACEMENT","abilityId":"r",
        "match":{"event":"TAPPED","affected":creatures()},"replaceWith":instead});
    let tap_strong = json!([tap_objects(creatures()), tap_objects(strong())]);
    let two = json!([sacrifice(creatures()), sacrifice(strong())]);
    for (label, ward, cost, all) in [
        ("moves", &stays, &two, true),
        ("goes elsewhere", &elsewhere, &two, false),
        ("taps", &untapped, &tap_strong, true),
        ("another event", &untapped, &two, true),
    ] {
        let cards = vec![
            card(PROBE, &["Enchantment"], &[], json!([go(cost)])),
            card(WARD, &["Enchantment"], &[], json!([ward])),
        ];
        let mut g = Game::new(cards);
        let id = g.spawn(PROBE);
        g.spawn(WARD);
        let ids = [LARGE, SMALL, GEAR].map(|name| g.spawn(name));
        assert!(g.offered(id, "go"), "{label}");
        let r = g.begin(id);
        assert!(!g.at_main(), "{label}");
        let from = usize::from(!all);
        assert_eq!(candidates(&r), ids[from..], "{label}");
        assert_eq!(r.default_on_timeout, pick(&ids[1..2]), "{label}");
        g.settle();
        assert!(g.life() > 20, "{label}");
    }
}

/// REQ-CAST-001, CR 601.2h: a card that one item puts into the graveyard can be exiled for the
/// next, and it can matter which.
#[test]
fn req_cast_001_an_item_can_feed_the_next() {
    let strong_card = json!({"zones":["GRAVEYARD"],"op":"AND",
        "conditions":[creature(), power("GE", 3)]});
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":strong_card,
        "count":lit(1)});
    for cost in shapes(json!([sacrifice(creatures()), exile])) {
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let (mut g, id, _) = board(&cost, &names);
            g.pay(id);
            assert_eq!((g.exiled(LARGE), g.board(SMALL).len()), (1, 1), "{cost}");
        }
        assert!(!offered_with(&cost, &[SMALL]), "{cost}");
    }
}

// ---------------------------------------------------------------------------------------------
// Automatic payment.

/// REQ-CAST-001, REQ-API-002, REQ-TEST-001, CR 601.2g, 601.2h, 701.67a: waterbend and the picks
/// share the permanents. If the only artifact is needed for the sacrifice, the pool doesn't cover
/// the cost yet, and once the mana is made the payment ends.
#[test]
fn req_cast_001_waterbend_leaves_the_other_items_their_objects() {
    for cost in shapes(json!([sacrifice(artifacts()), waterbend()])) {
        let (mut g, id, ids) = board(&cost, &[OTHER]);
        assert!(!g.offered(id, "go"), "{cost}");
        let font = g.spawn(FONT);
        let r = g.begin(id);
        let ChoicePayload::PayManaAndCosts { auto_pay, .. } = &r.payload else {
            panic!("{r:?}")
        };
        assert!(!auto_pay, "{cost}");
        g.settle();
        assert_eq!(g.life(), 21, "{cost}");
        assert!(g.tapped(font));
        assert!(g.log.contains(&("move", ids[0].get())), "{cost}");
        // A second artifact pays the waterbend.
        let (mut g, id, _) = board(&cost, &[OTHER, OTHER]);
        g.pay(id);
    }
    // Tapped for waterbend and then sacrificed: one artifact is enough.
    for cost in shapes(json!([waterbend(), sacrifice(artifacts())])) {
        let (mut g, id, ids) = board(&cost, &[OTHER]);
        g.pay(id);
        let only = ids[0].get();
        assert_eq!(g.log[..2], [("tap", only), ("move", only)], "{cost}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 701.67a: the artifact tapped for waterbend is one that the
/// next item doesn't need untapped.
#[test]
fn req_cast_001_waterbend_taps_what_no_later_item_needs() {
    let untapped = permanents(json!([artifact(), creature(), {"pred":"UNTAPPED"}]));
    for cost in shapes(json!([waterbend(), sacrifice(untapped)])) {
        for names in [[OTHER, GEAR], [GEAR, OTHER]] {
            let (mut g, id, _) = board(&cost, &names);
            g.pay(id);
            assert!(g.tapped(g.board(OTHER)[0]), "{names:?} {cost}");
        }
    }
}

/// A match with these permanents of P1 in this order, each with its charge counters.
fn charged(cards: Vec<CardDefinitionDSL>, order: &[(&str, i64)]) -> Game {
    let mut g = Game::new(cards);
    for (name, amount) in order {
        let id = g.spawn(name);
        let kind = "charge".to_owned();
        let amount = *amount;
        g.mutate(id, PermanentMutation::SetCounter { kind, amount });
    }
    g
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 701.67a: exiling two artifacts, removing two counters and
/// "{T}, waterbend {1}" with the source as the only one with two counters: the exile leaves it, and
/// the mana source pays the {1}.
#[test]
fn req_cast_001_automatic_payment_keeps_the_source_for_its_symbol() {
    let mut either = artifacts();
    either["zones"] = json!(["BATTLEFIELD", "GRAVEYARD"]);
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":either,
        "count":lit(2)});
    let cost = json!([
        exile,
        remove_counters(artifacts(), 2),
        composite(json!([tap(), waterbend()]))
    ]);
    for order in orders(&[(PROBE, 2), (FOOD, 1), (OTHER, 1), (FONT, 0)]) {
        let source = card(PROBE, &["Artifact"], &[], json!([go(&cost)]));
        let mut g = charged(vec![source], &order);
        let id = g.board(PROBE)[0];
        g.pay(id);
        assert_eq!((g.exiled(FOOD), g.exiled(OTHER)), (1, 1), "{order:?}");
        assert!(g.tapped(id) && g.tapped(g.board(FONT)[0]), "{order:?}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 107.6, 701.67a: waterbend, a counter from an untapped
/// artifact, an exile by total mana value and {Q}. The Food can't be tapped for the waterbend,
/// because its counter is needed while it is untapped. Without that counter nothing pays the cost:
/// the only other one with counters is the source, which is tapped until it is exiled.
#[test]
fn req_cast_001_automatic_payment_covers_waterbend_and_exile() {
    const RUNE: &str = "test.rune";
    let untapped = permanents(json!([artifact(), {"pred":"UNTAPPED"}]));
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":artifacts(),
        "minTotalMV":lit(4)});
    let cost = json!([waterbend(), remove_counters(untapped, 1), exile, untap()]);
    for on_food in [1, 0] {
        for order in orders(&[(RUNE, 2), (FOOD, on_food), (FONT, 1), (PROBE, 2)]) {
            let cards = vec![
                card(RUNE, &["Enchantment"], &[], json!([])),
                card(PROBE, &["Artifact"], &["Food"], json!([go(&cost)])),
            ];
            let mut g = charged(cards, &order);
            for _ in 0..4 {
                g.put(OTHER, ZoneId::Graveyard(P1));
            }
            let id = g.board(PROBE)[0];
            g.set_tapped(id, true);
            assert_eq!(g.offered(id, "go"), on_food == 1, "{order:?}");
            if on_food == 1 {
                g.pay(id);
                assert_eq!((g.exiled(PROBE), g.exiled(FOOD)), (1, 1), "{order:?}");
                assert_eq!(g.count("graveyards", OTHER), 4);
                assert!(g.tapped(g.board(FONT)[0]), "{order:?}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The question.

/// REQ-API-002, REQ-CAST-001, CR 601.2h: a pick lists exactly the objects that leave the rest
/// payable. Each of them pays the cost, and so do the default and a timeout.
#[test]
fn req_api_002_a_question_lists_no_trap() {
    for cost in shapes(json!([sacrifice(creatures()), sacrifice(strong())])) {
        let names = [LARGE, SMALL, GEAR];
        for choice in [Some(1), Some(2), None] {
            let (mut g, id, ids) = board(&cost, &names);
            let r = g.begin(id);
            assert_eq!(candidates(&r), ids[1..], "{cost}");
            assert_eq!(r.default_on_timeout, pick(&ids[1..2]));
            match choice {
                Some(i) => g.answer(pick(&[ids[i]])),
                None => {
                    g.e.submit_timeout(g.s, P1).expect("timeout");
                }
            }
            g.settle();
            assert_eq!(g.life(), 21, "{choice:?} {cost}");
            assert!(g.board(LARGE).is_empty());
            // The trap is refused like any other object that isn't listed.
            let (mut g, id, ids) = board(&cost, &names);
            let r = g.begin(id);
            let answer = pick(&ids[..1]);
            assert!(respond(&mut g.e, g.s, P1, r.request_id, answer).is_err());
        }
        // With two strong ones either can go first.
        let (mut g, id, ids) = board(&cost, &[LARGE, SMALL, FRAME]);
        assert_eq!(candidates(&g.begin(id)), ids, "{cost}");
    }
}

/// REQ-API-002, REQ-CAST-001, REQ-TEST-001, CR 601.2h, 734.1: each listed object is possible, but
/// two of them together can leave the rest unpayable. The answer is legal and the action reversed.
#[test]
fn req_api_002_a_bad_combination_is_reversed() {
    for cost in shapes(json!([sacrifice_n(creatures(), 2), sacrifice(strong())])) {
        let (mut g, id, ids) = board(&cost, &[LARGE, FRAME, SMALL]);
        let before = g.board_state();
        let r = g.begin(id);
        assert_eq!(candidates(&r), ids, "{cost}");
        assert_eq!(r.default_on_timeout, pick(&[ids[0], ids[2]]));
        g.answer(pick(&ids[..2]));
        g.order_cards();
        assert!(g.at_main(), "{:?}", g.request());
        assert_eq!(g.board_state(), before);
        assert_eq!(g.life(), 20);
        g.pay(id);
    }
}

/// REQ-API-002, REQ-CORE-004, CR 601.2h: which cards in a hand can pay is asked of the player who
/// pays and shown to nobody else, and a random discard says nothing about what will be discarded.
#[test]
fn req_api_002_candidates_in_a_hand_stay_hidden() {
    let in_hand = |conditions: Value| json!({"zones":["HAND"],"op":"AND","conditions":conditions});
    let cost = json!([
        discard(in_hand(json!([creature()]))),
        discard(in_hand(json!([creature(), power("GE", 5)])))
    ]);
    let (mut g, id, _) = board(&cost, &[]);
    for name in [LARGE, SMALL, GEAR] {
        g.put(name, ZoneId::Hand(P1));
    }
    let hand: Vec<_> = g.view()["zones"]["hands"]["PLAYER_1"]
        .as_array()
        .unwrap()
        .iter()
        .map(id_of)
        .collect();
    let r = g.begin(id);
    let listed = candidates(&r);
    assert_eq!(r.chooser, P1);
    assert!(listed.iter().all(|id| hand.contains(id)) && !listed.is_empty());
    assert!(
        listed.len() < hand.len(),
        "the only strong card is kept: {listed:?}"
    );
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        let view = json!(g.e.get_player_view(g.s, viewer).unwrap()).to_string();
        for id in &hand {
            assert!(!view.contains(&format!("OBJ_{}\"", id.get())), "{viewer:?}");
        }
        assert!(!view.contains(LARGE), "{viewer:?}");
    }
    g.settle();
    assert_eq!(g.life(), 21);

    // At random: offered while there are enough cards, whatever is discarded later.
    let any = json!({"zones":["HAND"]});
    let random = json!({"cost":"DISCARD","selector":any,"count":lit(1),"random":true});
    let cost = json!([
        random,
        discard(in_hand(json!([creature(), power("GE", 5)])))
    ]);
    let (mut g, id, _) = board(&cost, &[]);
    let offered = g.offered(id, "go");
    g.put(LARGE, ZoneId::Hand(P1));
    assert!(!offered && g.offered(id, "go"));
}

/// REQ-CORE-006, REQ-API-002, CR 601.2h, 734.1: a cost that no search of 4096 states decides is
/// offered, and its question lists all candidates with the lowest id as the default.
#[test]
fn req_core_006_a_cost_beyond_the_bound_is_offered() {
    // Every creature has its own set of counters, and the last items want more than there are:
    // nothing pays it, but no short search can know.
    let has = |kind: &str| json!({"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":lit(1)});
    let kinds: Vec<String> = (0..12).map(|i| format!("k{i}")).collect();
    let mut costs: Vec<Value> = kinds
        .iter()
        .map(|kind| sacrifice(permanents(json!([creature(), has(kind)]))))
        .collect();
    costs.push(sacrifice(permanents(json!([
        creature(),
        has("k0"),
        has("k1")
    ]))));
    let (mut g, id, _) = board(&json!(costs), &[]);
    let mut ids = Vec::new();
    for i in 0..12 {
        let object = g.spawn(SMALL);
        // Object i lacks one kind, so that no two are alike.
        for (k, kind) in kinds.iter().enumerate() {
            if k != i {
                let kind = kind.clone();
                g.mutate(object, PermanentMutation::SetCounter { kind, amount: 1 });
            }
        }
        ids.push(object);
    }
    let before = g.board_state();
    let r = g.begin(id);
    assert_eq!(candidates(&r), ids[1..], "all that have the first counter");
    assert_eq!(r.default_on_timeout, pick(&ids[1..2]));
    for _ in 0..20 {
        if g.at_main() {
            break;
        }
        let r = g.request();
        g.answer(r.default_on_timeout.clone());
    }
    assert!(g.at_main(), "{:?}", g.request());
    assert_eq!((g.life(), g.board_state()), (20, before), "reversed");
}

// ---------------------------------------------------------------------------------------------
// Determinism and untrusted costs.

/// What [`Game::digest`] gave after the payments below at commit beede4d3.
const PINNED: [&str; 5] = [
    "ae88c5e4ae82e26efb6a8f940e306392fdbe6ee5477175dcc210b5d0c6f2c25d",
    "ac79e641d2593fc4f027dba57565725694ad01a55b70103d97b5f5faafcdad25",
    "d8c16993c9fd507c6fb016d46f9ac0a0dedafaeba76820efd1b1f322753635d4",
    "72ef7a23cb7868619ad5b560fb342101cff57566c1a8ec30b964c701d4036930",
    "2ef5f439ec82c3d3947ea0ca4afe96e4a3d52ab1bcb3cef4ebbdf890c253fa2a",
];

/// REQ-CORE-001, REQ-CORE-006, CR 601.2h: the same match gives the same questions and hashes, and
/// costs without a conflict end in the state they ended in before the search existed.
#[test]
fn req_core_006_costs_without_a_conflict_keep_their_state_hash() {
    let run = |cost: &Value, names: &[&str], symbol: bool| {
        let types: &[&str] = if symbol {
            &["Artifact"]
        } else {
            &["Enchantment"]
        };
        let mut g = Game::new(vec![card(PROBE, types, &[], json!([go(cost)]))]);
        let id = g.spawn(PROBE);
        for name in names {
            g.spawn(name);
        }
        g.begin(id);
        g.settle();
        assert!(g.life() != 20, "{cost}");
        g.digest()
    };
    let cases = [
        (
            json!([sacrifice(creatures()), sacrifice(strong())]),
            vec![SMALL, LARGE],
            false,
        ),
        (
            json!([sacrifice(artifacts()), tap()]),
            vec![OTHER, FOOD],
            true,
        ),
        (
            json!([composite(json!([
                tap_objects(creatures()),
                sacrifice_n(creatures(), 2)
            ]))]),
            vec![SMALL, GEAR, LARGE],
            false,
        ),
        (
            json!([waterbend(), return_to_hand(creatures())]),
            vec![GEAR, SMALL, OTHER],
            false,
        ),
        (
            json!([{"cost":"FORAGE"}, {"cost":"PAY_LIFE","amount":lit(2)}]),
            vec![OTHER, FOOD, FOOD],
            false,
        ),
    ];
    let hashes = cases.map(|(cost, names, symbol)| {
        let hash = run(&cost, &names, symbol);
        assert_eq!(run(&cost, &names, symbol), hash, "{cost}");
        hash
    });
    assert_eq!(hashes, PINNED);
}

/// REQ-CAST-001, REQ-API-002: costs that no card should have are answered without a panic, a hang
/// or a guess: deep and wide COMPOSITE nodes, huge and negative amounts.
#[test]
fn req_api_002_extreme_costs_are_harmless() {
    let mut deep = json!([sacrifice(creatures()), sacrifice(strong())]);
    for _ in 0..12 {
        deep = json!([composite(deep)]);
    }
    assert!(offered_with(&deep, &[LARGE, SMALL]));
    let huge = 9_007_199_254_740_991;
    for cost in [
        json!([
            sacrifice_n(creatures(), huge),
            sacrifice_n(creatures(), huge)
        ]),
        json!([sacrifice_n(creatures(), huge), sacrifice(strong())]),
        json!([sacrifice_n(creatures(), -1), sacrifice(strong())]),
        json!([
            remove_counters(artifacts(), huge),
            remove_counters(artifacts(), huge)
        ]),
        json!([{"cost":"COLLECT_EVIDENCE","n":lit(huge)}, sacrifice(strong())]),
        json!([{"cost":"PAY_LIFE","amount":lit(huge)}, {"cost":"PAY_LIFE","amount":lit(huge)},
            sacrifice(strong())]),
        json!([{"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":creatures(),
            "minTotalMV":lit(huge)}, sacrifice(strong())]),
        json!([{"cost":"PAY_ENERGY","amount":lit(-1)}, sacrifice(strong())]),
        json!([{"cost":"WATERBEND","mana":"{99}"}, sacrifice(strong())]),
    ] {
        for cost in shapes(cost) {
            assert!(!offered_with(&cost, &[LARGE, SMALL, GEAR]), "{cost}");
        }
    }
    let put = json!({"cost":"PUT_COUNTERS","on":creatures(),"kind":"charge","amount":lit(3)});
    let zero = json!([
        sacrifice_n(creatures(), 0),
        put,
        sacrifice(creatures()),
        sacrifice(strong())
    ]);
    let (mut g, id, _) = board(&zero, &[LARGE, SMALL]);
    g.pay(id);
    // Many items, of which the last is the narrow one.
    let mut many = vec![sacrifice(creatures()); 40];
    many.push(sacrifice(strong()));
    let mut names = vec![LARGE];
    names.resize(41, SMALL);
    let (mut g, id, _) = board(&json!(many), &names);
    let r = g.begin(id);
    assert!(
        !matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. })
            || candidates(&r).len() == 40,
        "{r:?}"
    );
    g.settle();
    assert_eq!(g.life(), 21);
    names.pop();
    assert!(!offered_with(&json!(many), &names));
}

/// REQ-CAST-001, CR 107.6, 601.2h, 701.67a: "{Q}, waterbend {1}" with the source as the only
/// permanent that can be tapped, no mana, and the source tapped: once untapped, it is tapped again.
#[test]
fn req_cast_001_an_untapped_source_pays_for_waterbend() {
    let tapped_source = |cost: &Value| {
        let source = card(PROBE, &["Artifact"], &[], json!([go(cost)]));
        let mut g = Game::new(vec![source]);
        let id = g.spawn(PROBE);
        g.set_tapped(id, true);
        (g, id)
    };
    for cost in shapes(json!([untap(), waterbend()])) {
        let (mut g, id) = tapped_source(&cost);
        g.pay(id);
        assert!(g.tapped(id), "{cost}");
    }
    // It can't pay twice.
    let (g, id) = tapped_source(&json!([untap(), waterbend(), waterbend()]));
    assert!(!g.offered(id, "go"));
}

/// A match with the probe, an artifact with `cost` and a mana ability if `mana`, tapped or not.
fn artifact_source(cost: &Value, tapped: bool, mana: bool) -> (Game, ObjectId) {
    let mut abilities = vec![go(cost)];
    if mana {
        abilities.push(mana_ability());
    }
    let mut g = Game::new(vec![card(PROBE, &["Artifact"], &[], json!(abilities))]);
    let id = g.spawn(PROBE);
    g.set_tapped(id, tapped);
    (g, id)
}

/// REQ-CAST-001, CR 107.6, 601.2h, 701.26a, 701.67a: "tap an untapped artifact, {Q}" and
/// "waterbend {1}, {Q}" with an untapped source: the source is tapped for the first part, alone and
/// next to another artifact, because it has to be tapped for its {Q}.
#[test]
fn req_cast_001_a_source_is_tapped_for_a_part_and_untapped() {
    for tapping in [tap_objects(artifacts()), waterbend()] {
        for cost in shapes(json!([tapping, untap()])) {
            for others in [0, 1] {
                let (mut g, id) = artifact_source(&cost, false, false);
                for _ in 0..others {
                    g.spawn(OTHER);
                }
                g.pay(id);
                assert_eq!(g.log, [("tap", id.get()), ("untap", id.get())], "{cost}");
                assert!(!g.tapped(id), "{cost}");
            }
        }
    }
}

/// REQ-CAST-001, CR 107.5, 107.6, 118.3: own symbols that the status of the source doesn't allow
/// are refused, whatever else the source could be tapped for later.
#[test]
fn req_cast_001_symbols_that_cannot_be_paid_are_refused() {
    let artifact = || tap_objects(artifacts());
    for (items, tapped) in [
        (json!([tap()]), true),
        (json!([untap()]), false),
        (json!([tap(), tap()]), false),
        (json!([tap(), tap()]), true),
        (json!([untap(), untap()]), false),
        (json!([untap(), untap()]), true),
        (json!([untap(), artifact()]), false),
        (json!([tap(), untap(), untap()]), false),
        (json!([tap(), untap(), tap(), untap(), tap(), tap()]), false),
        (json!([artifact(), untap(), untap()]), false),
    ] {
        for cost in shapes(items) {
            // Without mana to pay, the mana ability of the source can't be activated.
            let (g, id) = artifact_source(&cost, tapped, true);
            assert!(!g.offered(id, "go"), "{tapped} {cost}");
        }
    }
}

/// REQ-CAST-001, CR 107.6, 118.3: a cost with more than four own symbols is offered if each can be
/// paid in its turn, and only then.
#[test]
fn req_cast_001_many_symbols_after_a_tap() {
    let five = [untap(), tap(), untap(), tap(), untap()];
    let with = |first: Value| json!([&[first][..], &five].concat());
    for cost in shapes(with(tap_objects(artifacts()))) {
        let (mut g, id) = artifact_source(&cost, false, false);
        g.pay(id);
        assert_eq!(g.log.len(), 6, "{cost}");
        assert!(!g.tapped(id));
    }
    for cost in shapes(with(tap_objects(creatures()))) {
        let (mut g, id) = artifact_source(&cost, false, false);
        g.spawn(SMALL);
        assert!(!g.offered(id, "go"), "{cost}");
        g.set_tapped(id, true);
        g.pay(id);
    }
}

/// REQ-CAST-001, CR 107.6, 601.2g: "{1}, {Q}" with an untapped source: its own mana ability taps
/// it. Mana from elsewhere leaves it untapped, so payment isn't automatic until it is tapped too.
#[test]
fn req_cast_001_a_source_tapped_for_mana_pays_its_untap_symbol() {
    let mana_cost = json!({"cost":"PAY_MANA","mana":"{1}"});
    let auto = |g: &Game| match g.request().payload {
        ChoicePayload::PayManaAndCosts { auto_pay, .. } => auto_pay,
        other => panic!("not the payment: {other:?}"),
    };
    let make = |source: ObjectId| R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities: vec![(source, "m".to_owned())],
    };
    for symbol in [untap(), composite(json!([untap()]))] {
        let cost = json!([mana_cost, symbol]);
        let (g, id) = artifact_source(&cost, false, false);
        assert!(!g.offered(id, "go"));
        for font_first in [false, true] {
            let (mut g, id) = artifact_source(&cost, false, true);
            let font = font_first.then(|| g.spawn(FONT));
            g.begin(id);
            assert!(!auto(&g));
            if let Some(font) = font {
                g.answer(make(font));
                assert!(!auto(&g), "the {{1}} is there, but {{Q}} can't be paid");
            }
            g.answer(make(id));
            assert!(auto(&g));
            g.settle();
            assert_eq!((g.life(), g.tapped(id)), (21, false));
        }
        // The mana was there before.
        let (mut g, id) = artifact_source(&cost, false, true);
        let font = g.spawn(FONT);
        g.answer(R::Activate {
            object: font,
            ability_id: "m".into(),
        });
        g.begin(id);
        assert!(!auto(&g));
        g.answer(make(id));
        g.settle();
        assert_eq!((g.life(), g.tapped(id)), (21, false));
    }
}

/// REQ-CAST-001, CR 601.2g, 601.2h: making the mana can put a card where an item looks for it.
#[test]
fn req_cast_001_a_mana_source_can_pay_another_item() {
    const SPRING: &str = "test.spring";
    let me = json!({"ref":"SELF"});
    let cards = json!({"zones":["GRAVEYARD"],"pred":"IS_CARD_OR_TOKEN"});
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":cards,
        "count":lit(1)});
    let mana_cost = json!({"cost":"PAY_MANA","mana":"{1}"});
    let cost = json!([mana_cost, exile]);
    let mut mana = mana_ability();
    mana["cost"] = json!([sacrifice(me)]);
    for with_mana in [true, false] {
        let mut g = Game::new(vec![
            card(PROBE, &["Enchantment"], &[], json!([go(&cost)])),
            card(SPRING, &["Enchantment"], &[], json!([mana])),
        ]);
        let id = g.spawn(PROBE);
        if with_mana {
            g.spawn(SPRING);
        }
        assert_eq!(g.offered(id, "go"), with_mana);
    }
}

// ---------------------------------------------------------------------------------------------
// Payments while something resolves.

/// REQ-CAST-001, REQ-DSL-007, CR 118.12, 601.2h: a cost paid while an ability resolves asks and
/// pays in the same way. The source of "sacrifice a creature, a creature with power 3 or more and an
/// artifact, {T}" is tapped before it is the artifact.
#[test]
fn req_cast_001_a_cost_paid_on_resolution_looks_ahead() {
    let costs = json!([sacrifice(creatures()), sacrifice(strong())]);
    let with_source = json!([
        sacrifice(creatures()),
        composite(json!([sacrifice(strong()), sacrifice(artifacts()), tap()]))
    ]);
    for cost in [costs.clone(), json!([composite(costs)]), with_source] {
        let ability = json!({"kind":"ACTIVATED","abilityId":"go",
            "cost":[{"cost":"PAY_LIFE","amount":lit(1)}],
            "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
                "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(5)}]}]});
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let mut g = Game::new(vec![card(PROBE, &["Artifact"], &[], json!([ability]))]);
            let id = g.spawn(PROBE);
            for name in names {
                g.spawn(name);
            }
            g.begin(id);
            for _ in 0..12 {
                if g.at_main() {
                    break;
                }
                let r = g.request();
                g.answer(match r.payload {
                    ChoicePayload::PayManaAndCosts { .. } => R::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    },
                    _ => scripted_answer(&r),
                });
            }
            assert_eq!(g.life(), 19, "paid: {names:?} {cost}");
            assert!(g.board(SMALL).is_empty() && g.board(LARGE).is_empty());
        }
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 107.5, 118.3, 601.2h: "sacrifice this, {T}" in either order taps the
/// source before it leaves. A tapped source can't pay {T}, also not from the graveyard.
#[test]
fn req_cast_001_a_source_does_not_tap_in_the_graveyard() {
    let this = sacrifice(json!({"ref":"SELF"}));
    for cost in [json!([this, tap()]), json!([tap(), this])] {
        for tapped in [false, true] {
            let (mut g, id) = Game::probe(&cost);
            g.spawn(SMALL);
            g.set_tapped(id, tapped);
            assert_eq!(g.offered(id, "go"), !tapped, "{cost}");
            if !tapped {
                g.pay(id);
                assert_eq!(g.count("graveyards", PROBE), 1, "{cost}");
                assert_eq!(g.life(), 21, "{cost}");
            }
        }
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 118.12, 107.6, 601.2h: outside an activation each COMPOSITE has
/// symbols of its own. "{T}" as one and "sacrifice an artifact, {Q}" as another: the source, the
/// only artifact, is tapped for the first and untapped for the second before it is sacrificed.
#[test]
fn req_cast_001_composites_paid_on_resolution_have_their_own_symbols() {
    const FLAG: &str = "test.flag";
    let flag = permanents(json!([{"pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}}]));
    let weak = sacrifice(permanents(json!([creature(), power("LE", 2)])));
    let second = composite(json!([sacrifice(artifacts()), untap()]));
    // The last one needs an enchantment gone that makes creatures bigger.
    let leaving = composite(json!([tap(), sacrifice(flag)]));
    for (cost, names) in [
        (json!([composite(json!([tap()])), second]), vec![]),
        (
            json!([composite(json!([tap()])), second]),
            vec!["test.ward"],
        ),
        (json!([leaving, second, weak]), vec![FLAG, SMALL]),
        (json!([leaving, second, weak]), vec![SMALL, FLAG]),
    ] {
        let ability = json!({"kind":"ACTIVATED","abilityId":"go",
            "cost":[{"cost":"PAY_LIFE","amount":lit(1)}],
            "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
                "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(5)}]}]});
        // It never applies to an artifact, but a replacement effect may keep something.
        let ward = json!([{"kind":"REPLACEMENT","abilityId":"r",
            "match":{"event":"ZONE_CHANGE","affected":creatures()},
            "replaceWith":[{"op":"INSTEAD","instructions":gain()}]}]);
        let mut g = Game::new(vec![
            card(PROBE, &["Artifact"], &[], json!([ability])),
            card("test.ward", &["Enchantment"], &[], ward),
            boost(FLAG, &["Enchantment"]),
        ]);
        let id = g.spawn(PROBE);
        for name in &names {
            g.spawn(name);
        }
        g.begin(id);
        g.accept_payment();
        assert_eq!(g.life(), 19, "paid: {names:?} {cost}");
        assert!(g.board(PROBE).is_empty(), "{names:?} {cost}");
        let events: Vec<_> = g
            .log
            .iter()
            .filter(|e| e.1 == id.get())
            .map(|e| e.0)
            .collect();
        assert_eq!(events, ["tap", "untap", "move"], "{names:?} {cost}");
    }
}

/// REQ-CAST-001, CR 118.12, 107.6, 601.2h: "{Q}" twice, each in a COMPOSITE of its own, with "tap an
/// untapped artifact" between: the tapped source is untapped, tapped for that item and untapped
/// again, though other artifacts could be tapped too.
#[test]
fn req_cast_001_a_source_is_tapped_between_two_composites() {
    let cost = json!([
        composite(json!([sacrifice(creatures()), untap()])),
        tap_objects(artifacts()),
        sacrifice(strong()),
        composite(json!([untap()]))
    ]);
    let ability = json!({"kind":"ACTIVATED","abilityId":"go",
        "cost":[{"cost":"PAY_LIFE","amount":lit(1)}],
        "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
            "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(5)}]}]});
    for names in [[SMALL, LARGE], [LARGE, SMALL]] {
        let mut g = Game::new(vec![card(PROBE, &["Artifact"], &[], json!([ability]))]);
        for _ in 0..4 {
            g.spawn(OTHER);
        }
        for name in names {
            g.spawn(name);
        }
        let id = g.spawn(PROBE);
        g.set_tapped(id, true);
        g.begin(id);
        g.accept_payment();
        assert_eq!(g.life(), 19, "paid: {names:?}");
        let own: Vec<_> = g.log.iter().filter(|e| e.1 == id.get()).collect();
        assert_eq!(
            own.iter().map(|e| e.0).collect::<Vec<_>>(),
            ["untap", "tap", "untap"]
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Property: an independent brute force knows what can be paid.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Own,
    Tap,
    Move,
}

/// One item of a random cost: what it does to how many objects that fit `fits`.
#[derive(Clone, Copy, Debug)]
struct Pay {
    act: Act,
    fits: usize,
    count: usize,
}

const FITS: [fn(&str) -> bool; 4] = [
    |name| [SMALL, LARGE, GEAR, FRAME, PROBE].contains(&name),
    |name| [OTHER, FOOD, GEAR, FRAME, PROBE].contains(&name),
    |name| [LARGE, FRAME].contains(&name),
    |name| [GEAR, FRAME, PROBE].contains(&name),
];

fn selector(fits: usize) -> Value {
    match fits {
        0 => creatures(),
        1 => artifacts(),
        2 => strong(),
        _ => permanents(json!([artifact(), creature()])),
    }
}

/// A permanent: its id, its name, and whether it is gone and tapped.
type Piece = (ObjectId, &'static str, bool, bool);

/// What a payment can pick for `pay`, in the order the question lists it. `due`: the own {T} is
/// unpaid. `symbol`: the cost has one.
fn eligible(board: &[Piece], pay: Pay, due: bool, symbol: bool) -> Vec<usize> {
    let mut all: Vec<usize> = (0..board.len())
        .filter(|&i| {
            let (_, name, gone, tapped) = board[i];
            let source_ok = name != PROBE || !due || pay.act == Act::Move && !tapped;
            !gone && FITS[pay.fits](name) && source_ok && !(pay.act == Act::Tap && tapped)
        })
        .collect();
    if symbol && pay.act == Act::Move {
        all.sort_by_key(|&i| (board[i].1 == PROBE, i));
    }
    all
}

fn act(board: &mut [Piece], pay: Pay, picked: &[usize], due: &mut bool) {
    for &i in picked {
        if pay.act == Act::Move {
            board[i].2 = true;
            *due &= board[i].1 != PROBE;
        } else {
            board[i].3 = true;
        }
    }
}

fn subsets(all: &[usize], n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![vec![]];
    }
    let mut out = Vec::new();
    for (at, &first) in all.iter().enumerate() {
        for mut rest in subsets(&all[at + 1..], n - 1) {
            rest.insert(0, first);
            out.push(rest);
        }
    }
    out
}

/// The first assignment that pays `items`, by trying all.
fn brute(board: &[Piece], items: &[Pay], due: bool, symbol: bool) -> Option<Vec<Vec<usize>>> {
    let Some((&pay, rest)) = items.split_first() else {
        return Some(vec![]);
    };
    if pay.act == Act::Own {
        let mut board = board.to_vec();
        if due {
            let source = board.iter_mut().find(|p| p.1 == PROBE).unwrap();
            if source.2 || source.3 {
                return None;
            }
            source.3 = true;
        }
        let mut found = brute(&board, rest, false, symbol)?;
        found.insert(0, vec![]);
        return Some(found);
    }
    for picked in subsets(&eligible(board, pay, due, symbol), pay.count) {
        let (mut next, mut due) = (board.to_vec(), due);
        act(&mut next, pay, &picked, &mut due);
        if let Some(mut found) = brute(&next, rest, due, symbol) {
            found.insert(0, picked);
            return Some(found);
        }
    }
    None
}

/// REQ-CAST-001, REQ-API-002, REQ-DSL-007, REQ-CORE-006, CR 601.2h, 118.3: for random costs and
/// boards an ability is offered exactly if some assignment pays it. Every question lists exactly the
/// objects of such assignments, its default is the first, and a random answer is paid or reversed
/// as the brute force says.
#[test]
fn req_cast_001_offers_and_questions_match_a_brute_force() {
    let mut rng = Rng::new(448);
    let (mut offers, mut questions, mut reversed, mut shorter) = (0, 0, 0, 0);
    for round in 0..260 {
        let mut items: Vec<Pay> = (0..2 + rng.below(3))
            .map(|_| Pay {
                act: if rng.below(3) == 0 {
                    Act::Tap
                } else {
                    Act::Move
                },
                fits: usize::try_from(rng.below(4)).unwrap(),
                count: 1 + usize::from(rng.below(4) == 0),
            })
            .collect();
        let symbol = rng.flip();
        if symbol {
            let at = usize::try_from(rng.below(items.len() as u64 + 1)).unwrap();
            let own = Pay {
                act: Act::Own,
                fits: 0,
                count: 0,
            };
            items.insert(at, own);
        }
        let node = |rng: &mut Rng, pay: &Pay| {
            let n = i64::try_from(pay.count).unwrap();
            match pay.act {
                Act::Own => tap(),
                Act::Tap => json!({"cost":"TAP_OBJECTS","selector":selector(pay.fits),
                    "count":lit(n)}),
                Act::Move if rng.flip() => exile_n(selector(pay.fits), n),
                Act::Move => sacrifice_n(selector(pay.fits), n),
            }
        };
        let nodes: Vec<Value> = items.iter().map(|pay| node(&mut rng, pay)).collect();
        // Any part of the cost can be a COMPOSITE.
        let from = usize::try_from(rng.below(nodes.len() as u64)).unwrap();
        let cost = match rng.below(3) {
            0 => json!(nodes),
            _ => json!([&nodes[..from], &[composite(json!(nodes[from..]))]].concat()),
        };
        let types = ["Artifact", "Creature"];
        let source = card(PROBE, &types, &[], json!([go(&cost), haste()]));
        let mut g = Game::new(vec![source]);
        let n = 2 + rng.below(4);
        let place = rng.below(n);
        let mut board: Vec<Piece> = Vec::new();
        for i in 0..n {
            let any = [SMALL, LARGE, OTHER, GEAR, FRAME];
            let name = match i == place {
                true => PROBE,
                false => any[usize::try_from(rng.below(5)).unwrap()],
            };
            let id = g.spawn(name);
            let tapped = rng.below(5) == 0;
            g.set_tapped(id, tapped);
            board.push((id, name, false, tapped));
        }
        let id = board[usize::try_from(place).unwrap()].0;
        let context = format!("round {round}: {cost} {board:?}");
        let payable = brute(&board, &items, symbol, symbol).is_some();
        assert_eq!(g.offered(id, "go"), payable, "{context}");
        if !payable {
            continue;
        }
        offers += 1;
        let before = g.board_state();
        let mut request = g.begin(id);
        let mut due = symbol;
        let mut fails = false;
        for (at, &pay) in items.iter().enumerate() {
            let rest = &items[at..];
            if pay.act == Act::Own {
                if due {
                    board.iter_mut().find(|p| p.1 == PROBE).unwrap().3 = true;
                }
                due = false;
                continue;
            }
            let Some(first) = brute(&board, rest, due, symbol) else {
                fails = true;
                break;
            };
            let all = eligible(&board, pay, due, symbol);
            let good: Vec<Vec<usize>> = subsets(&all, pay.count)
                .into_iter()
                .filter(|picked| {
                    let (mut next, mut due) = (board.clone(), due);
                    act(&mut next, pay, picked, &mut due);
                    brute(&next, &rest[1..], due, symbol).is_some()
                })
                .collect();
            let listed: Vec<usize> = all
                .iter()
                .copied()
                .filter(|i| good.iter().any(|picked| picked.contains(i)))
                .collect();
            shorter += u32::from(listed.len() < all.len());
            let ids = |at: &[usize]| at.iter().map(|&i| board[i].0).collect::<Vec<_>>();
            let picked = if listed.len() == pay.count {
                listed
            } else {
                questions += 1;
                assert_eq!(candidates(&request), ids(&listed), "{at} {context}");
                assert_eq!(
                    request.default_on_timeout,
                    pick(&ids(&first[0])),
                    "{at} {context}"
                );
                let of = subsets(&listed, pay.count);
                let picked = of[usize::try_from(rng.below(of.len() as u64)).unwrap()].clone();
                g.answer(pick(&ids(&picked)));
                g.order_cards();
                request = g.request();
                picked
            };
            act(&mut board, pay, &picked, &mut due);
        }
        if fails {
            reversed += 1;
            assert!(g.at_main(), "{context}: {:?}", g.request());
            assert_eq!(g.board_state(), before, "{context}");
        } else {
            g.settle();
        }
        assert_eq!(g.life(), 20 + i64::from(!fails), "{context}");
    }
    let seen = format!("{offers} offers, {questions} questions, {reversed} reversed, {shorter}");
    assert!(offers > 60 && questions > 40 && shorter > 20, "{seen}");
}
