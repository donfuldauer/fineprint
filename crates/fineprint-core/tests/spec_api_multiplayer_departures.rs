// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-FMT-003, REQ-API-002, REQ-TEST-001. Interrupt actual four-seat decisions
//! and compare surviving players' observations across a save/load boundary.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_core::view::{HandEntryView, Viewer};
use fineprint_dsl::{
    card::CardDefinitionDSL,
    expr::{PlayerAttr, ReferenceAST, ValueExpressionAST},
    mana::ManaCostDSL,
};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const P3: PlayerId = PlayerId::new(3);
const P4: PlayerId = PlayerId::new(4);

struct Table {
    engine: RulesEngine,
    id: MatchSessionId,
    reload: bool,
}

impl Table {
    fn new(mode: &str, spell: Option<CardDefinitionDSL>, reload: bool) -> Self {
        Self::starting(mode, spell, reload, P1)
    }
    fn starting(
        mode: &str,
        spell: Option<CardDefinitionDSL>,
        reload: bool,
        active: PlayerId,
    ) -> Self {
        let mut format = preset(mode).expect("registered preset");
        format.banlist_ref = None;
        format.starting_life = 27;
        format.deck.max_copies = 60;
        let mut definitions = library();
        let mut decks = vec![deck(&[(ID_LAND_GREEN, 60)]); 4];
        if let Some(spell) = spell {
            format.starting_hand_size = 5;
            format.deck.min_main = 8;
            decks = vec![deck(&[(ID_LAND_GREEN, 8)]); 4];
            decks[0] = deck(&[(&spell.card_def_id, 4), (ID_GREEN_2_2, 4)]);
            definitions.push(spell);
        }
        if mode == "planechase" {
            let plane = def(include_str!(
                "../../../tests/fixtures/cards/layouts/plane_empty.json"
            ));
            for (i, seat) in decks.iter_mut().enumerate() {
                for j in 0..10 {
                    let mut d = plane.clone();
                    d.card_def_id = format!("test.plane_{i}_{j}");
                    d.faces[0].name = d.card_def_id.clone();
                    seat.command_zone.push(d.card_def_id.clone());
                    definitions.push(d.seal().unwrap());
                }
            }
        }
        let mut engine = RulesEngine::new();
        let r = engine.register_card_definitions(definitions);
        assert!(r.rejected.is_empty(), "{r:?}");
        let mut config = config_with(format, decks);
        config.starting_player = Some(active);
        let id = start(&mut engine, config, 478);
        let mut t = Self { engine, id, reload };
        t.until(|r| matches!(r.payload, ChoicePayload::PriorityAction { .. }));
        t
    }
    fn req(&self) -> PendingChoiceRequest {
        pending(&self.engine, self.id).expect("continuing game")
    }
    fn answer(&mut self, r: &PendingChoiceRequest, a: ChoiceResponse) {
        respond(&mut self.engine, self.id, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
    }
    fn until(&mut self, goal: impl Fn(&PendingChoiceRequest) -> bool) -> PendingChoiceRequest {
        for _ in 0..500 {
            let r = self.req();
            if goal(&r) {
                return r;
            }
            self.answer(&r, scripted_answer(&r));
        }
        panic!("decision not reached")
    }
    fn view(&self) -> Value {
        let view = self
            .engine
            .get_player_view(self.id, Viewer::Player(P4))
            .expect("surviving viewer");
        for (owner, hand) in &view.zones.hands {
            if owner != "PLAYER_4" {
                assert!(hand.iter().all(
                    |v| matches!(v,HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none())
                ));
            }
        }
        json!(view)
    }
    fn restore(&mut self) {
        if !self.reload {
            return;
        }
        let before = self.view();
        let req = self.req();
        let save = bytes(&self.engine, self.id);
        let mut engine = RulesEngine::new();
        self.id = engine.deserialize_state(&save).expect("resume");
        self.engine = engine;
        assert_eq!(self.req(), req);
        assert_eq!(self.view(), before);
    }
    fn leave(&mut self, p: PlayerId) {
        self.restore();
        self.engine
            .concede(self.id, p)
            .expect("nonterminal departure");
        assert_ne!(self.req().chooser, p);
        self.restore();
    }
    fn cast(&mut self) {
        let r=self.until(|r|r.chooser==P1 && matches!(&r.payload,ChoicePayload::PriorityAction{actions,..} if actions.iter().any(|a|matches!(a,ChoiceResponse::InitiateCast{..}))));
        let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
            unreachable!()
        };
        let a = actions
            .iter()
            .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            .unwrap();
        self.answer(&r, a.clone());
        for _ in 0..12 {
            let r = self.req();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. }) {
                assert!(!self.view()["zones"]["stack"].as_array().unwrap().is_empty());
                return;
            }
            let a = if let ChoicePayload::ChooseTargets { slots, .. } = &r.payload {
                ChoiceResponse::SelectTargets {
                    targets: [P2, P3]
                        .into_iter()
                        .take(slots.len())
                        .map(|p| vec![ChoiceTarget::Player(p)])
                        .collect(),
                }
            } else {
                scripted_answer(&r)
            };
            self.answer(&r, a);
        }
        panic!("cast did not finish")
    }
    fn resolve(&mut self) {
        for _ in 0..16 {
            let r = self.req();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && self.view()["zones"]["stack"] == json!([])
            {
                return;
            }
            self.answer(&r, scripted_answer(&r));
        }
        panic!("stack still occupied")
    }
    fn next_turn(&mut self, n: u64) {
        for _ in 0..500 {
            let r = self.req();
            if matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && self.view()["turnInfo"]["turnNumber"] == n
            {
                return;
            }
            self.answer(&r, scripted_answer(&r));
        }
        panic!("next turn not reached")
    }
}

