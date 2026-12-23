// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a player may cast and activate in a live match (REQ-API-002, REQ-CAST-001).
//! Synthetic cards only.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceTarget, PendingChoiceRequest,
};
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);

fn card(id: &str, ty: &str, sub: &[&str], cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.subtypes = sub.iter().map(|s| (*s).into()).collect();
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = (ty != "Land").then(|| ManaCostDSL::parse(cost).unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

fn plain(id: &str, ty: &str) -> CardDefinitionDSL {
    card(id, ty, &[], "{0}", json!([]))
}

fn mana(id: &str, cost: Value, output: &str) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":cost,
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":output}}]})
}

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
    /// The rule each question other than priority cited.
    prompts: Vec<String>,
}

impl Game {
    /// P1's first main phase with exactly these cards in hand.
    fn new(cards: &[(CardDefinitionDSL, u32)]) -> Game {
        let n = cards.iter().map(|c| c.1).sum::<u32>();
        let mut c = cfg();
        c.format.deck.min_main = n;
        c.format.deck.max_copies = 20;
        c.format.deck.max_main = Some(20);
        c.format.starting_hand_size = n;
        let list: Vec<_> = cards
            .iter()
            .map(|c| (c.0.card_def_id.as_str(), c.1))
            .collect();
        c.decks = vec![deck(&list); 2];
        Game::with(c, cards.iter().map(|c| c.0.clone()).collect())
    }

    fn with(mut config: fineprint_core::api::MatchConfig, cards: Vec<CardDefinitionDSL>) -> Game {
        let mut e = RulesEngine::new();
        let r = e.register_card_definitions(cards);
        assert!(r.rejected.is_empty(), "{r:?}");
        config.starting_player = Some(P1);
        let s = start(&mut e, config, 7);
        let mut g = Game {
            e,
            s,
            prompts: vec![],
        };
        for _ in 0..40 {
            let r = g.request();
            if r.chooser == P1
                && matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && g.view()["turnInfo"].to_string().contains("PRECOMBAT_MAIN")
            {
                return g;
            }
            g.answer(scripted_answer(&r));
        }
        panic!("no main phase");
    }

    fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }

    fn request(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).unwrap()
    }

    fn answer(&mut self, a: R) {
        let r = self.request();
        respond(&mut self.e, self.s, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
    }

    /// Definition id of any visible object.
    fn name(&self, id: u64) -> String {
        fn walk(v: &Value, id: &str) -> Option<String> {
            match v {
                Value::Object(m) => {
                    if m.get("objectId").is_some_and(|o| o == id) {
                        return m.get("cardDefId")?.as_str().map(str::to_owned);
                    }
                    m.values().find_map(|v| walk(v, id))
                }
                Value::Array(a) => a.iter().find_map(|v| walk(v, id)),
                _ => None,
            }
        }
        walk(&self.view()["zones"], &format!("OBJ_{id}")).unwrap_or_default()
    }

    fn offers(&self) -> Vec<(String, R)> {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("not priority: {:?}", self.request())
        };
        actions
            .into_iter()
            .filter_map(|a| {
                let label = match &a {
                    R::InitiateCast {
                        object, cast_mode, ..
                    } => format!("cast {} {cast_mode}", self.name(object.get())),
                    R::PlayLand { object, .. } => format!("land {}", self.name(object.get())),
                    R::Activate { object, ability_id } => {
                        format!("act {} {ability_id}", self.name(object.get()))
                    }
                    _ => return None,
                };
                Some((label, a))
            })
            .collect()
    }

    fn offered(&self, label: &str) -> bool {
        self.offers().iter().any(|o| o.0 == label)
    }

    /// Takes an offered action, then resolves everything.
    fn act(&mut self, label: &str) {
        let Some((_, a)) = self.offers().into_iter().find(|o| o.0 == label) else {
            panic!("{label} not offered: {:?}", self.offers())
        };
        self.answer(a);
        self.settle(Some(0));
    }

    /// Answers until P1 has priority with an empty stack: yes to options, the first legal
    /// target, every mana ability until the pool pays and `alternative` where an alternative cost is offered.
    fn settle(&mut self, alternative: Option<u32>) {
        for _ in 0..40 {
            let r = self.request();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. }) {
                if r.chooser == P1 && self.view()["zones"]["stack"] == json!([]) {
                    return;
                }
            } else {
                self.prompts.push(r.reason.cr.clone());
            }
            let mut a = scripted_answer(&r);
            if r.validate(&R::Yes).is_ok() {
                a = R::Yes;
            }
            match &r.payload {
                ChoicePayload::ChooseTargets { slots, .. } => {
                    a = R::SelectTargets {
                        targets: slots
                            .iter()
                            .map(|s| {
                                s.legal
                                    .iter()
                                    .take(1)
                                    .copied()
                                    .collect::<Vec<ChoiceTarget>>()
                            })
                            .collect(),
                    };
                }
                ChoicePayload::PayManaAndCosts {
                    auto_pay,
                    mana_abilities,
                    ..
                } => {
                    a = R::PayCosts {
                        auto_pay: *auto_pay,
                        methods: vec![],
                        mana_abilities: if *auto_pay {
                            vec![]
                        } else {
                            mana_abilities.clone()
                        },
                    };
                }
                ChoicePayload::ChooseCostsAndX {
                    alternative_costs, ..
                } if !alternative_costs.is_empty() => {
                    if let R::ConfigureCosts { alternative: a, .. } = &mut a {
                        *a = alternative;
                    }
                }
                _ => {}
            }
            self.answer(a);
        }
        panic!("did not settle");
    }

    fn count(&self, zone: &str, name: &str) -> usize {
        let v = self.view();
        let z = &v["zones"][zone];
        let z = if z.is_object() { &z["PLAYER_1"] } else { z };
        z.as_array()
            .unwrap()
            .iter()
            .filter(|o| o["cardDefId"] == name)
            .count()
    }
}

