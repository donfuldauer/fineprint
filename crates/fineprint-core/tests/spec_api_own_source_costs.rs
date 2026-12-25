// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A source that is sacrificed, returned or exiled for the cost that also has its own {T} or {Q}
//! (issue #385; REQ-CAST-001, REQ-DSL-007, REQ-API-002; CR 601.2h, 602.2b, 605.3, 107.5, 107.6,
//! 118.3, 118.11), driven through the public match API. Synthetic cards only.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
use fineprint_core::events::GameEvent;
use fineprint_core::sandbox::{PermanentMutation, SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const PROBE: &str = "test.probe";
const OTHER: &str = "test.other";
const FONT: &str = "test.font";
const REST: &str = "test.rest";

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
fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
/// "go": gain 1 life for `cost`.
fn go(cost: &Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"go","cost":cost,
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]})
}
fn mana_ability(id: &str, cost: &Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":cost,
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":"{C}"}}]})
}
/// An artifact Food with "go".
fn probe(cost: &Value) -> CardDefinitionDSL {
    card(PROBE, &["Artifact"], &["Food"], json!([go(cost)]))
}
/// Another artifact, an enchantment that taps for {C}, and an enchantment that is neither.
fn others() -> Vec<CardDefinitionDSL> {
    vec![
        card(OTHER, &["Artifact"], &[], json!([])),
        card(
            FONT,
            &["Enchantment"],
            &[],
            json!([mana_ability("m", &json!([tap()]))]),
        ),
        card(REST, &["Enchantment"], &[], json!([])),
    ]
}

