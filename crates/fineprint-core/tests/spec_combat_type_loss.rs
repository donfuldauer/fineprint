// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TURN-002: a permanent that loses the card type its place in combat needs is removed from
//! combat and does not return when it regains the type (CR 506.4, 506.4c), through the public API.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const SUBJECT: &str = "test.subject";
const OTHER: &str = "test.other";
const LUMINARY: &str = "test.luminary";

/// A free 2/2 creature with haste, or a free card of another type, with `abilities`.
fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.subtypes = vec![];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    if ty == "Creature" {
        f.abilities.push(
            serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"}))
                .unwrap(),
        );
    } else {
        f.power = None;
        f.toughness = None;
    }
    if ty == "Luminary" {
        f.loyalty = Some(5);
    }
    if ty == "Battle" {
        f.defense = Some(5);
    }
    c.seal().unwrap()
}

fn subject(abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", abilities)
}

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
}

impl Game {
    /// Two players at 20 life. P1 starts, with `mine` in hand; P2 has `theirs`.
    fn new(mine: Vec<CardDefinitionDSL>, theirs: Vec<CardDefinitionDSL>) -> Self {
        let mut f = preset("core-duel").unwrap();
        f.banlist_ref = None;
        f.starting_life = 20;
        f.starting_hand_size = 7;
        f.deck.max_copies = 60;
        f.deck.min_main = 8;
        f.deck.max_main = None;
        let list = |cards: &[CardDefinitionDSL]| {
            let n = u32::try_from(16 / cards.len().max(1)).unwrap();
            if cards.is_empty() {
                deck(&[(ID_LAND_GREEN, 12)])
            } else {
                let ids: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), n)).collect();
                deck(&ids)
            }
        };
        let mut decks = vec![list(&[]); 2];
        decks[0] = list(&mine);
        decks[1] = list(&theirs);
        let mut e = RulesEngine::new();
        let mut defs = library();
        defs.extend(mine);
        defs.extend(theirs);
        let r = e.register_card_definitions(defs);
        assert!(r.rejected.is_empty(), "{r:?}");
        let mut config = config_with(f, decks);
        config.starting_player = Some(P1);
        let s = start(&mut e, config, 7);
        let mut g = Game { e, s };
        g.main(P1);
        g
    }
    fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    fn request(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("a decision is pending")
    }
    fn answer(&mut self, a: ChoiceResponse) {
        let r = self.request();
        if let Err(e) = respond(&mut self.e, self.s, r.chooser, r.request_id, a.clone()) {
            panic!("{e:?} for {a:?} to {r:#?}");
        }
    }
    /// Accepts optional effects and payments, and otherwise gives the default answer.
    fn auto(&mut self) {
        let r = self.request();
        let a = if r.validate(&ChoiceResponse::Yes).is_ok() {
            ChoiceResponse::Yes
        } else if let ChoicePayload::PayManaAndCosts {
            auto_pay,
            mana_abilities,
            ..
        } = &r.payload
        {
            ChoiceResponse::PayCosts {
                auto_pay: *auto_pay,
                methods: vec![],
                mana_abilities: if *auto_pay {
                    vec![]
                } else {
                    mana_abilities.iter().take(1).cloned().collect()
                },
            }
        } else {
            scripted_answer(&r)
        };
        self.answer(a);
    }
    fn until(&mut self, goal: impl Fn(&PendingChoiceRequest, &Value) -> bool) {
        for _ in 0..300 {
            if goal(&self.request(), &self.view()) {
                return;
            }
            self.auto();
        }
        panic!("goal not reached: {:#?}", self.request());
    }
    /// The next priority of `p` in its own precombat main phase.
    fn main(&mut self, p: PlayerId) {
        let active = json!(format!("PLAYER_{}", p.get()));
        self.until(|r, v| {
            r.chooser == p
                && matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && v["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
                && v["turnInfo"]["activePlayerId"] == active
        });
    }
    /// The next priority with an empty stack.
    fn settle(&mut self) {
        self.until(|r, v| {
            matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && v["zones"]["stack"] == json!([])
        });
    }
    /// The player with priority plays their first card `id` in hand.
    fn play(&mut self, id: &str) {
        let r = self.request();
        let v = json!(
            self.e
                .get_player_view(self.s, Viewer::Player(r.chooser))
                .unwrap()
        );
        let hand = v["zones"]["hands"][format!("PLAYER_{}", r.chooser.get())]
            .as_array()
            .unwrap()
            .clone();
        let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
            panic!("{r:?}")
        };
        let action = actions
            .iter()
            .find(|a| match a {
                ChoiceResponse::InitiateCast { object, .. }
                | ChoiceResponse::PlayLand { object, .. } => hand.iter().any(|c| {
                    c["cardDefId"] == id && c["objectId"] == format!("OBJ_{}", object.get())
                }),
                _ => false,
            })
            .unwrap_or_else(|| panic!("{id} not playable: {actions:?} {hand:?}"))
            .clone();
        self.answer(action);
        self.settle();
    }
    /// Moves to the declaration of attackers and attacks with the nth creature per target.
    fn declare(&mut self, targets: &[ChoiceTarget]) {
        self.until(|r, _| matches!(r.payload, ChoicePayload::DeclareAttackers { .. }));
        let ChoicePayload::DeclareAttackers { attackers, .. } = self.request().payload else {
            unreachable!()
        };
        self.answer(ChoiceResponse::SubmitAttackers {
            attacks: attackers
                .iter()
                .zip(targets)
                .map(|((id, _), t)| (*id, *t))
                .collect(),
        });
    }
    fn attack(&mut self, p: PlayerId) {
        self.declare(&[ChoiceTarget::Player(p)]);
        self.settle();
        assert_eq!(self.view()["turnInfo"]["step"], "DECLARE_ATTACKERS");
    }
    fn after_combat(&mut self) {
        self.until(|r, v| {
            v["turnInfo"]["phase"] == "POSTCOMBAT_MAIN"
                && matches!(r.payload, ChoicePayload::PriorityAction { .. })
        });
    }
    fn board(&self) -> Vec<Value> {
        self.view()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .clone()
    }
    fn life(&self) -> Vec<i64> {
        self.view()["players"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["life"].as_i64().unwrap())
            .collect()
    }
    /// The first permanent of the card `id`.
    fn permanent(&self, id: &str) -> Value {
        self.board()
            .into_iter()
            .find(|c| c["cardDefId"] == id)
            .unwrap_or_else(|| panic!("no {id}: {:#?}", self.board()))
    }
}