/// P1 discards a madness spell that needs a creature to target, says yes to casting it and
/// answers the cost question with `alternative`.
fn madness(creature: bool, alternative: Option<u32>) -> Game {
    let spell = card(
        "test.mad",
        "Instant",
        &[],
        "{0}",
        json!([
            {"kind":"KEYWORD","abilityId":"mad","keyword":"MADNESS",
             "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}},
            {"kind":"SPELL","abilityId":"z",
             "targets":[{"slot":0,"min":1,"max":1,
                "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
             "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]),
    );
    let loot = card(
        "test.loot",
        "Sorcery",
        &[],
        "{0}",
        json!([{"kind":"SPELL","abilityId":"d","effect":[
            {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}]),
    );
    let mut cards = vec![(spell, 1), (loot, 1)];
    if creature {
        cards.push((plain("test.bear", "Creature"), 1));
    }
    let mut g = Game::new(&cards);
    if creature {
        g.act("cast test.bear NORMAL");
    }
    let (_, a) = g
        .offers()
        .into_iter()
        .find(|o| o.0 == "cast test.loot NORMAL")
        .unwrap();
    g.answer(a);
    g.settle(alternative);
    assert!(
        g.prompts.iter().any(|p| p == "CR 702.35a"),
        "{:?}",
        g.prompts
    );
    g
}

/// REQ-CAST-001. CR 601.2, 734.1, 702.35a: a madness cast that turns out to be illegal is
/// reversed, whatever was answered on the way, and the card goes to the graveyard.
#[test]
fn req_cast_001_illegal_madness_cast_is_reversed() {
    for (creature, alternative) in [(false, Some(0)), (false, None), (true, None)] {
        let g = madness(creature, alternative);
        assert_eq!(g.count("graveyards", "test.mad"), 1);
        assert_eq!(g.count("battlefield", "test.bear"), usize::from(creature));
    }
}

/// REQ-CAST-001. CR 702.35a: with a legal target the same cast destroys the creature.
#[test]
fn req_cast_001_legal_madness_cast_resolves() {
    let g = madness(true, Some(0));
    assert_eq!(g.count("graveyards", "test.bear"), 1);
    assert_eq!(g.count("graveyards", "test.mad"), 1);
}

/// REQ-CAST-001, REQ-FMT-002. CR 702.37c, 903.8: a leader with morph may be cast face down from
/// the command zone, like a morph card from the hand. A cost restricted to another zone is not
/// offered there.
#[test]
fn req_cast_001_leader_alternative_costs_from_command_zone() {
    let morph = json!({"kind":"KEYWORD","abilityId":"morph","keyword":"MORPH",
        "params":{"cost":{"cost":"PAY_MANA","mana":"{0}"}}});
    let flashback = json!({"kind":"KEYWORD","abilityId":"fb","keyword":"FLASHBACK",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}});
    let mut leader = card(
        "test.lead",
        "Creature",
        &[],
        "{3}",
        json!([morph.clone(), flashback]),
    );
    leader.faces[0].supertypes = vec!["Legendary".into()];
    let leader = leader.seal().unwrap();
    let hand = card("test.hand", "Creature", &[], "{3}", json!([morph]));
    let land = card(
        "test.big",
        "Land",
        &[],
        "",
        json!([mana("supply", json!([{"cost":"TAP_SOURCE"}]), "{C}{C}{C}")]),
    );
    let mut format = fineprint_core::format::preset("leader").unwrap();
    format.banlist_ref = None;
    format.deck.max_copies = 100;
    let mut d = deck(&[("test.lead", 1), ("test.big", 50), ("test.hand", 49)]);
    d.command_zone = vec!["test.lead".into()];
    let mut g = Game::with(config_with(format, vec![d; 2]), vec![leader, hand, land]);
    assert!(!g.offered("cast test.lead MORPH"), "not payable yet");
    g.act("land test.big");
    for label in [
        "cast test.hand MORPH",
        "cast test.lead NORMAL",
        "cast test.lead MORPH",
    ] {
        assert!(g.offered(label), "{label}: {:?}", g.offers());
    }
    assert!(!g.offered("cast test.lead FLASHBACK"));
    g.act("cast test.lead MORPH");
    let view = g.view();
    let down = view["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["status"]["faceDown"] == true)
        .count();
    assert_eq!(down, 1);
}

fn tap() -> Value {
    json!([{"cost":"TAP_SOURCE"}])
}
fn sacrifice() -> Value {
    json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}])
}

/// P1 has one land with these mana abilities, in hand a spell for {G}, one for {1}{G} and one
/// for {R}{G}.
fn one_land(abilities: Value) -> Game {
    let mut g = Game::new(&[
        (card("test.land", "Land", &[], "", abilities), 1),
        (card("test.one", "Artifact", &[], "{G}", json!([])), 1),
        (card("test.two", "Artifact", &[], "{1}{G}", json!([])), 1),
        (card("test.gold", "Artifact", &[], "{R}{G}", json!([])), 1),
    ]);
    g.act("land test.land");
    g
}

fn payable(g: &Game) -> [bool; 3] {
    ["one", "two", "gold"].map(|c| g.offered(&format!("cast test.{c} NORMAL")))
}

/// REQ-CAST-001, REQ-API-002. CR 118.3, 601.2g, 605.3a: a source can be tapped for mana and
/// then sacrificed for more, whatever order its abilities are printed in.
#[test]
fn req_cast_001_tap_then_sacrifice_pays() {
    for ids in [["a", "b"], ["b", "a"]] {
        let mut g = one_land(json!([
            mana(ids[0], tap(), "{C}"),
            mana(ids[1], sacrifice(), "{G}")
        ]));
        assert_eq!(payable(&g), [true, true, false]);
        let cost = fineprint_core::mana::ManaComponent {
            green: 1,
            generic: 1,
            ..Default::default()
        };
        let plans = g.e.preview_auto_tap(g.s, P1, &cost).unwrap();
        let order: Vec<_> = plans[0]
            .activations
            .iter()
            .map(|a| a.ability_id.as_str())
            .collect();
        assert_eq!((plans.len(), order), (1, ids.to_vec()));
        for id in ids {
            g.act(&format!("act test.land {id}"));
        }
        g.act("cast test.two NORMAL");
        assert_eq!(g.count("battlefield", "test.two"), 1);
    }
}

/// REQ-CAST-001. CR 118.3: neither the tap nor the sacrifice of one source pays twice.
#[test]
fn req_cast_001_one_source_pays_each_cost_once() {
    let both = json!([{"cost":"TAP_SOURCE"}, sacrifice()[0]]);
    for costs in [
        [tap(), tap()],
        [tap(), both.clone()],
        [both.clone(), sacrifice()],
        [sacrifice(), both],
        [sacrifice(), sacrifice()],
    ] {
        let [a, b] = costs;
        let g = one_land(json!([mana("a", a, "{R}"), mana("b", b, "{G}")]));
        assert_eq!(payable(&g), [true, false, false]);
    }
    let g = one_land(json!([
        mana("a", sacrifice(), "{R}"),
        mana("b", sacrifice(), "{G}"),
        mana("c", tap(), "{C}")
    ]));
    assert_eq!(payable(&g), [true, true, false]);
}