fn artifacts() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}})
}
fn with_status(status: &str) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"pred":status}]})
}
fn tap() -> Value {
    json!({"cost":"TAP_SOURCE"})
}
fn untap() -> Value {
    json!({"cost":"UNTAP_SOURCE"})
}
fn sacrifice_of(selector: Value, count: i64) -> Value {
    json!({"cost":"SACRIFICE","selector":selector,"count":lit(count)})
}
fn sacrifice() -> Value {
    sacrifice_of(artifacts(), 1)
}
fn sacrifice_self() -> Value {
    sacrifice_of(json!({"ref":"SELF"}), 1)
}
fn tap_artifact() -> Value {
    json!({"cost":"TAP_OBJECTS","selector":artifacts(),"count":lit(1)})
}
fn waterbend() -> Value {
    json!({"cost":"WATERBEND","mana":"{1}"})
}
fn pay_mana() -> Value {
    json!({"cost":"PAY_MANA","mana":"{1}"})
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
    /// The probe with `cost`, in play and untapped.
    fn probe(cost: &Value) -> (Game, ObjectId) {
        let mut g = Game::new(vec![probe(cost)]);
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
    /// What an undone activation must leave as it was.
    fn board_state(&self) -> (Value, Value) {
        let view = self.view();
        (view["zones"].clone(), view["players"].clone())
    }

    /// The whole view of P1 with its state hash. Only the two numbers that count questions and
    /// answers are left out: an undone activation still asked them.
    fn whole_view(&self) -> Value {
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
        for _ in 0..40 {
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
    /// Activates "go" with default answers: it is paid and resolves.
    fn pay(&mut self, id: ObjectId) {
        let life = self.life();
        self.begin(id);
        self.settle();
        assert_eq!(self.life(), life + 1, "paid and resolved");
    }
    /// The events of `id` since the activation.
    fn events_of(&self, id: ObjectId) -> Vec<&'static str> {
        let own = self.log.iter().filter(|e| e.1 == id.get());
        own.map(|e| e.0).collect()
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

/// Whether a lone, untapped (or tapped) probe with `cost` is offered.
fn offered_alone(cost: &Value, tapped: bool) -> bool {
    let (mut g, id) = Game::probe(cost);
    g.set_tapped(id, tapped);
    g.offered(id, "go")
}

// ---------------------------------------------------------------------------------------------
// The source alone.

/// Every cost that moves a permanent, with the zone the source goes to.
fn moves() -> Vec<(Value, &'static str)> {
    let exile = |zone: &str, selector: Value| json!({"cost":"EXILE_FROM_ZONE","zone":zone,"selector":selector,"count":lit(1)});
    let mut either = artifacts();
    either["zones"] = json!(["BATTLEFIELD", "GRAVEYARD"]);
    vec![
        (sacrifice(), "graveyards"),
        (sacrifice_self(), "graveyards"),
        (
            json!({"cost":"RETURN_TO_HAND","selector":artifacts()}),
            "hands",
        ),
        (exile("BATTLEFIELD", artifacts()), "exile"),
        (exile("GRAVEYARD", either), "exile"),
        (
            json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":artifacts(),
                "minTotalMV":lit(2)}),
            "exile",
        ),
        (json!({"cost":"FORAGE"}), "graveyards"),
    ]
}

/// REQ-CAST-001, REQ-DSL-007, REQ-API-002, CR 601.2h, 602.2b, 107.5, 107.6, 118.3: a source that
/// is the only object to move is offered and paid with its own {T} or {Q}, which happens
/// immediately before it moves, wherever the items are nested. One that is already tapped (or
/// untapped for {Q}) is not offered.
#[test]
fn req_cast_001_the_only_source_pays_its_symbol_and_moves() {
    for (moving, zone) in moves() {
        for (symbol, event) in [(tap(), "tap"), (untap(), "untap")] {
            for cost in [
                json!([moving, symbol]),
                json!([symbol, moving]),
                json!([composite(json!([moving, symbol]))]),
                json!([composite(json!([
                    composite(json!([moving])),
                    composite(json!([symbol]))
                ]))]),
                json!([moving, composite(json!([symbol]))]),
                json!([composite(json!([moving])), symbol]),
            ] {
                let (mut g, id) = Game::probe(&cost);
                g.spawn(REST);
                g.set_tapped(id, event == "tap");
                assert!(!g.offered(id, "go"), "{cost}");
                g.set_tapped(id, event == "untap");
                g.pay(id);
                assert_eq!(
                    g.log[..2],
                    [(event, id.get()), ("move", id.get())],
                    "{cost}"
                );
                assert_eq!(g.events_of(id), [event, "move"], "{cost}");
                assert!(g.board(PROBE).is_empty(), "{cost}");
                let there = match zone {
                    "exile" => g.exiled(PROBE),
                    _ => g.count(zone, PROBE),
                };
                assert_eq!(there, 1, "{cost}");
            }
        }
    }
}

/// REQ-CAST-001, CR 302.6, 602.5a: a creature that came under its controller's control this turn
/// can't pay {T}, so it can't be sacrificed for the same cost either. Haste or no creature: it can.
#[test]
fn req_cast_001_a_summoning_sick_source_is_not_offered() {
    let haste = json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"});
    for cost in [
        json!([sacrifice(), tap()]),
        json!([composite(json!([sacrifice(), tap()]))]),
    ] {
        for (types, abilities, offered) in [
            (vec!["Artifact", "Creature"], json!([go(&cost)]), false),
            (
                vec!["Artifact", "Creature"],
                json!([go(&cost), haste]),
                true,
            ),
            (vec!["Artifact"], json!([go(&cost)]), true),
        ] {
            let mut g = Game::new(vec![card(PROBE, &types, &[], abilities)]);
            let id = g.spawn(PROBE);
            assert_eq!(g.offered(id, "go"), offered, "{types:?} {cost}");
            if offered {
                g.pay(id);
                assert_eq!(g.count("graveyards", PROBE), 1);
            }
        }
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 107.5, 107.6: whether the source fits is decided once its
/// symbols are paid, all of them, and each listed one once.
#[test]
fn req_dsl_007_the_source_is_judged_with_its_symbols_paid() {
    let untapped = || sacrifice_of(with_status("UNTAPPED"), 1);
    let tapped = || sacrifice_of(with_status("TAPPED"), 1);
    let mv = |status: &str| {
        json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":with_status(status),
            "minTotalMV":lit(1)})
    };
    for (cost, starts_tapped, events) in [
        (json!([untapped(), tap()]), false, None),
        (json!([tapped(), tap()]), false, Some(vec!["tap", "move"])),
        (json!([mv("UNTAPPED"), tap()]), false, None),
        (
            json!([mv("TAPPED"), tap()]),
            false,
            Some(vec!["tap", "move"]),
        ),
        (json!([tapped(), untap()]), true, None),
        (
            json!([untapped(), untap()]),
            true,
            Some(vec!["untap", "move"]),
        ),
        (
            json!([sacrifice(), tap(), untap()]),
            false,
            Some(vec!["tap", "untap", "move"]),
        ),
        (
            json!([untapped(), tap(), untap()]),
            false,
            Some(vec!["tap", "untap", "move"]),
        ),
        (
            json!([{"cost":"FORAGE"}, tap(), untap()]),
            false,
            Some(vec!["tap", "untap", "move"]),
        ),
        (
            json!([sacrifice(), untap(), tap()]),
            true,
            Some(vec!["untap", "tap", "move"]),
        ),
        (json!([sacrifice(), tap(), untap()]), true, None),
        (json!([sacrifice(), tap(), tap()]), false, None),
    ] {
        for cost in [cost.clone(), json!([composite(cost)])] {
            let (mut g, id) = Game::probe(&cost);
            g.set_tapped(id, starts_tapped);
            assert_eq!(g.offered(id, "go"), events.is_some(), "{cost}");
            if let Some(events) = &events {
                g.pay(id);
                assert_eq!(&g.events_of(id), events, "{cost}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// With other objects.

/// REQ-CAST-001, REQ-API-002, CR 601.2h: the question lists the source last, whichever is older;
/// the default answer and a timeout keep the source, and choosing it works too.
#[test]
fn req_api_002_the_source_is_the_last_candidate() {
    let direct = json!([sacrifice(), tap()]);
    for cost in [direct.clone(), json!([composite(direct)])] {
        for source_first in [true, false] {
            for choose_source in [Some(true), Some(false), None] {
                let mut g = Game::new(vec![probe(&cost)]);
                let mut ids = [ObjectId::new(0); 2];
                for i in if source_first { [0, 1] } else { [1, 0] } {
                    ids[i] = g.spawn([PROBE, OTHER][i]);
                }
                let [id, other] = ids;
                let r = g.begin(id);
                assert_eq!(candidates(&r), [other, id], "{cost}");
                assert_eq!(r.default_on_timeout, pick(&[other]));
                match choose_source {
                    Some(source) => g.answer(pick(&[if source { id } else { other }])),
                    None => {
                        g.e.submit_timeout(g.s, P1).expect("timeout");
                    }
                }
                g.settle();
                assert_eq!(g.life(), 21);
                if choose_source == Some(true) {
                    assert_eq!(g.log[..2], [("tap", id.get()), ("move", id.get())]);
                    assert_eq!(g.board(OTHER), [other]);
                    assert!(!g.tapped(other));
                } else {
                    assert_eq!(g.board(PROBE), [id]);
                    assert!(g.tapped(id), "its {{T}} is paid");
                }
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: the order a selector asks for changes neither the list,
/// ascending with the source last, nor the default, the lowest id.
#[test]
fn req_api_002_candidates_ignore_the_order_of_the_selector() {
    let mut selector = artifacts();
    selector["ordering"] = json!({"by":"MANA_VALUE","direction":"DESC"});
    let direct = json!([sacrifice_of(selector, 1), tap()]);
    for cost in [direct.clone(), json!([composite(direct)])] {
        let mut large = card("test.large", &["Artifact"], &[], json!([]));
        large.faces[0].mana_cost = Some(ManaCostDSL::parse("{5}").unwrap());
        let mut g = Game::new(vec![probe(&cost), large.seal().unwrap()]);
        let id = g.spawn(PROBE);
        let (low, high) = (g.spawn(OTHER), g.spawn("test.large"));
        let r = g.begin(id);
        assert_eq!(candidates(&r), [low, high, id], "{cost}");
        assert_eq!(r.default_on_timeout, pick(&[low]));
        g.settle();
        assert_eq!(g.board("test.large"), [high]);
        assert!(g.board(OTHER).is_empty() && g.tapped(id));
    }
}

/// REQ-CAST-001, CR 601.2h, 118.3: a pick of everything, and two picks of which the second takes
/// the source. With too few objects the ability is not offered.
#[test]
fn req_cast_001_the_source_is_picked_when_nothing_else_suffices() {
    for cost in [
        json!([sacrifice_of(artifacts(), 2), tap()]),
        json!([sacrifice(), sacrifice(), tap()]),
        json!([sacrifice(), composite(json!([sacrifice(), tap()]))]),
    ] {
        assert!(!offered_alone(&cost, false), "{cost}");
        let (mut g, id) = Game::probe(&cost);
        let other = g.spawn(OTHER);
        let next = g.begin(id);
        if cost[0]["count"] == lit(2) {
            assert!(
                !matches!(next.payload, ChoicePayload::SelectObjectsFromZone { .. }),
                "no question: {next:?}"
            );
        }
        g.settle();
        assert_eq!(g.life(), 21, "{cost}");
        assert!(g.board(OTHER).is_empty() && g.board(PROBE).is_empty());
        assert_eq!(g.events_of(id), ["tap", "move"], "{cost}");
        assert_eq!(g.events_of(other), ["move"], "{cost}");
    }
}

/// REQ-CAST-001, CR 601.2h: once {T} is paid as listed, the source still comes last (#448).
/// "{T}, sacrifice a creature, sacrifice an artifact" with a creature as the source and one
/// artifact creature is payable all the same, because the picks look ahead.
#[test]
fn req_cast_001_a_source_whose_symbol_is_paid_comes_last() {
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let haste = json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"});
    let game = |cost: &Value| {
        let mut g = Game::new(vec![
            card(PROBE, &["Creature"], &[], json!([go(cost), haste])),
            card("test.both", &["Artifact", "Creature"], &[], json!([])),
        ]);
        let id = g.spawn(PROBE);
        let both = g.spawn("test.both");
        (g, id, both)
    };
    let cost = json!([tap(), sacrifice_of(creatures.clone(), 1), sacrifice()]);
    let (mut g, id, both) = game(&cost);
    g.pay(id);
    assert!(g.board(PROBE).is_empty() && g.board("test.both").is_empty());
    assert_eq!(g.log[1..3], [("move", id.get()), ("move", both.get())]);
    let cost = json!([tap(), sacrifice_of(creatures, 1)]);
    let (mut g, id, both) = game(&cost);
    let r = g.begin(id);
    assert_eq!(candidates(&r), [both, id]);
    assert_eq!(r.default_on_timeout, pick(&[both]));
    g.settle();
    assert_eq!((g.life(), g.board(PROBE)), (21, vec![id]));
}

/// The first `n` of {T}, {Q}, {T}, {Q}, ...
fn symbols(n: usize) -> Vec<Value> {
    [tap(), untap()].into_iter().cycle().take(n).collect()
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: a cost with up to four {T} and {Q} lets its source pay
/// them early and move. One with more is offered, asked about and paid as if they could only be
/// paid in their turn, which needs another object to move. At top level it is not offered if it
/// has both, because one of them can't be paid now.
#[test]
fn req_cast_001_more_than_four_symbols_are_not_paid_early() {
    for n in 2..=6 {
        let within = n <= 4;
        let direct = json!([vec![sacrifice()], symbols(n)].concat());
        let nested = json!([composite(direct.clone())]);
        let events: Vec<_> = ["tap", "untap"].into_iter().cycle().take(n).collect();
        for cost in [&direct, &nested] {
            assert_eq!(offered_alone(cost, false), within, "{n}");
            let (mut g, id) = Game::probe(cost);
            let one = g.spawn(OTHER);
            if !within && cost == &direct {
                assert!(!g.offered(id, "go"), "{n}");
                continue;
            }
            if within {
                assert_eq!(candidates(&g.begin(id)), [one, id], "{n}");
                g.answer(pick(&[id]));
                g.settle();
                assert_eq!(g.events_of(id), [&events[..], &["move"]].concat(), "{n}");
            } else {
                g.pay(id);
                assert_eq!(g.events_of(one), ["move"], "{n}");
                assert_eq!(g.events_of(id), events, "{n}");
            }
            // Two others: a question on both sides of the limit, with the same default.
            let (mut g, id) = Game::probe(cost);
            let (one, two) = (g.spawn(OTHER), g.spawn(OTHER));
            let r = g.begin(id);
            let mut listed = vec![one, two];
            if within {
                listed.push(id);
            }
            assert_eq!(candidates(&r), listed, "{n}");
            assert_eq!(r.default_on_timeout, pick(&[one]));
            g.settle();
            assert_eq!(g.life(), 21);
            assert_eq!(g.events_of(id), events, "{n}");
        }
        // An exile that names another zone, but can take permanents too, is no different.
        let mut either = artifacts();
        either["zones"] = json!(["BATTLEFIELD", "GRAVEYARD"]);
        let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":either,
            "count":lit(1)});
        let cost = json!([composite(json!([vec![exile], symbols(n)].concat()))]);
        assert_eq!(offered_alone(&cost, false), within, "{n}");
        let (mut g, id) = Game::probe(&cost);
        g.spawn(OTHER);
        g.pay(id);
        assert_eq!(g.exiled(OTHER), 1, "{n}");
        assert_eq!(g.events_of(id), events, "{n}");
        // The symbols first: the source moves after them.
        let cost = json!([composite(json!([symbols(n), vec![sacrifice()]].concat()))]);
        let (mut g, id) = Game::probe(&cost);
        g.pay(id);
        assert_eq!(g.events_of(id), [&events[..], &["move"]].concat(), "{n}");
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: once "{T}, {Q}" is paid the source comes last too, so a
/// later part of the cost that needs it still finds it. Such costs were always on offer. If the
/// source would be missing later, nobody is asked about it (#448).
#[test]
fn req_cast_001_a_source_untapped_again_is_kept_for_later_parts() {
    let foods = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Food"}});
    let counter = json!({"cost":"REMOVE_COUNTERS","from":foods,"kind":"charge","amount":lit(1)});
    let untapped_food = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_SUBTYPE","value":{"name":"Food"}},{"pred":"UNTAPPED"}]});
    let untapped = json!({"cost":"REMOVE_COUNTERS","from":untapped_food,"kind":"charge",
        "amount":lit(1)});
    for n in [2, 4, 6] {
        for (using, later) in [(sacrifice(), &counter), (tap_artifact(), &untapped)] {
            let items = [symbols(n), vec![using, later.clone()]].concat();
            let cost = json!([composite(json!(items))]);
            let (mut g, id) = Game::probe(&cost);
            let other = g.spawn(OTHER);
            let kind = "charge".to_owned();
            g.mutate(id, PermanentMutation::SetCounter { kind, amount: 1 });
            g.pay(id);
            assert_eq!(g.board(PROBE), [id], "{cost}");
            assert_eq!(g.events_of(other).len(), 1, "{cost}");
        }
    }
    // Without such a part the source is the last candidate, also for an exile that names another
    // zone.
    let mut either = artifacts();
    either["zones"] = json!(["BATTLEFIELD", "GRAVEYARD"]);
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":either,
        "count":lit(1)});
    let cost = json!([composite(json!([tap(), untap(), exile, sacrifice()]))]);
    let (mut g, id) = Game::probe(&cost);
    let other = g.spawn(OTHER);
    assert_eq!(candidates(&g.begin(id)), [other, id]);
    g.settle();
    assert_eq!(g.life(), 21);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 701.26a, 701.67a: a cost that taps a permanent or pays
/// waterbend never uses up the source that can still pay its own {T}, also next to a sacrifice. One
/// other artifact is enough for both: if the sacrifice comes first it takes the source (#448).
#[test]
fn req_cast_001_the_source_never_pays_a_tap_pick() {
    for tapping in [tap_artifact(), waterbend()] {
        for cost in [
            json!([tapping, tap()]),
            json!([sacrifice(), tapping, tap()]),
            json!([tapping, sacrifice(), tap()]),
            json!([composite(json!([sacrifice(), tapping, tap()]))]),
        ] {
            assert!(!offered_alone(&cost, false), "{cost}");
            // Listed first, the sacrifice takes the source if the tap needs the only other one.
            let sacrifice_first = cost.to_string().find("SACRIFICE")
                < cost.to_string().find(tapping["cost"].as_str().unwrap())
                && cost.to_string().contains("SACRIFICE");
            for n in 1..=2 {
                let (mut g, id) = Game::probe(&cost);
                for _ in 0..n {
                    g.spawn(OTHER);
                }
                g.pay(id);
                let events: &[&str] = match n == 1 && sacrifice_first {
                    true => &["tap", "move"],
                    false => &["tap"],
                };
                assert_eq!(g.events_of(id), events, "{cost}");
                assert_eq!(g.log.iter().filter(|e| e.0 == "tap").count(), 2, "{cost}");
            }
        }
    }
}

/// REQ-CAST-001, CR 601.2h, 107.6: a source that has to be tapped before it can pay {Q} may be
/// tapped for another part of the cost. That was offered before and stays on offer. At top level it
/// was not, and still isn't: the source has to be tapped when the ability is offered.
#[test]
fn req_cast_001_a_source_tapped_for_a_cost_pays_its_untap_symbol() {
    let costs = json!([tap_artifact(), untap()]);
    assert!(!offered_alone(&costs, false));
    let cost = json!([composite(costs)]);
    let (mut g, id) = Game::probe(&cost);
    g.pay(id);
    assert_eq!(g.events_of(id), ["tap", "untap"]);
    // Nor does a later {T} that could be paid now keep it back.
    let cost = json!([composite(json!([tap_artifact(), untap(), tap()]))]);
    let (mut g, id) = Game::probe(&cost);
    g.pay(id);
    assert_eq!(g.events_of(id), ["tap", "untap", "tap"]);
}

/// REQ-DSL-007, REQ-DSL-014, CR 702.184a: an ability still knows the one creature tapped for its
/// cost: a station ability puts as many counters as that creature has power.
#[test]
fn req_dsl_007_the_creature_tapped_for_a_cost_is_remembered() {
    let station = json!({"kind":"KEYWORD","abilityId":"s","keyword":"STATION"});
    let mut g = Game::new(vec![card(PROBE, &["Artifact"], &[], json!([station]))]);
    let id = g.spawn(PROBE);
    let crew = g.spawn(ID_GREEN_2_2);
    let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
        panic!("not priority")
    };
    let station = actions
        .into_iter()
        .find(|a| matches!(a, R::Activate { object, .. } if *object == id))
        .expect("offered");
    g.answer(station);
    g.settle();
    assert!(g.tapped(crew));
    let view = g.view();
    let board = view["zones"]["battlefield"].as_array().unwrap();
    let object = board.iter().find(|o| id_of(o) == id).unwrap();
    assert_eq!(object["counters"]["charge"], 2, "{object}");
}

/// REQ-CAST-001, CR 601.2g, 601.2h, 605.3: next to a mana cost the source's own mana ability can't
/// pay, because its {T} is needed; another source of mana can.
#[test]
fn req_cast_001_the_mana_comes_from_another_source() {
    let cost = json!([pay_mana(), sacrifice(), tap()]);
    let own = mana_ability("m", &json!([tap()]));
    let mut g = Game::new(vec![card(
        PROBE,
        &["Artifact"],
        &[],
        json!([go(&cost), own]),
    )]);
    let id = g.spawn(PROBE);
    assert!(!g.offered(id, "go"), "its {{T}} pays only once");
    let font = g.spawn(FONT);
    let before = g.board_state();
    // Tapping the source for mana makes the cost unpayable: everything is reversed.
    g.begin(id);
    g.answer(R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities: vec![(id, "m".into())],
    });
    g.answer(R::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    });
    assert!(g.at_main());
    assert_eq!(g.board_state(), before);
    g.pay(id);
    assert!(g.tapped(font));
    assert_eq!(g.count("graveyards", PROBE), 1);
    assert_eq!(g.events_of(id), ["tap", "move"]);
}

// ---------------------------------------------------------------------------------------------
// Mana abilities.

/// REQ-CAST-001, REQ-API-002, CR 605.3, 601.2h: "Sacrifice this, {T}: Add {C}" is offered with
/// priority and in the mana window, makes its mana once, and is not offered while tapped.
#[test]
fn req_cast_001_mana_ability_that_sacrifices_and_taps_its_source() {
    const ROCK: &str = "test.rock";
    let rock = card(
        ROCK,
        &["Artifact"],
        &[],
        json!([mana_ability("m", &json!([sacrifice_self(), tap()]))]),
    );
    let pool = |g: &Game| g.view()["players"][0]["manaPool"].to_string();
    let mut g = Game::new(vec![rock, probe(&json!([pay_mana()]))]);
    let id = g.spawn(ROCK);
    g.set_tapped(id, true);
    assert!(!g.offered(id, "m"));
    g.set_tapped(id, false);
    let empty = pool(&g);
    g.answer(R::Activate {
        object: id,
        ability_id: "m".into(),
    });
    assert_eq!(
        g.log[g.log.len() - 2..],
        [("tap", id.get()), ("move", id.get())]
    );
    assert_ne!(pool(&g), empty);
    assert_eq!(g.count("graveyards", ROCK), 1);
    // The pool pays for one ability, and nothing is left for a second.
    let source = g.spawn(PROBE);
    g.pay(source);
    assert_eq!(pool(&g), empty);
    assert!(!g.offered(source, "go"));
    // In the window.
    let id = g.spawn(ROCK);
    let r = g.begin(source);
    let ChoicePayload::PayManaAndCosts { mana_abilities, .. } = r.payload else {
        panic!("{r:?}")
    };
    assert_eq!(mana_abilities, [(id, "m".to_owned())]);
    g.answer(R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    g.settle();
    assert_eq!(g.life(), 22);
    assert_eq!(g.events_of(id), ["tap", "move"]);
    assert_eq!((g.count("graveyards", ROCK), pool(&g)), (2, empty));
}

/// REQ-CAST-001, CR 605.3, 601.2g: a mana ability of another permanent, paid inside an activation,
/// has its own {T}; the symbol of the source being activated stays unpaid.
#[test]
fn req_cast_001_a_mana_ability_leaves_the_outer_symbol_alone() {
    const ROCK: &str = "test.rock";
    let rock = card(
        ROCK,
        &["Artifact"],
        &[],
        json!([mana_ability("m", &json!([sacrifice_self(), tap()]))]),
    );
    let cost = json!([pay_mana(), sacrifice(), tap()]);
    let mut g = Game::new(vec![rock, probe(&cost)]);
    let id = g.spawn(PROBE);
    let rock = g.spawn(ROCK);
    g.begin(id);
    g.answer(R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities: vec![(rock, "m".into())],
    });
    g.settle();
    assert_eq!(g.life(), 21);
    assert_eq!(g.events_of(id), ["tap", "move"]);
}

// ---------------------------------------------------------------------------------------------
// Undo and bad answers.

/// REQ-CAST-001, CR 734.1: cancelling in the mana window, or a payment that fails after the early
/// {T}, restores everything, and the next activation works.
#[test]
fn req_cast_001_an_undone_payment_takes_the_early_tap_back() {
    // Two artifacts are sacrificed first and a Food last. The source and another one are the only
    // Foods: each can go first, but not both.
    let foods = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Food"}});
    let cost = json!([
        pay_mana(),
        sacrifice_of(artifacts(), 2),
        tap(),
        sacrifice_of(foods, 1)
    ]);
    const SECOND: &str = "test.second";
    let mut g = Game::new(vec![
        probe(&cost),
        card(SECOND, &["Artifact"], &["Food"], json!([])),
    ]);
    let id = g.spawn(PROBE);
    let other = g.spawn(OTHER);
    let second = g.spawn(SECOND);
    g.spawn(FONT);
    let before = g.whole_view();
    g.begin(id);
    g.answer(R::CancelAndRollback);
    assert!(g.at_main());
    assert_eq!(g.whole_view(), before);
    // Both Foods for the first pick: the {T} of the source is paid, then no Food is left.
    g.begin(id);
    let mut asked = false;
    for _ in 0..10 {
        let r = g.request();
        if matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. }) {
            assert_eq!(candidates(&r), [other, second, id]);
            g.answer(pick(&[second, id]));
            while matches!(g.request().payload, ChoicePayload::OrderCards { .. }) {
                g.answer(g.request().default_on_timeout);
            }
            asked = true;
            break;
        }
        let ChoicePayload::PayManaAndCosts {
            auto_pay,
            mana_abilities,
            ..
        } = r.payload
        else {
            panic!("{r:?}")
        };
        g.answer(R::PayCosts {
            auto_pay,
            methods: vec![],
            mana_abilities: if auto_pay { vec![] } else { mana_abilities },
        });
    }
    assert!(asked && g.at_main(), "reversed: {:?}", g.request());
    assert_eq!(g.whole_view(), before);
    assert!(!g.tapped(id));
    g.pay(id);
    assert!(g.board(OTHER).is_empty() && g.board(PROBE).is_empty());
}

/// REQ-API-002, REQ-CAST-001: an answer that is no candidate, names one twice or has the wrong
/// size is refused and changes nothing; the question stays open.
#[test]
fn req_api_002_bad_picks_change_nothing() {
    let (mut g, id) = Game::probe(&json!([sacrifice(), tap()]));
    let other = g.spawn(OTHER);
    let rest = g.spawn(REST);
    let r = g.begin(id);
    let before = bytes(&g.e, g.s);
    for bad in [
        vec![rest],
        vec![ObjectId::new(9_999)],
        vec![id, id],
        vec![id, other],
        vec![],
    ] {
        let answer = pick(&bad);
        assert!(
            respond(&mut g.e, g.s, P1, r.request_id, answer).is_err(),
            "{bad:?}"
        );
        assert_eq!(bytes(&g.e, g.s), before, "{bad:?}");
        assert_eq!(g.request(), r);
    }
    g.answer(pick(&[id]));
    g.settle();
    assert_eq!(g.life(), 21);
}

// ---------------------------------------------------------------------------------------------
// Replacement effects.

fn replaced(g: &mut Game, event: &str, affected: &Value, with: &Value) {
    g.sandbox(SandboxCommand::InjectReplacementEffect {
        node: json!({"kind":"REPLACEMENT","abilityId":"r","functionsIn":["BATTLEFIELD"],
            "match":{"event":event,"affected":affected,"filters":{}},"replaceWith":[with]}),
        controller: P1,
        source: None,
    });
}

/// REQ-DSL-007, REQ-EVENT-001, CR 118.11, 122.1d: an early {T} or {Q} that is replaced is paid all
/// the same, once, and the source moves.
#[test]
fn req_dsl_007_a_replaced_early_symbol_is_paid() {
    let skip = json!({"op":"SKIP"});
    for nested in [false, true] {
        let shape = |costs: Value| match nested {
            true => json!([composite(costs)]),
            false => costs,
        };
        let stun = json!({"kind":"ACTIVATED","abilityId":"stun","cost":[tap()],
            "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"stun","count":lit(1)}]});
        let cost = shape(json!([sacrifice(), untap()]));
        let mut g = Game::new(vec![card(
            PROBE,
            &["Artifact"],
            &[],
            json!([stun, go(&cost)]),
        )]);
        let id = g.spawn(PROBE);
        g.answer(R::Activate {
            object: id,
            ability_id: "stun".into(),
        });
        g.settle();
        g.pay(id);
        assert_eq!(g.events_of(id), ["move"], "the counter was removed instead");
        assert_eq!(g.count("graveyards", PROBE), 1);

        for moving in [sacrifice(), json!({"cost":"FORAGE"})] {
            let (mut g, id) = Game::probe(&shape(json!([moving, tap()])));
            replaced(&mut g, "TAPPED", &artifacts(), &skip);
            g.pay(id);
            assert_eq!(g.events_of(id), ["move"], "{moving}");
            assert_eq!(g.count("graveyards", PROBE), 1);
        }

        // The preview doesn't see that the source stays untapped. The payment does, and undoes it.
        let mv = json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD",
            "selector":with_status("TAPPED"),"minTotalMV":lit(1)});
        let back = json!({"cost":"RETURN_TO_HAND","selector":with_status("TAPPED")});
        for moving in [sacrifice_of(with_status("TAPPED"), 1), mv, back] {
            let (mut g, id) = Game::probe(&shape(json!([moving, tap()])));
            replaced(&mut g, "TAPPED", &artifacts(), &skip);
            let before = g.board_state();
            g.begin(id);
            assert!(g.at_main(), "{:?}", g.request());
            assert_eq!(g.board_state(), before, "{moving}");
            assert_eq!(g.life(), 20);
        }
    }
}

/// REQ-CAST-001, CR 601.2h: the limit counts all symbols of the cost. With five, the source isn't
/// a candidate after the first is paid either, although only four are left.
#[test]
fn req_cast_001_paid_symbols_count_for_the_limit() {
    let costs = json!([tap(), sacrifice(), tap(), tap(), tap(), tap()]);
    assert!(!offered_alone(&json!([composite(costs)]), false));
}

/// Pays a COMPOSITE of `costs`, next to one other artifact, while the first move of the source (a
/// Food) is skipped. Returns the match at the question for an artifact, the source and the other.
fn after_a_skipped_sacrifice(costs: Value) -> (Game, ObjectId, ObjectId) {
    let (mut g, id) = Game::probe(&json!([composite(costs)]));
    let other = g.spawn(OTHER);
    let foods = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Food"}});
    replaced(&mut g, "ZONE_CHANGE", &foods, &json!({"op":"SKIP"}));
    g.begin(id);
    (g, id, other)
}

/// REQ-CAST-001, REQ-EVENT-001, CR 601.2h, 118.11: a source that stays although it was sacrificed,
/// with its {T} and {Q} paid early, is ready for {T} again and comes last in the next pick.
#[test]
fn req_cast_001_a_source_that_stays_after_an_early_untap_comes_last() {
    let costs = json!([sacrifice_self(), tap(), untap(), sacrifice()]);
    let (mut g, id, other) = after_a_skipped_sacrifice(costs);
    let r = g.request();
    assert_eq!(candidates(&r), [other, id]);
    assert_eq!(r.default_on_timeout, pick(&[other]));
    g.settle();
    assert_eq!(g.life(), 21);
    assert_eq!(g.board(PROBE), [id]);
    assert!(g.board(OTHER).is_empty());
}

/// REQ-CAST-001, REQ-EVENT-001, CR 601.2h, 118.11: a source that stays although it was sacrificed
/// after its {T} was paid as listed comes last too (#448).
#[test]
fn req_cast_001_a_source_that_stays_after_its_tap_comes_last() {
    let costs = json!([tap(), sacrifice_self(), sacrifice()]);
    let (mut g, id, other) = after_a_skipped_sacrifice(costs);
    let r = g.request();
    assert_eq!(candidates(&r), [other, id]);
    assert_eq!(r.default_on_timeout, pick(&[other]));
    g.settle();
    assert_eq!(g.life(), 21);
    assert_eq!(g.board(PROBE), [id]);
    assert!(g.board(OTHER).is_empty());
}

/// REQ-DSL-007, REQ-EVENT-001, CR 118.11: the sacrifice after the early {T} is replaced too.
#[test]
fn req_dsl_007_the_move_after_an_early_tap_is_replaced() {
    let (mut g, id) = Game::probe(&json!([sacrifice(), tap()]));
    let exile = json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}});
    replaced(&mut g, "ZONE_CHANGE", &artifacts(), &exile);
    g.pay(id);
    assert_eq!(g.exiled(PROBE), 1);
    assert_eq!(g.events_of(id), ["tap", "move"]);
}

// ---------------------------------------------------------------------------------------------
// Payments while something resolves.

/// REQ-DSL-007, CR 118.12, 601.2h: a COMPOSITE paid while an ability resolves follows the same
/// rule: the source of the ability is tapped, then sacrificed.
#[test]
fn req_dsl_007_composite_paid_on_resolution() {
    let cost = composite(json!([sacrifice_self(), tap()]));
    let ability = json!({"kind":"ACTIVATED","abilityId":"go","cost":[{"cost":"PAY_LIFE","amount":lit(1)}],
        "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":[cost],
            "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(5)}]}]});
    let mut g = Game::new(vec![card(PROBE, &["Artifact"], &[], json!([ability]))]);
    let id = g.spawn(PROBE);
    g.begin(id);
    let mut asked = false;
    for _ in 0..10 {
        if g.at_main() {
            break;
        }
        let r = g.request();
        let window = matches!(r.payload, ChoicePayload::PayManaAndCosts { .. });
        asked |= window;
        g.answer(if window {
            R::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            }
        } else {
            scripted_answer(&r)
        });
    }
    assert!(asked);
    assert_eq!(g.events_of(id), ["tap", "move"]);
    assert_eq!((g.life(), g.count("graveyards", PROBE)), (19, 1), "paid");
}

// ---------------------------------------------------------------------------------------------
// Property.

fn random_item(rng: &mut Rng, depth: u32) -> Value {
    let moving = moves();
    match rng.below(if depth == 0 { 9 } else { 11 }) {
        0..=2 => tap(),
        3 => untap(),
        4 => [tap_artifact(), waterbend()][usize::from(rng.flip())].clone(),
        5 => sacrifice_of(
            with_status(["TAPPED", "UNTAPPED"][usize::from(rng.flip())]),
            1,
        ),
        6 => sacrifice_of(artifacts(), 2),
        7 | 8 => moving[usize::try_from(rng.below(moving.len() as u64)).unwrap()]
            .0
            .clone(),
        _ => composite(random_cost(rng, depth - 1)),
    }
}

fn random_cost(rng: &mut Rng, depth: u32) -> Value {
    let n = 1 + rng.below(3);
    json!((0..n).map(|_| random_item(rng, depth)).collect::<Vec<_>>())
}

/// REQ-CAST-001, REQ-DSL-007, REQ-API-002, CR 601.2h: whatever is offered is paid by the default
/// answers, and nothing panics or gets stuck, for random costs on small random boards.
#[test]
fn req_cast_001_every_offer_is_payable_by_default() {
    let mut rng = Rng::new(385);
    let mut offers = 0;
    for round in 0..250 {
        let cost = random_cost(&mut rng, 2);
        let mut g = Game::new(vec![probe(&cost)]);
        let n = rng.below(3);
        let place = rng.below(n + 1);
        let mut source = None;
        let mut board = String::new();
        for i in 0..=n {
            let name = if i == place { PROBE } else { OTHER };
            let id = g.spawn(name);
            let tapped = rng.below(4) == 0;
            g.set_tapped(id, tapped);
            board += &format!("{name}{}", if tapped { "(tapped) " } else { " " });
            if i == place {
                source = Some(id);
            }
        }
        let id = source.expect("placed");
        let offered = g.offered(id, "go");
        if offered {
            offers += 1;
            let before = g.life();
            g.begin(id);
            g.settle();
            assert_eq!(g.life(), before + 1, "round {round}: {board} {cost}");
        }
    }
    assert!(offers > 50, "only {offers} offers");
}
