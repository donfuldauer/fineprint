// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Players who left the game and teams that share a turn: history, turn order, static abilities
//! and durations (REQ-FMT-003, REQ-FMT-001, REQ-TURN-002, REQ-LAYER-001, REQ-DSL-003; CR 101.4,
//! 102.2, 102.3, 500.4, 514.2, 604.7, 800.4a, 800.4i, 800.4j, 800.4k, 805.4).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}
fn card(id: &str, ty: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
        f.subtypes = vec![];
    }
    f.mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    c.seal().unwrap()
}
fn spell(id: &str, ty: &str, targeted: bool, effect: Value) -> CardDefinitionDSL {
    let mut a = json!({"kind":"SPELL","abilityId":"s","effect":effect});
    if targeted {
        a["targets"] = json!([{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}]);
    }
    card(id, ty, "{0}", json!([a]))
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn all() -> Value {
    json!({"players":"ALL_PLAYERS"})
}
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn token(player: Value) -> Value {
    json!({"op":"CREATE_TOKEN","controller":player,"count":{"LITERAL":1},
        "inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],"power":2,"toughness":2}})
}
fn pump(duration: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[
        {"type":"CHAR","layer":"7c","affected":creatures(),
         "modification":{"op":"MODIFY_PT","power":2,"toughness":2}}]})
}

struct Table {
    e: RulesEngine,
    s: MatchSessionId,
    target: PlayerId,
}
impl Table {
    fn new(mode: &str, first: u64, cards: Vec<CardDefinitionDSL>) -> Self {
        let mut format = preset(mode).unwrap();
        format.banlist_ref = None;
        format.deck.min_main = 1;
        format.deck.max_main = None;
        format.deck.max_copies = 90;
        let n = u32::try_from(cards.len()).unwrap();
        // Every opening hand has each card; three cards stay in the library.
        format.starting_hand_size = n * 4 - 3;
        let list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 4)).collect();
        let mut config = config_with(format, vec![deck(&list); 4]);
        config.starting_player = Some(p(first));
        let mut e = RulesEngine::new();
        let r = e.register_card_definitions(cards);
        assert!(r.rejected.is_empty(), "{r:?}");
        let s = start(&mut e, config, 7);
        Table { e, s, target: p(2) }
    }
    fn state(&self) -> Value {
        json!(self.e.get_omniscient_state(self.s).unwrap())
    }
    fn req(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("running")
    }
    fn answer(&mut self, r: &PendingChoiceRequest, a: ChoiceResponse) {
        respond(&mut self.e, self.s, r.chooser, r.request_id, a)
            .unwrap_or_else(|e| panic!("{r:?}: {e:?}"));
    }
    fn auto(&mut self) {
        let r = self.req();
        let a = if matches!(r.payload, ChoicePayload::ChooseTargets { .. }) {
            ChoiceResponse::SelectTargets {
                targets: vec![vec![ChoiceTarget::Player(self.target)]],
            }
        } else {
            scripted_answer(&r)
        };
        self.answer(&r, a);
    }
    fn stack(&self) -> usize {
        self.state()["zones"]["stack"].as_array().unwrap().len()
    }
    fn offer(&self, seat: u64, id: &str) -> Option<ChoiceResponse> {
        let r = self.req();
        let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
            return None;
        };
        if r.chooser != p(seat) {
            return None;
        }
        let hand = self.state()["zones"]["hands"][format!("PLAYER_{seat}")].clone();
        let ids: Vec<_> = hand
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["cardDefId"] == id)
            .map(|o| o["objectId"].clone())
            .collect();
        actions
            .iter()
            .find(|a| {
                matches!(a, ChoiceResponse::InitiateCast { object, .. }
            if ids.contains(&json!(format!("OBJ_{}", object.get()))))
            })
            .cloned()
    }
    /// `seat` casts `id` when it can; stops with it on the stack.
    fn cast(&mut self, seat: u64, id: &str) {
        for _ in 0..300 {
            if let Some(a) = self.offer(seat, id) {
                let (r, n) = (self.req(), self.stack());
                self.answer(&r, a);
                while !matches!(self.req().payload, ChoicePayload::PriorityAction { .. }) {
                    self.auto();
                }
                assert_eq!(self.stack(), n + 1);
                return;
            }
            self.auto();
        }
        panic!("{id} never castable by {seat}");
    }
    fn settle(&mut self) {
        while self.stack() > 0
            || !matches!(self.req().payload, ChoicePayload::PriorityAction { .. })
        {
            self.auto();
        }
    }
    fn play(&mut self, seat: u64, id: &str) {
        self.cast(seat, id);
        self.settle();
    }
    /// The first priority of a precombat main phase in turn `n`.
    fn main_of(&mut self, n: u64) {
        for _ in 0..900 {
            let t = self.state()["turnInfo"].clone();
            assert!(
                t["turnNumber"].as_u64().unwrap() <= n,
                "passed turn {n}: {t}"
            );
            if t["turnNumber"] == n && t["phase"] == "PRECOMBAT_MAIN" {
                return;
            }
            self.auto();
        }
        panic!("turn {n}");
    }
    fn leave(&mut self, seat: u64) {
        self.e.concede(self.s, p(seat)).unwrap();
    }
    fn life(&self, seat: usize) -> i64 {
        self.state()["players"][seat - 1]["life"].as_i64().unwrap()
    }
    /// The powers of `seat`'s creatures.
    fn powers(&self, seat: u64) -> Vec<i64> {
        self.state()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["controllerId"] == format!("PLAYER_{seat}"))
            .filter_map(|o| o["evaluatedCharacteristics"]["power"].as_i64())
            .collect()
    }
}

