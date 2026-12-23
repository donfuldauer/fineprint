// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014, REQ-TURN-001: an exertion ends in the next untap step of the player who exerted
//! the permanent, also when nothing else untaps in it (CR 701.43a, 502.3), through the public API.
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
    c.seal().unwrap()
}

fn subject(abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", abilities)
}

/// A triggered ability on `kind` of the objects `of`.
fn trigger(id: &str, kind: &str, of: Value, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,"effect":effect,
        "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":of}}})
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
    fn board(&self) -> Vec<Value> {
        self.view()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .clone()
    }
    /// The first permanent of the card `id`.
    fn permanent(&self, id: &str) -> Value {
        self.board()
            .into_iter()
            .find(|c| c["cardDefId"] == id)
            .unwrap_or_else(|| panic!("no {id}: {:#?}", self.board()))
    }
}

/// CR 701.43a: an exerted creature stays tapped in its controller's next untap step only.
fn exert(others: usize) {
    let exert = trigger(
        "exert",
        "ATTACKS",
        json!({"ref":"SELF"}),
        json!([
        {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL","step":"UPKEEP","whose":{"ref":"CONTROLLER"}},
         "effects":[{"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"untaps":false}]}]),
    );
    let mut g = Game::new(
        vec![subject(json!([exert])), card(OTHER, "Creature", json!([]))],
        vec![],
    );
    g.play(SUBJECT);
    if others > 0 {
        g.play(OTHER);
    }
    let p = ChoiceTarget::Player(P2);
    g.declare(&vec![p; 1 + others]);
    g.settle();
    let mut tapped = vec![g.permanent(SUBJECT)["status"]["tapped"].clone()];
    let mut marks = vec![];
    for _ in 0..3 {
        g.main(P2);
        g.main(P1);
        let c = g.permanent(SUBJECT);
        tapped.push(c["status"]["tapped"].clone());
        marks.push(c["designations"].clone());
    }
    assert_eq!(tapped, [true, true, false, false], "{marks:?}");
}
#[test]
fn req_dsl_014_exertion_ends_beside_another_untapping_permanent() {
    exert(1);
}
/// The untap step has nothing to untap, but it is an actual untap step.
#[test]
fn req_dsl_014_exertion_of_the_only_tapped_permanent_ends() {
    exert(0);
}
