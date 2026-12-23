// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The total cost of spells and abilities in a live match: the range of X, reductions,
//! waterbend costs, COMPOSITE costs and what pays them (REQ-CAST-001, REQ-DSL-007; CR 601.2b,
//! 601.2f-h, 602.2b). Synthetic cards only.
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

fn card(id: &str, ty: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = (ty != "Land").then(|| ManaCostDSL::parse(cost).unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

fn mana(id: &str, cost: Value, output: &str) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":cost,
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":output}}]})
}

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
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
        let mut e = RulesEngine::new();
        let r = e.register_card_definitions(cards.iter().map(|c| c.0.clone()).collect());
        assert!(r.rejected.is_empty(), "{r:?}");
        for r in e.get_card_support_report() {
            assert!(r.faults.is_empty(), "{} {:?}", r.card_def_id, r.faults);
        }
        c.starting_player = Some(P1);
        let s = start(&mut e, c, 7);
        let mut g = Game { e, s };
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

    /// Takes an offered action and returns the next question.
    fn begin(&mut self, label: &str) -> PendingChoiceRequest {
        let Some((_, a)) = self.offers().into_iter().find(|o| o.0 == label) else {
            panic!("{label} not offered: {:?}", self.offers())
        };
        self.answer(a);
        self.request()
    }

    /// Takes an offered action, then resolves everything.
    fn act(&mut self, label: &str) {
        self.begin(label);
        self.settle();
    }

    /// Answers until P1 has priority with an empty stack: yes to options, the first legal
    /// target, every mana ability until the pool pays, and the first alternative cost.
    fn settle(&mut self) {
        for _ in 0..40 {
            let r = self.request();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && r.chooser == P1
                && self.view()["zones"]["stack"] == json!([])
            {
                return;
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
                        *a = Some(0);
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

    fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }

    /// P1's first permanent with this definition.
    fn permanent(&self, name: &str) -> Value {
        let v = self.view();
        let board = v["zones"]["battlefield"].as_array().unwrap();
        board
            .iter()
            .find(|o| o["cardDefId"] == name)
            .unwrap_or_else(|| panic!("no {name}: {board:?}"))
            .clone()
    }

    /// Announces costs with this X, the first alternative cost if there is one, these additional
    /// costs and the first harmonize candidate, and returns the next question.
    fn configure(&mut self, x: Option<u64>, additional: &[u32]) -> PendingChoiceRequest {
        let ChoicePayload::ChooseCostsAndX {
            alternative_costs,
            symbol_slots,
            harmonize_candidates,
            ..
        } = self.request().payload
        else {
            panic!("no cost question: {:?}", self.request())
        };
        self.answer(R::ConfigureCosts {
            alternative: (!alternative_costs.is_empty()).then_some(0),
            additional: additional.to_vec(),
            x,
            symbol_options: vec![0; symbol_slots.len()],
            harmonize: harmonize_candidates.first().copied(),
        });
        self.request()
    }
}

fn x_range(r: &PendingChoiceRequest) -> Option<(u64, u64)> {
    match &r.payload {
        ChoicePayload::ChooseCostsAndX { x_range, .. } => *x_range,
        _ => panic!("no cost question: {r:?}"),
    }
}

fn gain(amount: Value) -> Value {
    json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount}])
}
fn one() -> Value {
    json!({"LITERAL":1})
}
fn spell(amount: Value) -> Value {
    json!({"kind":"SPELL","abilityId":"z","effect":gain(amount)})
}
fn keyword(id: &str, params: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"k","keyword":id,"params":params})
}
fn tap(id: &str, output: &str) -> Value {
    mana(id, json!([{"cost":"TAP_SOURCE"}]), output)
}
fn sacrifice(id: &str, output: &str) -> Value {
    let cost = json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":one()}]);
    mana(id, cost, output)
}
/// An enchantment (never tapped for waterbend) with "{T}: Add {C}".
fn font(id: &str) -> CardDefinitionDSL {
    card(id, "Enchantment", "{0}", json!([tap("t", "{C}")]))
}