fn lost(value: Value) -> Value {
    json!([{"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":value,"rhs":{"LITERAL":1}},
        "then":[{"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":5}}]}])
}
fn history(value: Value, amount: i64, leaver: Option<u64>) -> (i64, bool) {
    let mut t = Table::new(
        "multiplayer",
        1,
        vec![
            spell(
                "test.drain",
                "Sorcery",
                true,
                json!([{"op":"LOSE_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"LITERAL":amount}}]),
            ),
            spell("test.probe", "Sorcery", false, lost(value)),
            card(
                "test.show",
                "Sorcery",
                "{9}",
                json!([
            {"kind":"KEYWORD","abilityId":"k","keyword":"SPECTACLE","params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}},
            {"kind":"SPELL","abilityId":"s","effect":[{"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":1}}]}]),
            ),
        ],
    );
    while t.offer(1, "test.drain").is_none() {
        t.auto();
    }
    assert!(t.offer(1, "test.show").is_none(), "not before life is lost");
    t.play(1, "test.drain");
    if let Some(l) = leaver {
        t.leave(l);
    }
    while t.req().chooser != p(1) {
        t.auto();
    }
    let show = t.offer(1, "test.show").is_some();
    let before = t.life(1);
    t.play(1, "test.probe");
    (t.life(1) - before, show)
}
fn summed() -> Value {
    json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"}}}})
}
#[test]
fn history_of_opponents_who_are_still_there() {
    assert_eq!(history(summed(), 3, None), (5, true));
    assert_eq!(history(summed(), 3, Some(3)), (5, true));
}
#[test]
fn life_lost_by_an_opponent_who_conceded_counts() {
    assert_eq!(history(summed(), 3, Some(2)), (5, true));
}
#[test]
fn life_lost_by_an_opponent_who_lost_counts() {
    assert_eq!(history(summed(), 40, None), (5, true));
}
#[test]
fn greatest_life_loss_includes_an_opponent_who_left() {
    assert_eq!(
        history(json!({"MEMORY":"opponent.maxLifeLostThisTurn"}), 3, Some(2)).0,
        5
    );
}

fn sacrifice_order(leaver: Option<u64>) -> Vec<PlayerId> {
    let mut t = Table::new(
        "multiplayer",
        3,
        vec![
            spell(
                "test.fish",
                "Instant",
                false,
                json!([token(you()), token(you())]),
            ),
            spell(
                "test.edict",
                "Instant",
                false,
                json!([{"op":"SACRIFICE","player":all(),"selector":creatures(),"count":{"LITERAL":1}}]),
            ),
        ],
    );
    for seat in 1..=4 {
        t.play(seat, "test.fish");
    }
    t.cast(1, "test.edict");
    let v = t.state();
    assert_eq!(v["turnInfo"]["turnNumber"], 1);
    if let Some(l) = leaver {
        t.leave(l);
    }
    let mut out = vec![];
    while t.stack() > 0 || !matches!(t.req().payload, ChoicePayload::PriorityAction { .. }) {
        let r = t.req();
        if !matches!(r.payload, ChoicePayload::PriorityAction { .. }) {
            out.push(r.chooser);
        }
        t.auto();
    }
    out
}
#[test]
fn choices_start_at_the_active_player() {
    assert_eq!(sacrifice_order(None), [p(3), p(4), p(1), p(2)]);
    assert_eq!(sacrifice_order(Some(2)), [p(3), p(4), p(1)]);
}
#[test]
fn choices_start_after_the_active_player_who_left() {
    assert_eq!(sacrifice_order(Some(3)), [p(4), p(1), p(2)]);
}

fn static_power(value: Value, leaver: Option<u64>) -> (i64, i64) {
    let mut t = Table::new(
        "multiplayer",
        1,
        vec![
            card(
                "test.lord",
                "Creature",
                "{0}",
                json!([{"kind":"STATIC","abilityId":"s","effects":[
            {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
             "modification":{"op":"MODIFY_PT","power":value,"toughness":0}}]}]),
            ),
            spell(
                "test.gift",
                "Sorcery",
                true,
                json!([{"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"LITERAL":5}}]),
            ),
        ],
    );
    t.play(1, "test.gift");
    t.play(1, "test.lord");
    let before = t.powers(1)[0] - 2;
    if let Some(l) = leaver {
        t.leave(l);
    }
    (before, t.powers(1)[0] - 2)
}
#[test]
fn static_count_of_opponents_drops_who_left() {
    assert_eq!(
        static_power(json!({"MEMORY":"controller.opponents"}), None),
        (3, 3)
    );
    assert_eq!(
        static_power(json!({"MEMORY":"controller.opponents"}), Some(2)),
        (3, 2)
    );
}
#[test]
fn static_highest_life_drops_who_left() {
    assert_eq!(
        static_power(json!({"MEMORY":"opponent.highestLife"}), Some(3)),
        (25, 25)
    );
    assert_eq!(
        static_power(json!({"MEMORY":"opponent.highestLife"}), Some(2)),
        (25, 20)
    );
}

fn team_upkeep(seat: u64, duration: Value) -> Vec<i64> {
    let mut t = Table::new(
        "paired-teams",
        1,
        vec![
            spell("test.fish", "Sorcery", false, json!([token(you())])),
            spell("test.pump", "Sorcery", false, json!([pump(duration)])),
        ],
    );
    t.play(seat, "test.fish");
    t.play(seat, "test.pump");
    (1..=5)
        .map(|n| {
            t.main_of(n);
            t.powers(seat)[0]
        })
        .collect()
}
fn upkeep() -> Value {
    json!({"kind":"UNTIL","step":"UPKEEP","whose":you()})
}
#[test]
fn until_upkeep_of_the_first_member_ends() {
    assert_eq!(team_upkeep(1, upkeep()), [4, 4, 2, 2, 2]);
    assert_eq!(
        team_upkeep(2, json!({"kind":"UNTIL_YOUR_NEXT_TURN"})),
        [4, 4, 2, 2, 2]
    );
}
#[test]
fn until_upkeep_of_the_second_member_ends() {
    assert_eq!(team_upkeep(2, upkeep()), [4, 4, 2, 2, 2]);
}

fn departed_duration(duration: Value) -> Vec<i64> {
    let mut t = Table::new(
        "multiplayer",
        1,
        vec![
            spell("test.fish", "Instant", false, json!([token(you())])),
            spell("test.pump", "Instant", false, json!([pump(duration)])),
        ],
    );
    t.play(2, "test.fish");
    t.play(1, "test.pump");
    assert_eq!(t.state()["turnInfo"]["turnNumber"], 1);
    t.leave(1);
    let mut out = vec![t.powers(2)[0]];
    // Turn 1 was player 1's, whose next one would have come after turn 4.
    for n in 2..=8 {
        t.main_of(n);
        out.push(t.powers(2)[0]);
    }
    out
}
const ENDS: [i64; 8] = [4, 4, 4, 4, 2, 2, 2, 2];
#[test]
fn until_the_next_turn_of_who_left_ends() {
    assert_eq!(
        departed_duration(json!({"kind":"UNTIL_YOUR_NEXT_TURN"})),
        ENDS
    );
    assert_eq!(departed_duration(upkeep()), ENDS);
}
#[test]
fn until_the_end_of_the_next_turn_of_who_left_ends() {
    assert_eq!(
        departed_duration(json!({"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"})),
        ENDS
    );
}
#[test]
fn until_the_end_of_the_turn_that_its_player_left_ends() {
    let mut t = Table::new(
        "multiplayer",
        1,
        vec![
            spell("test.fish", "Instant", false, json!([token(you())])),
            spell(
                "test.pump",
                "Instant",
                false,
                json!([pump(json!({"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}))]),
            ),
        ],
    );
    t.play(2, "test.fish");
    t.play(1, "test.pump");
    t.main_of(5);
    t.leave(1);
    assert_eq!(t.powers(2), [4]);
    t.main_of(6);
    assert_eq!(t.powers(2), [2]);
}

/// The life that a card of `seat` gains by turn 4 from the fact `key`, read in `step`.
fn step_fact(seat: u64, key: &str, step: &str) -> i64 {
    let gain = json!([{"op":"GAIN_LIFE","player":you(),"amount":{"MEMORY":key}}]);
    let ask = if step == "MAIN" {
        spell("test.ask", "Sorcery", false, gain)
    } else {
        card(
            "test.ask",
            "Artifact",
            "{0}",
            json!([{"kind":"TRIGGERED","abilityId":"t",
                "trigger":{"mode":"PHASE_STEP","step":step,"whose":you()},"effect":gain}]),
        )
    };
    let mut t = Table::new("paired-teams", 1, vec![ask]);
    let before = t.life(1);
    t.play(seat, "test.ask");
    t.main_of(4);
    t.life(1) - before
}
#[test]
fn the_step_of_the_team_is_the_step_of_each_member() {
    for (key, step, gained) in [
        ("turn.controllerMain", "MAIN", 1),
        ("turn.controllerUpkeep", "UPKEEP", 1),
        ("turn.controllerDraw", "DRAW", 1),
        ("turn.controllerCombat", "BEGINNING_OF_COMBAT", 2),
        ("turn.controllerEnd", "END", 2),
    ] {
        let got = [1, 2].map(|seat| step_fact(seat, key, step));
        assert_eq!(got, [gained, gained], "{key}");
    }
}