fn spell(effect: Value, targeted: bool) -> CardDefinitionDSL {
    targeted_spell(effect, usize::from(targeted))
}
fn targeted_spell(effect: Value, count: usize) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = "test.departure_probe".into();
    let f = &mut d.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let mut a = json!({"kind":"SPELL","abilityId":"probe","effect":effect});
    if count > 0 {
        a["targets"] = Value::Array(
            (0..count)
                .map(|slot| json!({"slot":slot,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}))
                .collect(),
        );
    }
    f.abilities = vec![serde_json::from_value(a).expect("spell")];
    d.seal().unwrap()
}

fn token() -> Value {
    json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],"power":2,"toughness":2},"count":{"LITERAL":1}})
}

fn check(play: impl Fn(bool) -> Table) {
    let original = play(false);
    let restored = play(true);
    assert_eq!(original.req(), restored.req());
    assert_eq!(original.view(), restored.view());
    let hash = |t: &Table| {
        t.engine
            .get_player_view(t.id, Viewer::Player(P4))
            .unwrap()
            .state_hash
    };
    assert_eq!(hash(&original), hash(&restored));
}

// CR 800.4n
#[test]
fn req_fmt_003_ante_retains_physical_card() {
    check(|reload| {
        let mut t = Table::new("ante", None, reload);
        let before = t.view()["zones"]["ante"].clone();
        assert_eq!(before.as_array().unwrap().len(), 4);
        assert!(
            before
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["ownerId"] == "PLAYER_2")
        );
        t.leave(P2);
        step(&mut t.engine, t.id);
        assert_eq!(t.view()["zones"]["ante"], before);
        t
    });
}

// CR 800.4p
#[test]
fn req_fmt_003_planar_controller_successor() {
    check(|reload| {
        let mut t = Table::new("planechase", None, reload);
        let command = |t: &Table| t.view()["zones"]["command"].clone();
        assert_eq!(command(&t)[0]["controllerId"], "PLAYER_1");
        t.leave(P2);
        assert_eq!(command(&t)[0]["controllerId"], "PLAYER_1");
        t.leave(P1);
        assert_eq!(command(&t)[0]["controllerId"], "PLAYER_3");
        assert_eq!(t.req().chooser, P3);
        step(&mut t.engine, t.id);
        t
    });
}

// CR 800.4e
#[test]
fn req_fmt_003_departing_defender() {
    for lost in [P3, P2] {
        check(|reload| {
            let mut t = Table::starting(
                "multiplayer",
                Some(spell(json!([token()]), false)),
                reload,
                P4,
            );
            t.cast();
            t.resolve();
            let defender = ChoiceTarget::Player(P2);
            let r = t.until(|r| {
                r.chooser == P1
                    && matches!(&r.payload,ChoicePayload::DeclareAttackers{attackers,..}
 if attackers.iter().any(|(_,ts)|ts.contains(&defender)))
            });
            let ChoicePayload::DeclareAttackers { attackers, .. } = &r.payload else {
                unreachable!()
            };
            t.answer(
                &r,
                ChoiceResponse::SubmitAttackers {
                    attacks: vec![(attackers[0].0, defender)],
                },
            );
            t.leave(lost);
            t.next_turn(3);
            let view = t.view();
            for p in view["players"].as_array().unwrap() {
                if p["playerId"] == "PLAYER_2" && lost == P3 {
                    assert_eq!(p["life"], 25)
                } else {
                    assert_eq!(p["life"], 27)
                }
            }
            t
        });
    }
}

