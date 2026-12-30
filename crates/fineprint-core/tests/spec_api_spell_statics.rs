// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-008, REQ-DSL-013, REQ-DSL-014, REQ-CAST-001. Rules a card states about casting and
//! activating, in live games: the zones and conditions they work under, what they apply to, and
//! the total cost that results (CR 113.6b, 601.2f, 601.3, 602.5).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

fn card(id: &str, kind: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.mana_cost = Some(ManaCostDSL::parse(cost).expect("cost"));
    f.subtypes.clear();
    if kind != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    c.seal().expect("seal")
}
fn gain() -> Value {
    json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}])
}
fn spell() -> Value {
    json!({"kind":"SPELL","abilityId":"run","effect":gain()})
}
fn pay(mana: &str) -> Value {
    json!([{"cost":"PAY_MANA","mana":mana}])
}
fn activated(id: &str, cost: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":gain()})
}
fn keyword(name: &str, params: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"kw","keyword":name,"params":params})
}
fn rule(r: Value) -> Value {
    json!({"kind":"STATIC","abilityId":"rule","effects":[r]})
}
/// An artifact with "{T}: Add {C}".
fn rock(id: &str, params: Value) -> CardDefinitionDSL {
    let make = json!({"kind":"ACTIVATED","abilityId":"make","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}]});
    card(id, "Artifact", "{0}", json!([make]))
}
fn colorless() -> Value {
    json!({"mana":"{C}"})
}

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
}
impl Game {
    /// P1's first main phase, with the whole deck (one copy of each card) in hand.
    fn new(cards: Vec<CardDefinitionDSL>) -> Game {
        Game::seats(cards, 2)
    }
    fn seats(cards: Vec<CardDefinitionDSL>, seats: usize) -> Game {
        let mut e = RulesEngine::new();
        let ids: Vec<String> = cards.iter().map(|c| c.card_def_id.clone()).collect();
        let mut defs = library();
        for c in cards {
            if defs.iter().all(|d| d.card_def_id != c.card_def_id) {
                defs.push(c);
            }
        }
        let report = e.register_card_definitions(defs);
        assert!(report.rejected.is_empty(), "{report:?}");
        for r in e.get_card_support_report() {
            assert!(r.faults.is_empty(), "{} {:?}", r.card_def_id, r.faults);
        }
        let mut config = cfg();
        if seats > 2 {
            config.format = preset("multiplayer").expect("preset");
            config.format.banlist_ref = None;
        }
        config.starting_player = Some(P1);
        config.format.deck.max_copies = 8;
        // Only a multiplayer game draws on the first turn (CR 103.8c).
        config.format.starting_hand_size = ids.len() as u32 - u32::from(seats > 2);
        config.format.deck.min_main = 1;
        config.format.deck.max_main = Some(20);
        let main: Vec<_> = ids.iter().map(|i| (i.as_str(), 1)).collect();
        config.decks = vec![deck(&main); seats];
        if seats > 2 {
            for d in &mut config.decks[1..] {
                *d = deck(&[(ID_LAND_GREEN, 8)]);
            }
        }
        let s = start(&mut e, config, 5);
        let mut g = Game { e, s };
        for _ in 0..50 {
            let r = g.req();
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
    fn req(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("running")
    }
    fn view(&self) -> Value {
        json!(
            self.e
                .get_player_view(self.s, Viewer::Player(P1))
                .expect("view")
        )
    }
    fn answer(&mut self, a: ChoiceResponse) {
        let r = self.req();
        respond(&mut self.e, self.s, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
    }
    fn actions(&self) -> Vec<ChoiceResponse> {
        match self.req().payload {
            ChoicePayload::PriorityAction { actions, .. } => actions,
            p => panic!("no priority: {p:?}"),
        }
    }
    /// P1's object with this definition in hand, in the graveyard, on the battlefield or on the
    /// stack.
    fn object(&self, id: &str) -> ObjectId {
        fn find(v: &Value, id: &str) -> Option<u64> {
            match v {
                Value::Object(m) => {
                    if m.get("cardDefId").and_then(Value::as_str) == Some(id)
                        && let Some(x) = m.get("objectId").or_else(|| m.get("id"))
                    {
                        let digits: String =
                            x.to_string().chars().filter(char::is_ascii_digit).collect();
                        return digits.parse().ok();
                    }
                    m.values().find_map(|v| find(v, id))
                }
                Value::Array(a) => a.iter().find_map(|v| find(v, id)),
                _ => None,
            }
        }
        let view = self.view();
        ObjectId::new(find(&view["zones"], id).unwrap_or_else(|| panic!("{id}: {view}")))
    }
    /// The priority action that casts `id` in mode `how`, plays it (`LAND`) or activates its
    /// ability `how`.
    fn offered(&self, id: &str, how: &str) -> Option<ChoiceResponse> {
        let o = self.object(id);
        self.actions().into_iter().find(|a| match a {
            ChoiceResponse::InitiateCast {
                object, cast_mode, ..
            } => *object == o && cast_mode == how,
            ChoiceResponse::PlayLand { object, .. } => *object == o && how == "LAND",
            ChoiceResponse::Activate { object, ability_id } => *object == o && ability_id == how,
            _ => false,
        })
    }
    fn casts(&self, id: &str) -> bool {
        self.offered(id, "NORMAL").is_some()
    }
    fn begin(&mut self, id: &str, how: &str) {
        let a = self
            .offered(id, how)
            .unwrap_or_else(|| panic!("{id} {how} not offered: {:?}", self.actions()));
        self.answer(a);
    }
    fn settle(&mut self) {
        for _ in 0..30 {
            let r = self.req();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && self.view()["zones"]["stack"] == json!([])
            {
                return;
            }
            self.answer(scripted_answer(&r));
        }
        panic!("stack not empty");
    }
    /// Plays a land, or casts a free card and lets it resolve.
    fn play(&mut self, id: &str, how: &str) {
        self.begin(id, how);
        self.settle();
    }
    fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().expect("life")
    }
    /// The locked total and whether it can be paid automatically.
    fn window(&self) -> (String, bool) {
        match self.req().payload {
            ChoicePayload::PayManaAndCosts {
                locked_total,
                auto_pay,
                ..
            } => (locked_total, auto_pay),
            p => panic!("no payment window: {p:?}"),
        }
    }
}

/// REQ-DSL-014; CR 702.41a, 113.6b: affinity makes the spell cheaper, not the abilities of the
/// permanent it becomes.
#[test]
fn req_dsl_014_affinity_leaves_the_permanents_abilities_alone() {
    let source = |cost: &str| {
        let quality = json!({"quality":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
        card(
            "test.source",
            "Artifact",
            cost,
            json!([activated("go", pay("{2}")), keyword("AFFINITY", quality)]),
        )
    };
    let relic = |id: &str| card(id, "Artifact", "{0}", json!([]));
    let mut g = Game::new(vec![source("{2}"), relic("test.one"), relic("test.two")]);
    g.play("test.one", "NORMAL");
    assert!(!g.casts("test.source"));
    g.play("test.two", "NORMAL");
    g.play("test.source", "NORMAL");
    assert_eq!(g.offered("test.source", "go"), None, "{{2}} without mana");
}

/// REQ-DSL-008; CR 601.2f, 113.6b: a card's own cost change applies only while the condition of
/// the ability holds, and not at all when the ability functions only on the battlefield.
#[test]
fn req_dsl_008_own_cost_change_obeys_condition_and_zones() {
    let artifact = json!({"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},
        "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}});
    let change = |kind: &str, extra: Value| {
        let mut a = rule(json!({"type":"RULE","kind":kind,"genericAmount":{"LITERAL":1}}));
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!([a, spell()])
    };
    let gated = json!({"condition":artifact});
    let mut g = Game::new(vec![
        card(
            "test.less",
            "Instant",
            "{1}",
            change("COST_REDUCTION", gated.clone()),
        ),
        card(
            "test.more",
            "Instant",
            "{0}",
            change("COST_INCREASE", gated),
        ),
        card(
            "test.elsewhere",
            "Instant",
            "{1}",
            change("COST_REDUCTION", json!({"functionsIn":["BATTLEFIELD"]})),
        ),
        card("test.relic", "Artifact", "{0}", json!([])),
    ]);
    assert!(!g.casts("test.less") && g.casts("test.more"), "no artifact");
    g.play("test.relic", "NORMAL");
    assert!(g.casts("test.less") && !g.casts("test.more"), "an artifact");
    assert!(!g.casts("test.elsewhere"));
    g.play("test.less", "NORMAL");
    assert_eq!(g.life(), 21);
}

/// REQ-DSL-014; CR 702.125a, 702.125c, 601.2f: undaunted reduces the cost by {1} for each
/// opponent, once per instance.
#[test]
fn req_dsl_014_undaunted_counts_each_opponent() {
    for (seats, instances, cost, locked) in [
        (2, 1, "{3}", "{2}"),
        (2, 2, "{3}", "{1}"),
        (4, 1, "{4}", "{1}"),
        (4, 1, "{3}{C}", "{C}"),
    ] {
        let mut abilities = vec![spell()];
        for i in 0..instances {
            let mut k = keyword("UNDAUNTED", json!({}));
            k["abilityId"] = json!(format!("kw{i}"));
            abilities.push(k);
        }
        let mut g = Game::seats(
            vec![
                card("test.probe", "Instant", cost, json!(abilities)),
                rock("test.rock_a", colorless()),
                rock("test.rock_b", colorless()),
            ],
            seats,
        );
        g.play("test.rock_a", "NORMAL");
        if locked == "{2}" {
            assert!(!g.casts("test.probe"));
            g.play("test.rock_b", "NORMAL");
        }
        g.begin("test.probe", "NORMAL");
        if instances > 1 {
            // The order of the two reductions.
            let order = g.req().default_on_timeout.clone();
            g.answer(order);
        }
        assert_eq!(g.window().0, locked, "{seats} seats, {cost}");
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.180a, 601.2f: the tapped creature's power reduces the total
/// harmonize cost, after cost increases are added.
#[test]
fn req_dsl_014_harmonize_reduces_the_total_cost() {
    for increase in [false, true] {
        let harmonize = keyword("HARMONIZE", json!({"cost":pay("{5}{G}")}));
        let mut big = card("test.big", "Creature", "{0}", json!([]));
        big.faces[0].power = serde_json::from_value(json!({"LITERAL":7})).unwrap();
        let mut cards = vec![
            card("test.probe", "Instant", "{0}", json!([harmonize, spell()])),
            big.seal().unwrap(),
            def(LAND_GREEN),
        ];
        let tax = json!({"type":"RULE","kind":"COST_INCREASE","cost":pay("{1}"),
            "objects":{"zones":["STACK"]}});
        cards.push(card("test.tax", "Enchantment", "{0}", json!([rule(tax)])));
        let mut g = Game::new(cards);
        g.play("test.probe", "NORMAL");
        g.play("test.big", "NORMAL");
        if increase {
            g.play("test.tax", "NORMAL");
        }
        g.play(ID_LAND_GREEN, "LAND");
        // The only mana source makes {G}.
        g.begin("test.probe", "HARMONIZE");
        g.answer(ChoiceResponse::ConfigureCosts {
            alternative: Some(0),
            additional: vec![],
            x: None,
            symbol_options: vec![],
            harmonize: Some(g.object("test.big")),
        });
        assert_eq!(g.window().0, "{G}", "increase: {increase}");
    }
}

/// REQ-CAST-001; CR 106.6, 602.2b, 701.67a: the mana of a waterbend cost is spent on the ability
/// whose cost it is, wherever the source of the ability is.
#[test]
fn req_cast_001_waterbend_cost_of_an_ability_takes_ability_mana() {
    for graveyard in [false, true] {
        let mut go = activated("go", json!([{"cost":"WATERBEND","mana":"{1}"}]));
        let probe = if graveyard {
            go["functionsIn"] = json!(["GRAVEYARD"]);
            card("test.probe", "Sorcery", "{0}", json!([spell(), go]))
        } else {
            card("test.probe", "Enchantment", "{0}", json!([go]))
        };
        let restricted = json!({"mana":"{C}","exceptNonartifactSpells":true});
        let mut g = Game::new(vec![rock("test.rock", restricted), probe]);
        g.play("test.rock", "NORMAL");
        g.play("test.probe", "NORMAL");
        let before = g.life();
        g.begin("test.probe", "go");
        let rock = g.object("test.rock");
        g.answer(ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![],
            mana_abilities: vec![(rock, "make".into())],
        });
        assert!(
            g.window().1,
            "the mana in the pool pays; graveyard: {graveyard}"
        );
        g.answer(ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        });
        g.settle();
        assert_eq!(g.life(), before + 1);
    }
}

/// REQ-DSL-010, REQ-DSL-013; CR 601.3b, 611.2, 601.2f: a resolved permission and a resolved cost
/// change about the target keep meaning that card, also once it is on the stack.
#[test]
fn req_dsl_010_resolved_rules_remember_their_target() {
    let target = json!({"ref":"TARGET","slot":0});
    let grant = json!({"kind":"SPELL","abilityId":"run",
        "targets":[{"slot":0,"min":0,"max":1,"selector":{"zones":["GRAVEYARD"]}}],
        "effect":[{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[
                {"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
                    "objects":target},
                {"type":"RULE","kind":"COST_INCREASE","cost":pay("{1}"),"objects":target}]}]});
    let mut g = Game::new(vec![
        card("test.chosen", "Sorcery", "{0}", json!([spell()])),
        card("test.grant", "Sorcery", "{0}", json!([grant])),
        rock("test.rock", colorless()),
    ]);
    g.play("test.chosen", "NORMAL");
    g.begin("test.grant", "NORMAL");
    if let ChoicePayload::ChooseTargets { slots, .. } = &g.req().payload {
        g.answer(ChoiceResponse::SelectTargets {
            targets: vec![vec![slots[0].legal[0]]],
        });
    }
    g.settle();
    assert!(!g.casts("test.chosen"), "it costs {{1}} more");
    g.play("test.rock", "NORMAL");
    assert!(!g.casts("test.grant"), "only the target");
    g.begin("test.chosen", "NORMAL");
    assert_eq!(g.window().0, "{1}");
}

/// An enchantment with "players can't ...", as `extra` completes it.
fn ban(extra: Value) -> CardDefinitionDSL {
    let mut r = json!({"type":"RULE","kind":"PROHIBITION","players":{"players":"ALL_PLAYERS"}});
    r.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    card("test.ban", "Enchantment", "{0}", json!([rule(r)]))
}

/// REQ-DSL-013; CR 101.2, 601.3, 602.5, 605.3a: a prohibition covers only the spells, sources,
/// zones and abilities it describes.
#[test]
fn req_dsl_013_prohibitions_apply_only_to_what_they_describe() {
    let free = activated("go", json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]));
    // The offers with this prohibition: an artifact spell, a creature spell, the ability of an
    // enchantment, the ability of a creature, a mana ability.
    let offers = |extra: Value| {
        let mut g = Game::new(vec![
            ban(extra),
            card("test.artifact", "Artifact", "{0}", json!([])),
            card("test.creature", "Creature", "{0}", json!([])),
            card("test.shrine", "Enchantment", "{0}", json!([free])),
            card("test.beast", "Creature", "{0}", json!([free])),
            def(LAND_GREEN),
        ]);
        g.play(ID_LAND_GREEN, "LAND");
        g.play("test.shrine", "NORMAL");
        g.play("test.beast", "NORMAL");
        g.play("test.ban", "NORMAL");
        let land = g.object(ID_LAND_GREEN);
        [
            g.casts("test.artifact"),
            g.casts("test.creature"),
            g.offered("test.shrine", "go").is_some(),
            g.offered("test.beast", "go").is_some(),
            g.actions()
                .iter()
                .any(|a| matches!(a, ChoiceResponse::Activate { object, .. } if *object == land)),
        ]
    };
    for (extra, expected) in [
        (json!({"action":"NONE"}), [true, true, true, true, true]),
        (json!({"action":"CAST"}), [false, false, true, true, true]),
        (
            json!({"action":"CAST","objects":{"zones":["STACK"],"pred":"IS_CREATURE"}}),
            [true, false, true, true, true],
        ),
        (
            json!({"action":"CAST","exceptFrom":["HAND"]}),
            [true, true, true, true, true],
        ),
        (
            json!({"action":"CAST","exceptFrom":["GRAVEYARD"]}),
            [false, false, true, true, true],
        ),
        (
            json!({"action":"ACTIVATE"}),
            [true, true, false, false, false],
        ),
        (
            json!({"action":"ACTIVATE","exceptManaAbilities":true}),
            [true, true, false, false, true],
        ),
        (
            json!({"action":"ACTIVATE","objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
            [true, true, true, false, true],
        ),
    ] {
        assert_eq!(offers(extra.clone()), expected, "{extra}");
    }
}

/// REQ-CAST-001, REQ-DSL-013; CR 601.2e, 602.2b: what a prohibition leaves alone can also be
/// carried through to resolution, not just proposed.
#[test]
fn req_cast_001_unaffected_actions_complete_under_a_prohibition() {
    let free = activated("go", json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]));
    for extra in [
        json!({"action":"CAST","objects":{"zones":["STACK"],"pred":"IS_CREATURE"}}),
        json!({"action":"CAST","exceptFrom":["HAND"]}),
        json!({"action":"ACTIVATE","objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
    ] {
        let mut g = Game::new(vec![
            ban(extra.clone()),
            card("test.probe", "Sorcery", "{0}", json!([spell()])),
            card("test.shrine", "Enchantment", "{0}", json!([free])),
        ]);
        g.play("test.shrine", "NORMAL");
        g.play("test.ban", "NORMAL");
        g.play("test.probe", "NORMAL");
        assert_eq!(g.life(), 21, "{extra}");
        g.play("test.shrine", "go");
        assert_eq!(g.life(), 21, "{extra}: one paid, one gained");
    }
}

/// REQ-DSL-014; CR 702.61a, 702.61b: while a spell with split second is on the stack, nobody
/// casts spells or activates abilities other than mana abilities; once it has left, or on a
/// permanent, it does nothing.
#[test]
fn req_dsl_014_split_second_works_only_on_the_stack() {
    for (kind, split) in [("Instant", true), ("Instant", false), ("Creature", true)] {
        let mut abilities = vec![];
        if kind == "Instant" {
            abilities.push(spell());
        }
        if split {
            abilities.push(keyword("SPLIT_SECOND", json!({})));
        }
        let free = activated("go", json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]));
        let mut g = Game::new(vec![
            card("test.quick", kind, "{0}", json!(abilities)),
            card("test.reply", "Instant", "{0}", json!([spell()])),
            card("test.shrine", "Enchantment", "{0}", json!([free])),
            rock("test.rock", colorless()),
        ]);
        g.play("test.shrine", "NORMAL");
        g.play("test.rock", "NORMAL");
        g.begin("test.quick", "NORMAL");
        let state = |g: &Game| {
            [
                g.casts("test.reply"),
                g.offered("test.shrine", "go").is_some(),
                g.offered("test.rock", "make").is_some(),
            ]
        };
        assert_eq!(state(&g), [!split, !split, true], "{kind} {split}");
        g.answer(ChoiceResponse::PassPriority);
        assert_eq!(g.req().chooser, P2);
        let casts = |a: &ChoiceResponse| matches!(a, ChoiceResponse::InitiateCast { .. });
        assert_eq!(g.actions().iter().any(casts), !split, "the opponent");
        g.settle();
        assert_eq!(state(&g), [true; 3], "{kind} {split}: resolved");
    }
}

/// REQ-DSL-014, REQ-DSL-010; CR 702.50a: the rule that epic creates names the epic spell as its
/// own source; it prohibits its controller's later spells, not that object.
#[test]
fn req_dsl_014_epic_rule_prohibits_later_spells() {
    let epic = json!({"kind":"SPELL","abilityId":"run","effect":[
        {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
            {"type":"RULE","kind":"PROHIBITION","keyword":"EPIC","objects":{"ref":"SELF"},
                "players":{"ref":"CONTROLLER"},"action":"CAST"}]}]});
    let mut g = Game::new(vec![
        card("test.epic", "Sorcery", "{0}", json!([epic])),
        card("test.reply", "Instant", "{0}", json!([spell()])),
    ]);
    assert!(g.casts("test.reply"));
    g.play("test.epic", "NORMAL");
    assert!(!g.casts("test.reply"));
}