/// P2 controls a permanent of type `ty` and P1 has priority in their next main phase.
fn against(ty: &str, mine: Vec<CardDefinitionDSL>) -> (Game, ChoiceTarget) {
    let mut g = Game::new(mine, vec![card(LUMINARY, ty, json!([]))]);
    g.main(P2);
    g.play(LUMINARY);
    g.main(P1);
    let id = g.permanent(LUMINARY)["objectId"].as_str().unwrap()[4..]
        .parse()
        .unwrap();
    (
        g,
        ChoiceTarget::Object(fineprint_base::ids::ObjectId::new(id)),
    )
}

/// The player with priority activates ability `name`.
fn activate(g: &mut Game, name: &str) {
    let r = g.request();
    let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
        panic!("{r:?}")
    };
    let a = actions
        .iter()
        .find(|a| json!(a).to_string().contains(&format!("\"{name}\"")))
        .unwrap_or_else(|| panic!("no {name}: {actions:?}"))
        .clone();
    g.answer(a);
    g.settle();
}
fn retype(id: &str, of: Value, modification: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[
        {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[
            {"type":"CHAR","layer":"4","affected":of,"modification":modification}]}]})
}
/// CR 506.4: an attacker that stops being a creature leaves combat, also if it is one again.
#[test]
fn req_turn_002_attacker_that_stops_being_a_creature() {
    let me = json!({"ref":"SELF"});
    let mut g = Game::new(
        vec![subject(json!([
            retype(
                "off",
                me.clone(),
                json!({"op":"SET_TYPES","cardTypes":["Artifact"]})
            ),
            retype("on", me, json!({"op":"ADD_TYPES","cardTypes":["Creature"]}))
        ]))],
        vec![],
    );
    g.play(SUBJECT);
    g.attack(P2);
    activate(&mut g, "off");
    let off = g.permanent(SUBJECT);
    assert!(
        !off["evaluatedCharacteristics"]["cardTypes"]
            .to_string()
            .contains("Creature"),
        "{off:#}"
    );
    let first = off["combatState"].clone();
    activate(&mut g, "on");
    let second = g.permanent(SUBJECT)["combatState"].clone();
    g.after_combat();
    assert_eq!(
        (
            first["attacking"].clone(),
            second["attacking"].clone(),
            g.life()
        ),
        (Value::Null, Value::Null, vec![18, 20])
    );
}
/// CR 506.4, 506.4c: an attacked planeswalker that stops being one is removed from combat.
#[test]
fn req_turn_002_attacked_luminary_that_stops_being_one() {
    let (mut g, target) = against(
        "Luminary",
        vec![subject(json!([retype(
            "fade",
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}),
            json!({"op":"SET_TYPES","cardTypes":["Land"]})
        )]))],
    );
    g.play(SUBJECT);
    g.declare(&[target]);
    g.settle();
    activate(&mut g, "fade");
    let l = g.permanent(LUMINARY);
    assert!(
        !l["evaluatedCharacteristics"]["cardTypes"]
            .to_string()
            .contains("Luminary"),
        "{l:#}"
    );
    assert_eq!(g.permanent(SUBJECT)["combatState"]["attacking"], "REMOVED");
}
/// CR 506.4c: the same for an attacked battle.
#[test]
fn req_turn_002_attacked_battle_that_stops_being_one() {
    let (mut g, target) = against(
        "Battle",
        vec![subject(json!([retype(
            "fade",
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Battle"}}),
            json!({"op":"SET_TYPES","cardTypes":["Land"]})
        )]))],
    );
    g.play(SUBJECT);
    g.declare(&[target]);
    g.settle();
    assert_ne!(g.permanent(SUBJECT)["combatState"]["attacking"], "REMOVED");
    activate(&mut g, "fade");
    assert_eq!(g.permanent(SUBJECT)["combatState"]["attacking"], "REMOVED");
}
/// CR 506.4: a blocker that stops being a creature leaves combat, also if it is one again. The
/// attacker stays blocked (CR 509.1h).
#[test]
fn req_turn_002_blocker_that_stops_being_a_creature() {
    let me = json!({"ref":"SELF"});
    let blocker = json!([
        retype(
            "off",
            me.clone(),
            json!({"op":"SET_TYPES","cardTypes":["Artifact"]})
        ),
        retype("on", me, json!({"op":"ADD_TYPES","cardTypes":["Creature"]}))
    ]);
    let mut g = Game::new(
        vec![subject(json!([]))],
        vec![card(OTHER, "Creature", blocker)],
    );
    g.main(P2);
    g.play(OTHER);
    g.main(P1);
    g.play(SUBJECT);
    g.attack(P2);
    g.until(|r, _| matches!(r.payload, ChoicePayload::DeclareBlockers { .. }));
    let id = |v: Value| {
        let id = v["objectId"].as_str().unwrap()[4..].parse().unwrap();
        fineprint_base::ids::ObjectId::new(id)
    };
    let blocks = vec![(id(g.permanent(OTHER)), vec![id(g.permanent(SUBJECT))])];
    g.answer(ChoiceResponse::SubmitBlockers { blocks });
    g.settle();
    assert_ne!(g.permanent(OTHER)["combatState"]["blocking"], json!([]));
    for ability in ["off", "on"] {
        g.until(|r, _| {
            r.chooser == P2 && matches!(r.payload, ChoicePayload::PriorityAction { .. })
        });
        activate(&mut g, ability);
    }
    assert_eq!(g.view()["turnInfo"]["step"], "DECLARE_BLOCKERS");
    assert_eq!(g.permanent(OTHER)["combatState"]["blocking"], json!([]));
    assert_eq!(g.permanent(SUBJECT)["combatState"]["blocked"], true);
    g.after_combat();
    // Both 2/2 creatures survive and no damage reaches the player, who paid 2 life.
    g.permanent(SUBJECT);
    g.permanent(OTHER);
    assert_eq!(g.life(), [20, 18]);
}
/// CR 506.4: an attacking creature that becomes a battle leaves combat.
#[test]
fn req_turn_002_attacker_that_becomes_a_battle() {
    let me = json!({"ref":"SELF"});
    let mut turn = retype(
        "turn",
        me.clone(),
        json!({"op":"ADD_TYPES","cardTypes":["Battle"]}),
    );
    turn["effect"].as_array_mut().unwrap().insert(
        0,
        json!({"op":"PUT_COUNTERS","objects":me,"kind":"defense","count":{"LITERAL":4}}),
    );
    let mut g = Game::new(vec![subject(json!([turn]))], vec![]);
    g.play(SUBJECT);
    g.attack(P2);
    activate(&mut g, "turn");
    let permanent = g.permanent(SUBJECT);
    let types = permanent["evaluatedCharacteristics"]["cardTypes"].to_string();
    assert!(
        types.contains("CREATURE") && types.contains("BATTLE"),
        "{types}"
    );
    let state = permanent["combatState"].clone();
    g.after_combat();
    assert_eq!(
        (state["attacking"].clone(), g.life()),
        (Value::Null, vec![19, 20])
    );
}