// CR 800.4c. P1 owns the creature. It enters under P2, then P1 borrows it.
#[test]
fn req_fmt_003_default_controller_gone() {
    let script = json!([
    {"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE","count":{"LITERAL":1}},"toZone":"BATTLEFIELD","underControlOf":{"ref":"TARGET","slot":0}},
    {"op":"GAIN_CONTROL","objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"duration":{"kind":"UNTIL_END_OF_TURN"},"player":{"ref":"CONTROLLER"}}
    ]);
    for lost in [P3, P2] {
        check(|reload| {
            let mut t = Table::new("multiplayer", Some(spell(script.clone(), true)), reload);
            t.cast();
            t.resolve();
            let board = |t: &Table| t.view()["zones"]["battlefield"].clone();
            assert_eq!(board(&t)[0]["controllerId"], "PLAYER_1");
            t.leave(lost);
            assert_eq!(board(&t)[0]["controllerId"], "PLAYER_1");
            t.next_turn(2);
            if lost == P2 {
                assert_eq!(board(&t), json!([]));
                assert_eq!(t.view()["zones"]["exile"][0]["cardDefId"], ID_GREEN_2_2);
            } else {
                assert_eq!(board(&t)[0]["controllerId"], "PLAYER_2")
            }
            t
        });
    }
}

fn unpaid(extra: Value, lost: PlayerId, reload: bool) -> Table {
    let script = json!([{"op":"UNLESS","payer":{"ref":"TARGET","slot":0},"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}],"body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}},extra]}]);
    let mut t = Table::new("multiplayer", Some(spell(script, true)), reload);
    t.cast();
    let r = t.until(|r| !matches!(r.payload, ChoicePayload::PriorityAction { .. }));
    assert_eq!(r.chooser, P2);
    assert!(
        matches!(
            r.default_on_timeout,
            ChoiceResponse::DeclineOptionalPayment | ChoiceResponse::No
        ),
        "{r:?}"
    );
    t.leave(lost);
    if lost == P3 {
        let req = t.req();
        assert_eq!(req.chooser, P2);
        t.answer(&req, req.default_on_timeout.clone());
    } else {
        assert!(
            matches!(t.req().payload, ChoicePayload::PriorityAction { .. }),
            "payment must not transfer"
        );
    }
    t.resolve();
    t
}

// CR 800.4b, CR 800.4f. The second seat leaves mid-resolution after targets were checked.
#[test]
fn req_fmt_003_absent_payer_and_token_recipient() {
    let mut create = token();
    create["controller"] = json!({"ref":"TARGET","slot":0});
    for lost in [P3, P2] {
        check(|reload| {
            let t = unpaid(create.clone(), lost, reload);
            let v = t.view();
            assert_eq!(v["players"][0]["life"], 28);
            if lost == P2 {
                assert_eq!(v["zones"]["battlefield"], json!([]))
            } else {
                assert_eq!(v["zones"]["battlefield"][0]["controllerId"], "PLAYER_2")
            }
            t
        });
    }
}

// CR 800.4i. The second seat's five-card hand is removed on concession.
// Count its last size instead of the post-departure empty hand.
#[test]
fn req_fmt_003_last_known_hand_size() {
    let n = ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Target { slot: 0 },
        attr: PlayerAttr::HandSize,
    };
    let read = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":n});
    for lost in [P3, P2] {
        check(|reload| {
            let t = unpaid(read.clone(), lost, reload);
            assert_eq!(t.view()["players"][0]["life"], 33);
            t
        });
    }
}

// CR 800.4j. Both losses occur at the same check after a single spell resolves.
#[test]
fn req_fmt_003_simultaneous_losses() {
    check(|reload| {
        let loss = |slot: u32| json!({"op":"LOSE_LIFE","player":{"ref":"TARGET","slot":slot},"amount":{"LITERAL":27}});
        let mut t = Table::new(
            "multiplayer",
            Some(targeted_spell(json!([loss(0), loss(1)]), 2)),
            reload,
        );
        t.cast();
        t.restore();
        t.resolve();
        t.restore();
        assert_eq!(t.req().chooser, P1);
        step(&mut t.engine, t.id);
        assert_eq!(t.req().chooser, P4);
        t
    });
}
