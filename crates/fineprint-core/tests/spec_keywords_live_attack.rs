// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword abilities resolved in live games through the public API (REQ-DSL-014, REQ-API-001):
//! creatures put onto the battlefield attacking (CR 508.4) and the results of attack and cast
//! triggers. Synthetic cards only.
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
const P3: PlayerId = PlayerId::new(3);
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
    c.seal().unwrap()
}

fn subject(abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", abilities)
}

fn keyword(k: &str) -> Value {
    json!({"kind":"KEYWORD","abilityId":k,"keyword":k})
}

fn mobilize(n: u32) -> Value {
    json!({"kind":"KEYWORD","abilityId":"mobilize","keyword":"MOBILIZE","params":{"n":n}})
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
    /// `seats` players at 20 life. P1 starts, with `mine` in hand; P2 has `theirs`.
    fn new(seats: usize, mine: Vec<CardDefinitionDSL>, theirs: Vec<CardDefinitionDSL>) -> Self {
        let mut f = preset(if seats == 2 {
            "core-duel"
        } else {
            "multiplayer"
        })
        .unwrap();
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
        let mut decks = vec![list(&[]); seats];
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
    fn tokens(&self) -> Vec<Value> {
        self.board()
            .into_iter()
            .filter(|c| {
                let id = c["cardDefId"].as_str().unwrap();
                ![SUBJECT, OTHER, LUMINARY, ID_LAND_GREEN].contains(&id)
            })
            .collect()
    }
    /// What each token attacks, sorted.
    fn token_attacks(&self) -> Vec<Value> {
        let mut out: Vec<_> = self
            .tokens()
            .iter()
            .map(|t| t["combatState"]["attacking"].clone())
            .collect();
        out.sort_by_key(ToString::to_string);
        out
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

/// P2 controls a luminary and P1 has priority in their next main phase.
fn against_luminary(mine: Vec<CardDefinitionDSL>) -> (Game, ChoiceTarget) {
    let mut g = Game::new(2, mine, vec![card(LUMINARY, "Luminary", json!([]))]);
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

/// REQ-DSL-014, CR 702.181a, 508.4, 508.4d: mobilize's tokens enter tapped, attacking and
/// unblocked, deal combat damage, and are sacrificed at the beginning of the next end step.
#[test]
fn req_dsl_014_mobilize_tokens_enter_tapped_and_attacking() {
    let mut g = Game::new(2, vec![subject(json!([mobilize(2)]))], vec![]);
    g.play(SUBJECT);
    g.attack(P2);
    assert_eq!(g.token_attacks(), ["PLAYER_2", "PLAYER_2"]);
    for t in g.tokens() {
        assert_eq!(t["status"]["tapped"], true, "{t:#}");
        assert_eq!(t["combatState"]["blocked"], false);
    }
    g.after_combat();
    assert_eq!(g.life(), [20, 16], "2 from the attacker, 1 from each token");
    assert_eq!(g.tokens().len(), 2);
    g.main(P2);
    assert!(g.tokens().is_empty(), "{:#?}", g.tokens());
}

/// REQ-DSL-014, CR 508.4: a creature put onto the battlefield attacking never attacked, so an
/// ability that triggers on attacking creatures triggers for the declared one only.
#[test]
fn req_dsl_014_creatures_entering_attacking_do_not_trigger_attacks() {
    let watch = trigger(
        "watch",
        "ATTACKS",
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
        json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]),
    );
    let mut g = Game::new(2, vec![subject(json!([mobilize(3), watch]))], vec![]);
    g.play(SUBJECT);
    g.attack(P2);
    assert_eq!(g.tokens().len(), 3);
    assert_eq!(g.life(), [21, 20]);
}

/// REQ-DSL-014, CR 508.4: the controller chooses separately for each token which player or
/// planeswalker it attacks.
#[test]
fn req_dsl_014_controller_chooses_what_each_entering_attacker_attacks() {
    let (mut g, luminary) = against_luminary(vec![subject(json!([mobilize(2)]))]);
    g.play(SUBJECT);
    g.declare(&[ChoiceTarget::Player(P2)]);
    for target in [luminary, ChoiceTarget::Player(P2)] {
        g.until(|r, _| matches!(r.payload, ChoicePayload::ChooseTargets { .. }));
        let r = g.request();
        assert_eq!((r.chooser, r.reason.cr.as_str()), (P1, "CR 508.4"));
        let ChoicePayload::ChooseTargets { slots, .. } = &r.payload else {
            unreachable!()
        };
        assert_eq!(slots[0].legal, [ChoiceTarget::Player(P2), luminary]);
        g.answer(ChoiceResponse::SelectTargets {
            targets: vec![vec![target]],
        });
    }
    g.settle();
    let object = g.permanent(LUMINARY)["objectId"].clone();
    assert_eq!(g.token_attacks(), [object, json!("PLAYER_2")]);
    g.after_combat();
    assert_eq!(g.life(), [20, 17]);
}

/// REQ-DSL-010, CR 508.4: outside a combat phase the token enters without attacking.
#[test]
fn req_dsl_010_token_made_outside_combat_is_not_attacking() {
    let make = trigger(
        "make",
        "ENTERS",
        json!({"ref":"SELF"}),
        json!([{"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"power":1,"toughness":1},
            "count":{"LITERAL":1},"modifiers":{"tapped":true,"attacking":true}}]),
    );
    let mut g = Game::new(2, vec![subject(json!([make]))], vec![]);
    g.play(SUBJECT);
    assert_eq!(g.token_attacks(), [Value::Null]);
}

/// Attacks P2 in a game of `seats` and answers `yes` in turn to each question about a token.
fn myriad(seats: usize, abilities: Value, yes: &[bool]) -> Game {
    let mut g = Game::new(seats, vec![subject(abilities)], vec![]);
    g.play(SUBJECT);
    g.declare(&[ChoiceTarget::Player(P2)]);
    for &y in yes {
        g.until(|r, _| r.validate(&ChoiceResponse::Yes).is_ok());
        g.answer(if y {
            ChoiceResponse::Yes
        } else {
            ChoiceResponse::No
        });
    }
    g.until(|r, v| {
        assert!(r.validate(&ChoiceResponse::Yes).is_err(), "asked again");
        matches!(r.payload, ChoicePayload::PriorityAction { .. })
            && v["zones"]["stack"] == json!([])
    });
    g
}

/// REQ-DSL-014, CR 702.116a: one optional tapped copy attacks each opponent other than the
/// defending player, and all of them are exiled at end of combat.
#[test]
fn req_dsl_014_myriad_copies_attack_each_other_opponent() {
    let mut g = myriad(4, json!([keyword("MYRIAD")]), &[true, true]);
    assert_eq!(g.token_attacks(), ["PLAYER_3", "PLAYER_4"]);
    assert!(g.tokens().iter().all(|t| t["status"]["tapped"] == true));
    g.after_combat();
    assert_eq!(g.life(), [20, 18, 18, 18]);
    assert!(g.tokens().is_empty(), "{:#?}", g.tokens());
    let exiled = g.view()["zones"]["exile"].to_string();
    assert!(
        !exiled.contains("inline."),
        "tokens cease to exist: {exiled}"
    );
}

/// REQ-DSL-014, CR 702.116a: the controller may decline each token separately. With no other
/// opponent nothing is asked and nothing is created.
#[test]
fn req_dsl_014_myriad_is_optional_for_each_opponent() {
    let g = myriad(4, json!([keyword("MYRIAD")]), &[false, true]);
    assert_eq!(g.token_attacks(), ["PLAYER_4"]);
    let g = myriad(2, json!([keyword("MYRIAD")]), &[]);
    assert!(g.tokens().is_empty());
}

/// REQ-DSL-014, CR 702.116b: each instance creates its own tokens, and all are exiled.
#[test]
fn req_dsl_014_each_myriad_instance_exiles_its_tokens() {
    let second = json!({"kind":"KEYWORD","abilityId":"second","keyword":"MYRIAD"});
    let mut g = myriad(3, json!([keyword("MYRIAD"), second]), &[true, true]);
    assert_eq!(g.token_attacks(), ["PLAYER_3", "PLAYER_3"]);
    g.after_combat();
    assert!(g.tokens().is_empty(), "{:#?}", g.tokens());
}

/// REQ-DSL-010, CR 508.5: `exceptDefendingPlayer` creates no token for the player the source
/// attacks, in any loop over players.
#[test]
fn req_dsl_010_copy_token_excepts_the_defending_player() {
    let copies = trigger(
        "copies",
        "ATTACKS",
        json!({"ref":"SELF"}),
        json!([{"op":"FOR_EACH","iterator":{"ref":"EACH_OPPONENT"},"bind":"$lifePlayer","body":[
            {"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":
                {"attacking":"$lifePlayer","exceptDefendingPlayer":true}}]}]),
    );
    let mut g = Game::new(3, vec![subject(json!([copies]))], vec![]);
    g.play(SUBJECT);
    g.attack(P2);
    assert_eq!(g.token_attacks(), ["PLAYER_3"]);
}

/// Pays for extort in a game of `seats` where P2 controls `theirs`, and returns the life totals.
fn extort(seats: usize, theirs: Vec<CardDefinitionDSL>) -> Vec<i64> {
    let mut land: Value = serde_json::from_str(LAND_GREEN).unwrap();
    land["cardDefId"] = json!(OTHER);
    let land = land.to_string().replace("{G}", "{W}");
    let mut land: CardDefinitionDSL = serde_json::from_str(&land).unwrap();
    land.faces[0].name = OTHER.into();
    let mine = vec![subject(json!([keyword("EXTORT")])), land.seal().unwrap()];
    let id = theirs.first().map(|c| c.card_def_id.clone());
    let mut g = Game::new(seats, mine, theirs);
    if let Some(id) = id {
        g.main(P2);
        g.play(&id);
        g.main(P1);
    }
    g.play(OTHER);
    g.play(SUBJECT);
    assert_eq!(
        g.life(),
        vec![20; seats],
        "the first one doesn't see itself cast"
    );
    g.play(SUBJECT);
    g.life()
}

/// REQ-DSL-014, CR 702.101a: each opponent loses 1 life and the controller gains the total
/// life lost this way.
#[test]
fn req_dsl_014_extort_gains_the_total_life_lost() {
    assert_eq!(extort(2, vec![]), [21, 19]);
    assert_eq!(extort(4, vec![]), [23, 19, 19, 19]);
}

/// REQ-DSL-014, CR 702.101a, 119.8: a player who can't lose life adds nothing to the gain.
#[test]
fn req_dsl_014_extort_counts_only_life_actually_lost() {
    let shield = json!([{"kind":"STATIC","abilityId":"shield","effects":[{
        "type":"RULE","kind":"LIFE_RULE","action":"CANT_LOSE_LIFE","players":{"ref":"CONTROLLER"}}]}]);
    let life = extort(3, vec![card(LUMINARY, "Enchantment", shield)]);
    assert_eq!(life, [21, 20, 19]);
}

fn power(g: &Game) -> Value {
    g.permanent(SUBJECT)["evaluatedCharacteristics"]["power"].clone()
}

/// REQ-DSL-014, CR 702.105a: dethrone puts one counter when the attacked player has the most
/// life or is tied for it.
#[test]
fn req_dsl_014_dethrone_needs_the_player_with_the_most_life() {
    for (seats, gains, counters) in [(2, 0, json!(1)), (2, 1, Value::Null), (3, 0, json!(1))] {
        let gain = trigger(
            "gain",
            "ENTERS",
            json!({"ref":"SELF"}),
            json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":gains}}]),
        );
        let abilities = json!([keyword("DETHRONE"), gain]);
        let mut g = Game::new(seats, vec![subject(abilities)], vec![]);
        g.play(SUBJECT);
        g.attack(P2);
        assert_eq!(g.permanent(SUBJECT)["counters"]["+1/+1"], counters);
    }
}

/// REQ-DSL-014, CR 702.105a: attacking a planeswalker isn't attacking its controller.
#[test]
fn req_dsl_014_dethrone_ignores_attacks_on_planeswalkers() {
    let (mut g, luminary) = against_luminary(vec![subject(json!([keyword("DETHRONE")]))]);
    g.play(SUBJECT);
    g.declare(&[luminary]);
    g.settle();
    assert_eq!(power(&g), json!(2));
}

/// REQ-DSL-014, CR 702.121a: melee counts each opponent attacked with a creature this combat,
/// once each, whichever creature attacked them.
#[test]
fn req_dsl_014_melee_counts_the_opponents_attacked() {
    let mine = || {
        vec![
            subject(json!([keyword("MELEE")])),
            card(OTHER, "Creature", json!([])),
        ]
    };
    for (others, bonus) in [(vec![], 1), (vec![P2], 1), (vec![P3], 2), (vec![P3, P2], 2)] {
        let mut g = Game::new(4, mine(), vec![]);
        g.play(SUBJECT);
        let mut targets = vec![ChoiceTarget::Player(P2)];
        for p in others {
            g.play(OTHER);
            targets.push(ChoiceTarget::Player(p));
        }
        g.declare(&targets);
        g.settle();
        assert_eq!(power(&g), json!(2 + bonus));
        g.main(P2);
        assert_eq!(power(&g), json!(2), "until end of turn");
    }
}

/// REQ-DSL-014, CR 702.121a: an attacked planeswalker is not an attacked opponent.
#[test]
fn req_dsl_014_melee_counts_players_only() {
    let (mut g, luminary) = against_luminary(vec![subject(json!([keyword("MELEE")]))]);
    g.play(SUBJECT);
    g.declare(&[luminary]);
    g.settle();
    assert_eq!(power(&g), json!(2));
}

/// P1 attacks P2 with the first `attackers` creatures after playing `cards` in order. The
/// returned game is at the first request after the declaration.
fn enlist(cards: &[&str], attackers: usize) -> Game {
    let mine = vec![
        subject(json!([keyword("ENLIST")])),
        card(OTHER, "Creature", json!([keyword("VIGILANCE")])),
    ];
    let mut g = Game::new(2, mine, vec![]);
    for id in cards {
        g.play(id);
    }
    g.declare(&vec![ChoiceTarget::Player(P2); attackers]);
    g
}

fn tapped(g: &Game) -> usize {
    let board = g.board();
    board
        .iter()
        .filter(|c| c["status"]["tapped"] == true)
        .count()
}

/// Answers the pending choice of a creature to enlist with the first `n` candidates and
/// returns the number of candidates.
fn choose_enlisted(g: &mut Game, n: usize) -> usize {
    let r = g.request();
    assert_eq!((r.min, r.max, r.reason.cr.as_str()), (0, 1, "CR 508.1g"));
    let ChoicePayload::SelectObjectsFromZone { candidates } = r.payload else {
        panic!("{r:?}")
    };
    g.answer(ChoiceResponse::SubmitObjectSelection {
        objects: candidates[..n].to_vec(),
    });
    candidates.len()
}

/// REQ-DSL-014, REQ-TURN-002, CR 702.154a, 607.2h: tapping a creature for enlist adds its power
/// until end of turn.
#[test]
fn req_dsl_014_enlist_adds_the_power_of_the_tapped_creature() {
    let mut g = enlist(&[SUBJECT, OTHER], 1);
    assert_eq!(choose_enlisted(&mut g, 1), 1);
    g.settle();
    assert_eq!((power(&g), tapped(&g)), (json!(4), 2));
    g.after_combat();
    assert_eq!(g.life(), [20, 16]);
    g.main(P2);
    assert_eq!(power(&g), json!(2));
}

/// REQ-TURN-002, CR 508.1g, 702.154b: the cost is optional.
#[test]
fn req_turn_002_enlist_cost_can_be_declined() {
    let mut g = enlist(&[SUBJECT, OTHER], 1);
    assert_eq!(choose_enlisted(&mut g, 0), 1);
    g.settle();
    assert_eq!((power(&g), tapped(&g)), (json!(2), 1));
}

/// REQ-TURN-002, CR 702.154a: with no creature to enlist the attack is legal and nothing is
/// asked. A creature that was also declared can't be enlisted, even if it is untapped.
#[test]
fn req_turn_002_enlist_never_blocks_the_attack() {
    for (cards, attackers) in [(&[SUBJECT][..], 1), (&[SUBJECT, OTHER][..], 2)] {
        let g = enlist(cards, attackers);
        let r = g.request();
        assert!(
            matches!(r.payload, ChoicePayload::PriorityAction { .. }),
            "{r:?}"
        );
        assert_eq!(g.view()["turnInfo"]["step"], "DECLARE_ATTACKERS");
        assert_eq!(power(&g), json!(2));
    }
}

/// REQ-TURN-002, CR 702.154a: a permanent's enlist applies to its own attack only.
#[test]
fn req_turn_002_enlist_does_not_apply_to_other_attackers() {
    let g = enlist(&[OTHER, SUBJECT], 1);
    assert_eq!(
        g.permanent(OTHER)["combatState"]["attacking"],
        "PLAYER_2",
        "the first creature attacks"
    );
    assert!(matches!(
        g.request().payload,
        ChoicePayload::PriorityAction { .. }
    ));
    assert_eq!(tapped(&g), 0);
}

/// REQ-DSL-014, CR 702.154a, 702.154d: two attackers with the same enlist ability each get only
/// the power of the creature tapped for them.
#[test]
fn req_dsl_014_each_enlist_triggers_for_its_own_cost() {
    let mut g = enlist(&[SUBJECT, SUBJECT, OTHER, OTHER], 2);
    assert_eq!(choose_enlisted(&mut g, 1), 2);
    assert_eq!(choose_enlisted(&mut g, 1), 1);
    g.settle();
    let powers: Vec<_> = g
        .board()
        .iter()
        .filter(|c| c["cardDefId"] == SUBJECT)
        .map(|c| c["evaluatedCharacteristics"]["power"].clone())
        .collect();
    assert_eq!(powers, [4, 4]);
}

/// REQ-TURN-002, CR 508.1g, 508.1h: any other optional attack cost is offered, and joins the
/// total cost only if the player chooses it.
#[test]
fn req_turn_002_optional_attack_cost_is_paid_only_when_chosen() {
    let toll = json!({"kind":"STATIC","abilityId":"toll","effects":[{"type":"RULE",
        "kind":"ATTACK_COST","attackers":{"ref":"SELF"},"optional":true,
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]}]});
    for (answer, life) in [(ChoiceResponse::Yes, 17), (ChoiceResponse::No, 20)] {
        let mut g = Game::new(2, vec![subject(json!([toll]))], vec![]);
        g.play(SUBJECT);
        g.declare(&[ChoiceTarget::Player(P2)]);
        assert_eq!(g.request().reason.cr, "CR 508.1g");
        g.answer(answer);
        g.settle();
        assert_eq!(g.life(), [life, 20]);
        g.after_combat();
        assert_eq!(g.life(), [life, 18]);
    }
}