/// A graveyard spell with this harmonize cost, a free 2/2 and an artifact with "{T}: Add {B}".
fn harmonize(cost: &str, creature: Value) -> Game {
    let params = json!({"cost":[{"cost":"PAY_MANA","mana":cost}]});
    let abilities = json!([keyword("HARMONIZE", params), spell(one())]);
    let mut g = Game::new(&[
        (card("test.spell", "Sorcery", "{0}", abilities), 1),
        (card("test.body", "Creature", "{0}", creature), 1),
        (
            card("test.rock", "Artifact", "{0}", json!([tap("t", "{B}")])),
            1,
        ),
    ]);
    g.act("cast test.spell NORMAL");
    g.act("cast test.rock NORMAL");
    g.act("cast test.body NORMAL");
    g
}

/// REQ-CAST-001, CR 601.2b, 601.2f, 702.180a: the power of the creature tapped for harmonize
/// pays for X too.
#[test]
fn req_cast_001_x_range_counts_the_harmonize_reduction() {
    let mut g = harmonize("{X}", json!([]));
    assert_eq!(x_range(&g.begin("cast test.spell HARMONIZE")), Some((0, 3)));
    g.configure(Some(3), &[]);
    g.settle();
    assert_eq!(g.life(), 22);
}

/// REQ-CAST-001, CR 601.2f, 702.48c, 702.119a: so does the sacrifice for emerge or offering.
#[test]
fn req_cast_001_x_range_counts_the_sacrifice_reduction() {
    let emerge = json!({"cost":{"cost":"PAY_MANA","mana":"{X}"}});
    for (word, params, mode, additional, cost) in [
        ("EMERGE", emerge, "EMERGE", vec![], "{9}"),
        (
            "OFFERING",
            json!({"quality":{"pred":"IS_CREATURE"}}),
            "NORMAL",
            vec![0],
            "{X}",
        ),
    ] {
        let abilities = json!([keyword(word, params), spell(one())]);
        let mut g = Game::new(&[
            (card("test.spell", "Sorcery", cost, abilities), 1),
            (card("test.body", "Creature", "{2}", json!([])), 1),
            (font("test.font"), 3),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.font NORMAL");
        g.act("cast test.body NORMAL");
        g.act("cast test.font NORMAL");
        let r = g.begin(&format!("cast test.spell {mode}"));
        assert_eq!(x_range(&r), Some((0, 3)), "{word}");
        g.configure(Some(3), &additional);
        g.settle();
        assert_eq!(g.life(), 21, "{word}");
    }
}

/// REQ-CAST-001, CR 107.3g, 118.7e, 702.48a, 702.48c: an {X} in the mana cost of the permanent
/// sacrificed for offering is 0; the other symbols still reduce the cost.
#[test]
fn req_cast_001_offering_reduces_by_a_mana_cost_with_x() {
    for (body, cost, most) in [
        ("{X}{C}", "{2}{C}", 0),
        ("{X}{C/G}", "{2}{C}", 0),
        ("{X}{X}", "{2}", 0),
        ("{X}{C}", "{X}{C}", 2),
        ("{X}", "{X}", 2),
    ] {
        let params = json!({"quality":{"pred":"IS_CREATURE"}});
        let abilities = json!([keyword("OFFERING", params), spell(one())]);
        let mut g = Game::new(&[
            (card("test.spell", "Sorcery", cost, abilities), 1),
            (card("test.body", "Creature", body, json!([])), 1),
            (font("test.font"), 3),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.body NORMAL");
        assert_eq!(g.count("battlefield", "test.body"), 1, "{body}");
        for _ in 0..2 {
            g.act("cast test.font NORMAL");
        }
        // One font paid for the body unless its cost was {X} alone.
        assert!(g.offered("cast test.spell NORMAL"), "{body} for {cost}");
        let r = g.begin("cast test.spell NORMAL");
        if cost == "{X}" {
            assert_eq!(x_range(&r), Some((0, 3)), "{body} for {cost}");
        }
        g.configure(cost.contains('X').then_some(most), &[0]);
        g.settle();
        assert_eq!(g.life(), 21, "{body} for {cost}");
        assert_eq!(g.count("graveyards", "test.body"), 1, "{body} for {cost}");
    }
}

/// REQ-CAST-001, CR 107.3a, 605.3a: a source that can be tapped for mana and then sacrificed for
/// mana counts twice in the range of X.
#[test]
fn req_cast_001_x_range_counts_tap_and_sacrifice_of_one_source() {
    let both = [
        json!({"cost":"TAP_SOURCE"}),
        json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":one()}),
    ];
    for (abilities, most) in [
        (json!([tap("a", "{G}"), sacrifice("b", "{G}")]), 2),
        // One ability uses the source up, or the two both tap it.
        (
            json!([mana("a", json!(both), "{G}{G}{G}"), tap("b", "{G}")]),
            3,
        ),
        (json!([tap("a", "{G}"), tap("b", "{G}")]), 1),
    ] {
        let mut g = Game::new(&[
            (card("test.rock", "Artifact", "{0}", abilities), 1),
            (card("test.x", "Sorcery", "{X}", json!([spell(one())])), 1),
        ]);
        g.act("cast test.rock NORMAL");
        assert_eq!(x_range(&g.begin("cast test.x NORMAL")), Some((0, most)));
        g.configure(Some(most), &[]);
        g.settle();
        assert_eq!(g.life(), 21);
    }
}

/// The mana abilities the open payment window lists.
fn window(r: &PendingChoiceRequest) -> Vec<&str> {
    match &r.payload {
        ChoicePayload::PayManaAndCosts { mana_abilities, .. } => {
            mana_abilities.iter().map(|a| a.1.as_str()).collect()
        }
        _ => panic!("no payment window: {r:?}"),
    }
}

/// REQ-CAST-001, CR 601.2g, 601.2h, 702.180b: mana abilities come before the total cost, so the
/// creature tapped for harmonize is not sacrificed for mana.
#[test]
fn req_cast_001_harmonize_creature_makes_no_mana() {
    let mut g = harmonize("{2}{B}", json!([sacrifice("s", "{B}")]));
    g.begin("cast test.spell HARMONIZE");
    let r = g.configure(None, &[]);
    assert_eq!(window(&r), ["t"]);
    g.settle();
    assert_eq!(g.life(), 22);
    assert_eq!(g.permanent("test.body")["status"]["tapped"], true);
    // The restriction ends with the payment.
    assert!(g.offered("act test.body s"));
}

/// REQ-CAST-001, CR 601.2g, 601.2h, 702.194a: nor are the creatures tapped for teamwork.
#[test]
fn req_cast_001_teamwork_creatures_make_no_mana() {
    let abilities = json!([keyword("TEAMWORK", json!({"n":2})), spell(one())]);
    let mut g = Game::new(&[
        (card("test.spell", "Sorcery", "{1}", abilities), 1),
        (
            card(
                "test.body",
                "Creature",
                "{0}",
                json!([sacrifice("s", "{B}")]),
            ),
            1,
        ),
        (font("test.font"), 1),
    ]);
    g.act("cast test.font NORMAL");
    g.act("cast test.body NORMAL");
    g.begin("cast test.spell NORMAL");
    let mut r = g.configure(None, &[0]);
    if matches!(r.payload, ChoicePayload::SelectObjectsFromZone { .. }) {
        g.answer(scripted_answer(&r));
        r = g.request();
    }
    assert_eq!(window(&r), ["t"]);
    g.settle();
    assert_eq!(g.life(), 21);
    assert_eq!(g.permanent("test.body")["status"]["tapped"], true);
}

fn waterbend(mana: &str) -> Value {
    json!({"cost":"WATERBEND","mana":mana})
}
fn composite(costs: Value) -> Value {
    json!({"cost":"COMPOSITE","costs":costs})
}
/// "`cost`: You gain `amount` life."
fn activated(cost: Value, amount: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"go","cost":cost,"effect":gain(amount)})
}
/// The spell's mandatory additional cost.
fn additional(cost: Value) -> Value {
    json!({"kind":"STATIC","abilityId":"more","functionsIn":["STACK"],"effects":[{"type":"RULE",
        "kind":"ADDITIONAL_COST_REQUIRE","keyword":"EXTRA","optional":false,"cost":cost}]})
}

/// REQ-CAST-001, REQ-DSL-007, CR 107.3a, 601.2b, 602.2b, 701.67a: the X of a waterbend cost is
/// announced; mana and tapped creatures pay it.
#[test]
fn req_cast_001_waterbend_x_is_announced_and_paid() {
    let ability = |cost: Value| {
        let probe = json!([activated(json!([cost]), json!("X"))]);
        (
            card("test.probe", "Enchantment", "{0}", probe),
            "act test.probe go",
        )
    };
    let abilities = json!([spell(one()), additional(json!([waterbend("{X}")]))]);
    for ((probe, label), life) in [
        (ability(waterbend("{X}")), 22),
        (ability(composite(json!([waterbend("{X}")]))), 22),
        (
            (
                card("test.probe", "Sorcery", "{0}", abilities),
                "cast test.probe NORMAL",
            ),
            21,
        ),
    ] {
        let mut g = Game::new(&[
            (probe, 1),
            (font("test.font"), 1),
            (card("test.body", "Creature", "{0}", json!([])), 1),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.body NORMAL");
        if label.starts_with("act") {
            g.act("cast test.probe NORMAL");
        }
        assert_eq!(x_range(&g.begin(label)), Some((0, 2)), "{label}");
        g.configure(Some(2), &[]);
        g.settle();
        assert_eq!(g.life(), life, "{label}");
        assert_eq!(g.permanent("test.body")["status"]["tapped"], true);
    }
}

/// REQ-CAST-001, CR 601.2b, 107.4e, 107.4f: so are its hybrid and life-paid symbols.
#[test]
fn req_cast_001_waterbend_symbols_are_announced() {
    for (cost, choice, life) in [("{G/U}", 0, 21), ("{G/P}", 1, 19), ("{G/P}", 0, 21)] {
        let probe = json!([activated(json!([waterbend(cost)]), one())]);
        let mut g = Game::new(&[
            (card("test.probe", "Enchantment", "{0}", probe), 1),
            (
                card("test.font", "Enchantment", "{0}", json!([tap("t", "{G}")])),
                1,
            ),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.probe NORMAL");
        g.begin("act test.probe go");
        g.answer(R::ConfigureCosts {
            alternative: None,
            additional: vec![],
            x: None,
            symbol_options: vec![choice],
            harmonize: None,
        });
        g.settle();
        assert_eq!(g.life(), life, "{cost} {choice}");
    }
}

/// REQ-CAST-001, CR 601.2f, 118.7a, 701.67a: a cost reduction also reduces the generic mana of a
/// waterbend cost, whether it is an additional cost or an activation cost.
#[test]
fn req_cast_001_reductions_apply_to_waterbend_mana() {
    let less = |extra: Value| {
        let mut r = json!({"type":"RULE","kind":"COST_REDUCTION","genericAmount":one()});
        r.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"kind":"STATIC","abilityId":"less","effects":[r]})
    };
    for nested in [false, true] {
        let cost = |mana: &str| {
            json!([if nested {
                composite(json!([waterbend(mana)]))
            } else {
                waterbend(mana)
            }])
        };
        for (mana, payable) in [("{2}", true), ("{3}", false)] {
            let abilities = json!([spell(one()), additional(cost(mana)), less(json!({}))]);
            let mut g = Game::new(&[
                (card("test.spell", "Instant", "{0}", abilities), 1),
                (font("test.font"), 1),
            ]);
            g.act("cast test.font NORMAL");
            assert_eq!(g.offered("cast test.spell NORMAL"), payable, "{mana}");
            if payable {
                g.act("cast test.spell NORMAL");
                assert_eq!(g.life(), 21);
            }
        }
        let objects = json!({"objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE",
            "value":{"name":"Enchantment"}}});
        let probe = json!([activated(cost("{2}"), one())]);
        let mut g = Game::new(&[
            (card("test.probe", "Enchantment", "{0}", probe), 1),
            (
                card("test.less", "Enchantment", "{0}", json!([less(objects)])),
                1,
            ),
            (font("test.font"), 1),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.probe NORMAL");
        assert!(!g.offered("act test.probe go"));
        g.act("cast test.less NORMAL");
        g.act("act test.probe go");
        assert_eq!(g.life(), 21);
    }
}

/// REQ-CAST-001, CR 106.6, 602.2b, 701.67a: the waterbend mana of an ability is spent on an
/// ability wherever its source is, also inside COMPOSITE.
#[test]
fn req_cast_001_graveyard_waterbend_ability_takes_ability_mana() {
    let mut only_abilities = tap("t", "{C}");
    only_abilities["effect"][0]["params"]["exceptNonartifactSpells"] = json!(true);
    for cost in [waterbend("{1}"), composite(json!([waterbend("{1}")]))] {
        let mut go = activated(json!([cost]), one());
        go["functionsIn"] = json!(["GRAVEYARD"]);
        let mut g = Game::new(&[
            (
                card("test.spell", "Sorcery", "{0}", json!([spell(one()), go])),
                1,
            ),
            (
                card("test.font", "Enchantment", "{0}", json!([only_abilities])),
                1,
            ),
        ]);
        g.act("cast test.font NORMAL");
        g.act("cast test.spell NORMAL");
        g.act("act test.spell go");
        assert_eq!(g.life(), 22, "{cost}");
    }
}

fn an_artifact() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}})
}
fn sacrifice_an_artifact() -> Value {
    json!({"cost":"SACRIFICE","selector":an_artifact(),"count":one()})
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 107.5: a pick inside COMPOSITE leaves the source for its
/// own {T} in the same COMPOSITE.
#[test]
fn req_cast_001_composite_pick_leaves_the_source_for_its_tap_symbol() {
    let cost = composite(json!([sacrifice_an_artifact(), {"cost":"TAP_SOURCE"}]));
    let probe = json!([activated(json!([cost]), one())]);
    let mut g = Game::new(&[
        (card("test.probe", "Artifact", "{0}", probe), 1),
        (card("test.other", "Artifact", "{0}", json!([])), 1),
    ]);
    g.act("cast test.probe NORMAL");
    g.act("cast test.other NORMAL");
    g.act("act test.probe go");
    assert_eq!(g.life(), 21);
    assert_eq!(g.count("graveyards", "test.other"), 1);
}

/// REQ-CAST-001, CR 302.6, 602.5a: a {T} inside COMPOSITE is a tap symbol for a creature that
/// came under its controller's control this turn.
#[test]
fn req_cast_001_composite_tap_symbol_needs_a_continuously_controlled_creature() {
    for (ty, offered) in [("Creature", false), ("Artifact", true)] {
        let cost = composite(json!([{"cost":"TAP_SOURCE"}]));
        let probe = json!([activated(json!([cost]), one())]);
        let mut g = Game::new(&[(card("test.probe", ty, "{0}", probe), 1)]);
        g.act("cast test.probe NORMAL");
        assert_eq!(g.offered("act test.probe go"), offered, "{ty}");
    }
}

/// Doubles the counters put on permanents.
fn doubler() -> CardDefinitionDSL {
    let double = json!({"kind":"REPLACEMENT","abilityId":"d","functionsIn":["BATTLEFIELD"],
        "match":{"event":"COUNTERS_PUT","affected":{"pred":"IS_CARD_OR_TOKEN"},"filters":{}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]});
    card("test.doubler", "Enchantment", "{0}", json!([double]))
}

/// REQ-DSL-007, REQ-EVENT-001, CR 118.11, 614.1: a cost inside COMPOSITE is replaced as it is at
/// top level, also next to a loyalty cost.
#[test]
fn req_dsl_007_composite_costs_are_replaced() {
    let charge = json!({"cost":"PUT_COUNTERS","on":{"ref":"SELF"},"kind":"charge","amount":one()});
    let plus = json!({"cost":"LOYALTY","delta":one()});
    for (cost, loyalty) in [
        (charge.clone(), false),
        (composite(json!([{"cost":"TAP_SOURCE"}, charge])), false),
        (composite(json!([composite(json!([charge]))])), false),
        (composite(json!([plus, charge])), true),
    ] {
        let mut go = activated(json!([cost]), one());
        go["isLoyalty"] = json!(loyalty);
        let mut probe = card(
            "test.probe",
            if loyalty { "Luminary" } else { "Artifact" },
            "{0}",
            json!([go]),
        );
        probe.faces[0].loyalty = loyalty.then_some(3);
        let mut g = Game::new(&[(probe.seal().unwrap(), 1), (doubler(), 1)]);
        g.act("cast test.probe NORMAL");
        g.act("cast test.doubler NORMAL");
        g.act("act test.probe go");
        assert_eq!(g.life(), 21, "{cost}");
        let counters = &g.permanent("test.probe")["counters"];
        assert_eq!(counters["charge"], 2, "{cost}");
        if loyalty {
            assert_eq!(counters["loyalty"], 5);
        }
    }
}

/// REQ-DSL-007, CR 601.2h: the player chooses what a cost inside COMPOSITE sacrifices.
#[test]
fn req_dsl_007_composite_costs_ask_the_player() {
    let cost = composite(json!([sacrifice_an_artifact()]));
    let probe = json!([activated(json!([cost]), one())]);
    let mut g = Game::new(&[
        (card("test.probe", "Enchantment", "{0}", probe), 1),
        (card("test.first", "Artifact", "{0}", json!([])), 1),
        (card("test.second", "Artifact", "{0}", json!([])), 1),
    ]);
    for id in ["probe", "first", "second"] {
        g.act(&format!("cast test.{id} NORMAL"));
    }
    let r = g.begin("act test.probe go");
    let ChoicePayload::SelectObjectsFromZone { candidates } = &r.payload else {
        panic!("no choice: {r:?}")
    };
    assert_eq!(candidates.len(), 2);
    g.answer(R::SubmitObjectSelection {
        objects: vec![candidates[1]],
    });
    g.settle();
    assert_eq!(g.count("battlefield", "test.first"), 1);
    assert_eq!(g.count("graveyards", "test.second"), 1);
    assert_eq!(g.life(), 21);
}

/// REQ-DSL-007, REQ-EVENT-001, CR 107.6, 118.11, 122.1d: a stun counter replaces the untapping of
/// a {Q} cost, and the cost is still paid.
#[test]
fn req_dsl_007_untap_symbol_removes_a_stun_counter() {
    let untap = json!({"cost":"UNTAP_SOURCE"});
    let me = json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":one()});
    for (cost, stays) in [
        (json!([untap]), true),
        (json!([composite(json!([untap]))]), true),
        // The {Q} is paid, so the source is free for the next cost.
        (json!([untap, me]), false),
    ] {
        let stun = json!({"kind":"ACTIVATED","abilityId":"stun","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"stun","count":one()}]});
        let abilities = json!([stun, activated(cost.clone(), one())]);
        let mut g = Game::new(&[(card("test.probe", "Artifact", "{0}", abilities), 1)]);
        g.act("cast test.probe NORMAL");
        g.act("act test.probe stun");
        g.act("act test.probe go");
        assert_eq!(g.life(), 21, "{cost}");
        if stays {
            let o = g.permanent("test.probe");
            assert_eq!(o["counters"]["stun"].as_i64().unwrap_or(0), 0, "{o}");
            assert_eq!(o["status"]["tapped"], true, "{o}");
        }
    }
}

/// REQ-DSL-013, CR 107.4h, 205.4g: {S} looks at whether the source is snow now, not at its
/// printed supertypes.
#[test]
fn req_dsl_013_snow_mana_follows_the_current_supertype() {
    for (printed, change) in [
        (false, json!({"op":"ADD_TYPES","supertypes":["Snow"]})),
        (true, json!({"op":"SET_TYPES","supertypes":[]})),
    ] {
        let mut rock = card("test.rock", "Artifact", "{0}", json!([tap("t", "{G}")]));
        if printed {
            rock.faces[0].supertypes = vec!["Snow".into()];
        }
        let field = json!([{"kind":"STATIC","abilityId":"n","effects":[{"type":"CHAR",
            "layer":"4","affected":{"zones":["BATTLEFIELD"]},"modification":change}]}]);
        let mut g = Game::new(&[
            (rock.seal().unwrap(), 1),
            (card("test.field", "Enchantment", "{0}", field), 1),
            (
                card("test.snow", "Sorcery", "{S}", json!([spell(one())])),
                1,
            ),
        ]);
        g.act("cast test.rock NORMAL");
        assert_eq!(g.offered("cast test.snow NORMAL"), printed);
        g.act("cast test.field NORMAL");
        assert_eq!(g.offered("cast test.snow NORMAL"), !printed);
        if !printed {
            g.act("cast test.snow NORMAL");
            assert_eq!(g.life(), 21);
        }
    }
}
