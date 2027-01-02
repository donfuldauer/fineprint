// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An X that no cost announces and nothing defines (CR 107.3f). Synthetic definitions only.
use super::undefined_x::{MAX_CHOSEN_X, UNDEFINED_X_RULE, uses_x};
use super::undefined_x_limits::{exceeded, limited};
use crate::api::CardDatabaseArtifact;
use crate::api::test_support::{P1, P2, config, defs};
use crate::api::{ForkOptions, GameOver, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceTarget, ChoiceValue, PendingChoiceRequest,
};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::support::{CardOverride, Change};
use crate::view::Viewer;
use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{MathOp, PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

pub(super) fn card(id: &str, kind: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes.clear();
    if kind != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = ManaCostDSL::parse(cost).ok();
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    d.seal().expect("seals")
}

pub(super) fn spell(effect: Value) -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":effect}]);
    card("test.spell", "Sorcery", "{0}", run)
}

fn aimed(targets: Value, effect: Value) -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"run","targets":targets,"effect":effect}]);
    card("test.spell", "Sorcery", "{0}", run)
}

pub(super) fn enters(targets: Option<Value>, effect: Value) -> Value {
    let mut a = json!({"kind":"TRIGGERED","abilityId":"enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":effect});
    if let Some(targets) = targets {
        a["targets"] = targets;
    }
    a
}

pub(super) fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount})
}

fn power(cmp: &str) -> Value {
    json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"POWER","cmp":cmp,"value":"X"}]}}])
}

fn destroy() -> Value {
    json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}})
}

pub(super) fn number(n: i64) -> R {
    R::SubmitChoiceValue {
        value: ChoiceValue::Number(n),
    }
}

fn is_x(q: &PendingChoiceRequest) -> bool {
    q.reason.cr == UNDEFINED_X_RULE
}

/// Player 1 opens with all these cards in hand.
pub(super) struct Match {
    pub(super) e: RulesEngine,
    pub(super) id: MatchSessionId,
}

impl Match {
    fn new(cards: &[CardDefinitionDSL]) -> Match {
        Match::with_policy(cards, false)
    }
    /// `unsupported`: the first card is, and the format only warns about it.
    pub(super) fn with_policy(cards: &[CardDefinitionDSL], unsupported: bool) -> Match {
        Match::with_library(cards, unsupported, 0, 3)
    }
    /// With `library` cards that are not in the opening hand.
    pub(super) fn with_library(
        cards: &[CardDefinitionDSL],
        unsupported: bool,
        library: u32,
        seed: u64,
    ) -> Match {
        let mut e = RulesEngine::new();
        let filler = card("test.filler", "Artifact", "{0}", json!([]));
        let mut all = cards.to_vec();
        all.push(filler);
        assert!(e.register_card_definitions(all.clone()).rejected.is_empty());
        for d in &all {
            let d = e.card_definition(&d.card_def_id).expect("registered");
            assert_eq!(
                d.support_status == SupportStatus::Unsupported,
                unsupported,
                "{:?}",
                e.get_card_support_report()
            );
            if unsupported {
                break;
            }
        }
        let entry = |d: &CardDefinitionDSL, count| DeckEntry {
            card_def_id: d.card_def_id.clone(),
            count,
        };
        let mut main: Vec<_> = cards.iter().map(|d| entry(d, 1)).collect();
        main.push(entry(&all[cards.len()], 5 + library));
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.deck.max_copies += library;
        c.format.starting_hand_size = main.iter().map(|m| m.count).sum::<u32>() - library;
        c.starting_player = Some(P1);
        if unsupported {
            c.format.card_policy.on_unsupported = PolicyAction::Warn;
        }
        c.decks = vec![
            DeckSubmission {
                leader_colors: Default::default(),
                card_colors: Default::default(),
                sticker_sheets: Vec::new(),
                command_zone: vec![],
                main,
                sideboard: vec![],
            };
            2
        ];
        let id = e.create_match(c, seed).expect("match");
        let mut m = Match { e, id };
        while !m.can_cast() {
            m.default();
        }
        m
    }
    pub(super) fn question(&self) -> PendingChoiceRequest {
        let q = self.e.get_pending_choice(self.id).expect("session");
        q.expect("the match goes on")
    }
    fn casts(&self) -> Vec<R> {
        let ChoicePayload::PriorityAction { actions, .. } = self.question().payload else {
            return vec![];
        };
        let casts = actions.into_iter();
        casts
            .filter(|a| matches!(a, R::InitiateCast { .. } | R::Activate { .. }))
            .collect()
    }
    pub(super) fn can_cast(&self) -> bool {
        !self.casts().is_empty()
    }
    pub(super) fn view(&self) -> Value {
        json!(self.e.get_omniscient_state(self.id).expect("state"))
    }
    pub(super) fn try_answer(
        &mut self,
        response: R,
    ) -> Result<Option<GameOver>, crate::api::ApiError> {
        let q = self.question();
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        self.e
            .submit_action(self.id, q.chooser, action)
            .map(|r| r.game_over)
    }
    pub(super) fn answer(&mut self, response: R) {
        self.try_answer(response).expect("accepted");
    }
    pub(super) fn default(&mut self) {
        let q = self.question();
        let response = match q.payload {
            ChoicePayload::PriorityAction { .. } => R::PassPriority,
            ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
            _ => q.default_on_timeout,
        };
        self.answer(response);
    }
    fn named(&self, object: fineprint_base::ids::ObjectId, name: &str) -> bool {
        let state = self.e.get_omniscient_state(self.id).expect("state");
        let hands = state.zones.hands.into_values().flatten();
        hands.chain(state.zones.battlefield).any(|o| {
            o.object_id == format!("OBJ_{}", object.get()) && o.card_def_id.as_deref() == Some(name)
        })
    }
    /// Starts to cast the card `name`.
    pub(super) fn cast(&mut self, name: &str) {
        let action = self.offers(name).expect("offered");
        self.answer(action);
    }
    pub(super) fn offers(&self, name: &str) -> Option<R> {
        self.casts().into_iter().find(|a| match a {
            R::InitiateCast { object, .. } | R::Activate { object, .. } => {
                self.named(*object, name)
            }
            _ => false,
        })
    }
    /// Answers with the default until an X is asked for or the stack is empty at a priority
    /// decision of player 1. Returns the X question.
    pub(super) fn until_x(&mut self) -> Option<PendingChoiceRequest> {
        for _ in 0..60 {
            let q = self.question();
            if is_x(&q) {
                return Some(q);
            }
            if q.chooser == P1
                && matches!(q.payload, ChoicePayload::PriorityAction { .. })
                && self.view()["zones"]["stack"] == json!([])
            {
                return None;
            }
            self.default();
        }
        panic!("the stack does not empty: {:?}", self.question());
    }
    pub(super) fn life(&self, p: PlayerId) -> i64 {
        let v = self.view();
        let all = v["players"].as_array().expect("players").clone();
        let mine = all
            .iter()
            .find(|x| x["playerId"] == format!("PLAYER_{}", p.get()));
        mine.expect("player")["life"].as_i64().expect("life")
    }
    pub(super) fn hash(&self) -> Value {
        self.view()["stateHash"].clone()
    }
}

/// REQ-CAST-002, REQ-API-002; CR 107.3f, 107.3i, 608.2d: the controller chooses X once, at the
/// first instruction that needs it. A later choice of the same resolution keeps it.
#[test]
fn req_cast_002_x_is_chosen_once_while_resolving() {
    let may = json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[gain(json!("X"))]});
    let twice = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},"rhs":"X"}});
    let mut m = Match::new(&[spell(json!([
        gain(json!({"LITERAL":100})),
        may,
        gain(twice),
        gain(json!("X"))
    ]))]);
    m.cast("test.spell");
    // The question about the option comes first: nothing before it needs X.
    while !matches!(
        m.question().payload,
        ChoicePayload::ChooseOptionalTrigger { .. }
    ) {
        assert!(!is_x(&m.question()));
        m.default();
    }
    m.answer(R::Yes);
    let q = m.question();
    assert!(is_x(&q));
    assert_eq!((q.chooser, q.min, q.max), (P1, 0, MAX_CHOSEN_X));
    assert_eq!(q.default_on_timeout, number(0));
    assert!(matches!(&q.payload,
        ChoicePayload::ChooseOptionOrValue { option_type, .. } if option_type == "NUMBER"));
    assert!(m.try_answer(number(-1)).is_err());
    assert!(m.try_answer(number(MAX_CHOSEN_X as i64 + 1)).is_err());
    m.answer(number(5));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 20 + 100 + 5 + 10 + 5);
}

/// REQ-CAST-002, REQ-API-002; CR 107.1b, 107.2, 107.3f: every X in the range is carried out and the
/// match goes on, a division by X included.
#[test]
fn req_api_002_every_x_in_the_range_resolves() {
    let one = json!({"LITERAL":1});
    let half = json!({"MATH":{"op":"DIV_FLOOR","lhs":{"LITERAL":10},"rhs":"X"}});
    let me = json!({"ref":"CONTROLLER"});
    let all: Vec<i64> = (0..=MAX_CHOSEN_X as i64).collect();
    let some = [0, 1, 2, 254, MAX_CHOSEN_X as i64];
    for (effect, values, gained) in [
        (gain(json!("X")), &all[..], Some((|x| x) as fn(i64) -> i64)),
        (
            gain(half),
            &some[..],
            Some(|x| if x == 0 { 0 } else { 10 / x }),
        ),
        (
            json!({"op":"REPEAT","times":"X","body":[gain(one)]}),
            &some[..],
            Some(|x| x),
        ),
        (
            json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":"X"}),
            &some[..],
            None,
        ),
        (
            json!({"op":"DISCARD","player":me,"count":"X"}),
            &some[..],
            None,
        ),
        (
            json!({"op":"MILL","player":me,"count":"X"}),
            &some[..],
            None,
        ),
    ] {
        let mut m = Match::new(&[spell(json!([effect]))]);
        m.cast("test.spell");
        assert!(m.until_x().is_some(), "{effect}");
        let saved = m.e.serialize_state(m.id).expect("saved");
        for &x in values {
            m.id = m.e.deserialize_state(&saved).expect("restored");
            m.answer(number(x));
            assert_eq!(m.until_x(), None, "{effect} {x}");
            if let Some(f) = gained {
                assert_eq!(m.life(P1), 20 + f(x), "{effect} {x}");
            }
        }
    }
    // Drawing from an empty library loses the game, which is a proper end of the match.
    let draw = json!([{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":"X"}]);
    let mut m = Match::new(&[spell(draw)]);
    m.cast("test.spell");
    m.until_x().expect("asked");
    assert!(
        m.try_answer(number(MAX_CHOSEN_X as i64))
            .expect("resolves")
            .is_some()
    );
}

/// REQ-CAST-001; CR 601.2b, 601.2c, 608.2b, 107.3f: targets that need X make it part of the
/// announcement, and the resolution uses the same X without another question.
#[test]
fn req_cast_001_targets_need_x_on_announcement() {
    let creature = card("test.creature", "Creature", "{0}", json!([]));
    let bolt = aimed(power("EQ"), json!([destroy(), gain(json!("X"))]));
    let mut m = Match::new(&[creature, bolt]);
    assert_eq!(m.offers("test.spell"), None, "no X gives a legal target");
    m.cast("test.creature");
    assert_eq!(m.until_x(), None);
    let config = |x| R::ConfigureCosts {
        alternative: None,
        additional: vec![],
        x: Some(x),
        symbol_options: vec![],
        harmonize: None,
    };
    for (x, life) in [(1, 20), (2, 22)] {
        m.cast("test.spell");
        let ChoicePayload::ChooseCostsAndX { x_range, .. } = m.question().payload else {
            panic!("{:?}", m.question())
        };
        assert_eq!(x_range, Some((0, MAX_CHOSEN_X)));
        m.answer(config(x));
        assert_eq!(m.until_x(), None);
        assert_eq!(m.life(P1), life);
    }
}

/// REQ-CAST-001; CR 602.2b, 601.2d, 107.3f: a division of X is announced for an activated
/// ability, and an X only its effect needs is chosen on resolution.
#[test]
fn req_cast_001_activated_ability_with_an_undefined_x() {
    let shoot = json!({"kind":"ACTIVATED","abilityId":"shoot","cost":[{"cost":"TAP_SOURCE"}],
        "targets":[{"slot":0,"min":1,"max":2,"selector":{"pred":"IS_PLAYER"}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
            "recipients":{"ref":"TARGET","slot":0},"amount":"X","divided":true}]});
    let heal = json!({"kind":"ACTIVATED","abilityId":"heal","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[gain(json!("X"))]});
    for (ability, announced) in [(shoot, true), (heal, false)] {
        let mut m = Match::new(&[card("test.device", "Artifact", "{0}", json!([ability]))]);
        m.cast("test.device");
        assert_eq!(m.until_x(), None);
        let activate = m
            .casts()
            .into_iter()
            .find(|a| matches!(a, R::Activate { .. }));
        m.answer(activate.expect("offered"));
        if announced {
            assert!(matches!(
                m.question().payload,
                ChoicePayload::ChooseCostsAndX {
                    x_range: Some((0, MAX_CHOSEN_X)),
                    ..
                }
            ));
            m.answer(R::ConfigureCosts {
                alternative: None,
                additional: vec![],
                x: Some(3),
                symbol_options: vec![],
                harmonize: None,
            });
            assert_eq!(m.until_x(), None);
            assert_eq!(m.life(P1) + m.life(P2), 37);
        } else {
            m.until_x().expect("asked");
            m.answer(number(3));
            assert_eq!(m.until_x(), None);
            assert_eq!(m.life(P1), 23);
        }
    }
}

/// REQ-CAST-001, REQ-CAST-002; CR 603.3c, 603.3d, 107.3f: a triggered ability asks for the X its
/// targets need as it is put on the stack, refuses one without a legal target, and is removed if
/// there is none. Otherwise it asks on resolution.
#[test]
fn req_cast_001_triggered_ability_with_an_undefined_x() {
    let effect = json!([destroy(), gain(json!("X"))]);
    let device = card(
        "test.device",
        "Artifact",
        "{0}",
        json!([enters(Some(power("EQ")), effect)]),
    );
    let creature = card("test.creature", "Creature", "{0}", json!([]));
    let mut m = Match::new(&[device.clone(), creature.clone()]);
    m.cast("test.device");
    assert_eq!(m.until_x(), None, "removed without a question");
    assert_eq!(m.life(P1), 20);

    let mut m = Match::new(&[device, creature]);
    m.cast("test.creature");
    m.until_x();
    m.cast("test.device");
    let q = m.until_x().expect("asked");
    assert_eq!((q.chooser, q.min, q.max), (P1, 2, MAX_CHOSEN_X));
    assert_eq!(q.default_on_timeout, number(2));
    assert!(m.try_answer(number(7)).is_err());
    assert_eq!(m.question(), q);
    m.answer(number(2));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 22);

    let device = card(
        "test.device",
        "Artifact",
        "{0}",
        json!([enters(None, json!([gain(json!("X"))]))]),
    );
    let mut m = Match::new(&[device]);
    m.cast("test.device");
    let q = m.until_x().expect("asked");
    assert_eq!(q.min, 0);
    assert_eq!(m.view()["zones"]["stack"].as_array().map(Vec::len), Some(1));
    m.answer(number(9));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 29);
}

/// REQ-CAST-001; CR 603.3c, 700.2b: X belongs to the chosen mode, and a mode that some X opens can
/// be chosen.
#[test]
fn req_cast_001_trigger_mode_that_x_opens() {
    let mut ability = enters(None, json!([gain(json!({"LITERAL":1}))]));
    ability.as_object_mut().expect("object").remove("effect");
    ability["effect"] = json!([]);
    ability["modes"] = json!({"min":1,"max":1,"modes":[
        {"id":"plain","effect":[gain(json!({"LITERAL":1}))]},
        {"id":"aimed","targets":power("EQ"),"effect":[destroy()]}]});
    let device = card("test.device", "Artifact", "{0}", json!([ability]));
    let creature = card("test.creature", "Creature", "{0}", json!([]));
    for mode in [0, 1] {
        let mut m = Match::new(&[device.clone(), creature.clone()]);
        m.cast("test.creature");
        m.until_x();
        m.cast("test.device");
        while !matches!(m.question().payload, ChoicePayload::ChooseModes { .. }) {
            m.default();
        }
        let ChoicePayload::ChooseModes { labels, .. } = m.question().payload else {
            unreachable!()
        };
        assert_eq!(labels, ["plain", "aimed"]);
        m.answer(R::SelectModes { modes: vec![mode] });
        assert_eq!(is_x(&m.question()), mode == 1);
        while m.until_x().is_some() {
            m.default();
        }
        assert_eq!(m.life(P1), 21 - i64::from(mode));
    }
}

/// REQ-CAST-002; CR 107.3f, 107.3m, 107.3n: an {X} in the mana cost is never chosen again, so a
/// permanent that was not cast has 0, and a delayed trigger has the X of its creator.
#[test]
fn req_cast_002_defined_x_is_not_asked_for() {
    let device = card(
        "test.device",
        "Artifact",
        "{X}",
        json!([enters(
            None,
            json!([gain(json!("X")), gain(json!({"LITERAL":1}))])
        )]),
    );
    let mut m = Match::new(&[device]);
    m.cast("test.device");
    m.default();
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 21);

    let delayed = json!([{"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
        "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"ACTIVE_PLAYER"}},
        "effect":[gain(json!("X"))]}]);
    let mut m = Match::new(&[spell(delayed)]);
    m.cast("test.spell");
    m.until_x().expect("the creator asks");
    m.answer(number(4));
    for _ in 0..40 {
        assert!(!is_x(&m.question()));
        if m.life(P1) != 20 {
            break;
        }
        m.default();
    }
    assert_eq!(m.life(P1), 24);
}

/// REQ-CAST-003, CR 707.10: a copy made during the resolution does not have the X chosen in it. Its
/// controller chooses again.
#[test]
fn req_cast_003_resolution_x_is_not_copied() {
    let low = json!({"pred":"COMPARE","cmp":"LT","rhs":{"LITERAL":25},
        "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}});
    let copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"}});
    let mut m = Match::new(&[spell(json!([
        gain(json!("X")), {"op":"IF","cond":low,"then":[copy]}
    ]))]);
    m.cast("test.spell");
    let first = m.until_x().expect("asked");
    m.answer(number(2));
    let second = m.until_x().expect("the copy asks");
    assert_ne!(first.reason.source, second.reason.source);
    m.answer(number(30));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 52);
}

/// REQ-ING-010, REQ-ING-008, REQ-ING-016: the smoke test runs a chosen X. What the greatest one
/// makes impossible is refused with a fault.
#[test]
fn req_ing_010_undefined_x_is_exercised_at_registration() {
    let square = json!({"MATH":{"op":"MUL","lhs":"X","rhs":"X"}});
    for (count, ok) in [(json!("X"), true), (square, false)] {
        let mut e = RulesEngine::new();
        let tokens = json!([{"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":count}]);
        e.register_card_definitions(vec![spell(tokens)]);
        let status = e
            .card_definition("test.spell")
            .expect("card")
            .support_status;
        let report = e.get_card_support_report();
        assert_eq!(status != SupportStatus::Unsupported, ok, "{report:?}");
        assert_eq!(report[0].faults.is_empty(), ok, "{report:?}");
        assert!(
            ok || report[0].faults[0].contains("with X = 255"),
            "{report:?}"
        );
    }
}

/// REQ-API-005, REQ-CORE-004: the question survives a save, a fork and a replay, a timeout answers
/// it, and every viewer has a view of it.
#[test]
fn req_api_005_question_survives_save_fork_replay_and_timeout() {
    let d = spell(json!([gain(json!("X"))]));
    let mut m = Match::new(std::slice::from_ref(&d));
    m.cast("test.spell");
    let q = m.until_x().expect("asked");
    for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
        m.e.get_player_view(m.id, viewer).expect("view");
    }
    let saved = m.e.serialize_state(m.id).expect("saved");
    let restored = m.e.deserialize_state(&saved).expect("restored");
    let options = ForkOptions::default();
    let forked = m.e.fork_match(m.id, options).expect("forked");
    let original = m.id;
    let mut hashes = vec![];
    for id in [original, restored, forked] {
        m.id = id;
        assert_eq!(m.question().payload, q.payload);
        m.answer(number(6));
        assert_eq!(m.until_x(), None);
        assert_eq!(m.life(P1), 26);
        hashes.push(m.hash());
    }
    assert!(hashes.iter().all(|h| *h == hashes[0]), "{hashes:?}");

    let log = m.e.export_replay_log(original).expect("log");
    let mut other = RulesEngine::new();
    let filler = card("test.filler", "Artifact", "{0}", json!([]));
    let loaded = other
        .load_replay_log(&log, &[d, filler], None)
        .expect("loads");
    let replayed = json!(
        other
            .get_omniscient_state(loaded.session.expect("session"))
            .expect("state")
    );
    assert_eq!(replayed["stateHash"], hashes[0]);

    m.id = m.e.deserialize_state(&saved).expect("restored");
    m.e.submit_timeout(m.id, P1).expect("timeout");
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 20);
}

/// REQ-CAST-002, CR 107.3j: an X inside an ability, a name or another spell's cost isn't the X of
/// the instruction.
#[test]
fn req_cast_002_uses_of_x() {
    for (node, used) in [
        (gain(json!("X")), true),
        (json!({"op":"REMEMBER","key":"X","value":"X"}), true),
        (
            json!({"op":"COUNTER_SPELL","unless":[{"cost":"PAY_MANA","mana":"{X}"}]}),
            true,
        ),
        (json!({"pred":"HAS_SUBTYPE","value":{"name":"X"}}), false),
        (
            json!({"pred":"TEXT_TOKEN_MATCH","textToken":"t","value":"X"}),
            false,
        ),
        (json!({"altCost":[{"cost":"PAY_MANA","mana":"{X}"}]}), false),
        (json!({"abilityId":"a","effect":[gain(json!("X"))]}), false),
        (json!({"MEMORY":"X"}), false),
    ] {
        assert_eq!(uses_x(&node), used, "{node}");
    }
}

/// REQ-CAST-002, CR 107.3j: the X of an ability that an object gained is 0, without a question.
#[test]
fn req_cast_002_gained_ability_has_x_zero() {
    let effect = json!([gain(json!("X")), gain(json!({"LITERAL":1}))]);
    let tap = json!([{"cost":"TAP_SOURCE"}]);
    let gained = json!({"kind":"ACTIVATED","abilityId":"gained","cost":tap,"effect":effect});
    let grant = json!([{"kind":"STATIC","abilityId":"grant","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
        "modification":{"op":"ADD_ABILITY","ability":gained}}]}]);
    let mut m = Match::new(&[
        card("test.device", "Artifact", "{0}", json!([])),
        card("test.aura", "Enchantment", "{0}", grant),
    ]);
    for name in ["test.device", "test.aura"] {
        m.cast(name);
        assert_eq!(m.until_x(), None);
    }
    let activate = m.casts().into_iter();
    let mut activate = activate.filter(|a| matches!(a, R::Activate { .. }));
    m.answer(activate.next().expect("offered"));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 21);
}

/// REQ-CAST-002, REQ-DSL-010; CR 107.2, 107.3f, 107.3j, 608.2h, 611.2c: the filter of a resolved
/// rule effect keeps the X that was chosen, also for a creature that arrives later. It keeps 0
/// for the X of an ability that its object gained. The X of a static rule is 0.
#[test]
fn req_dsl_010_resolved_rule_effect_keeps_its_x() {
    let stop_effects = json!([{"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":
        {"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"POWER","cmp":"EQ","value":"X"}]}}]);
    let stop = tap(
        "stop",
        None,
        json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":stop_effects}]),
    );
    let grant = json!([{"kind":"STATIC","abilityId":"grant","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
        "modification":{"op":"ADD_ABILITY","ability":stop}}]}]);
    let runner = |id: &str, power: i64| {
        let haste = json!([{"kind":"KEYWORD","abilityId":"haste","keyword":"HASTE"}]);
        let mut d = card(id, "Creature", "{0}", haste);
        d.faces[0].power = Some(ValueExpressionAST::Literal(power));
        d.faces[0].toughness = Some(ValueExpressionAST::Literal(4));
        d.seal().expect("seals")
    };
    let names = ["test.zero", "test.two", "test.zero2", "test.two2"];
    // CR 107.2. The same rule as a static ability of a permanent: nothing gives it an X.
    let rule = stop_effects.clone();
    let fixed = json!([{"kind":"STATIC","abilityId":"rule","effects":rule}]);
    let mut m = Match::new(&[
        card("test.aura", "Enchantment", "{0}", fixed),
        runner(names[0], 0),
        runner(names[1], 2),
    ]);
    for name in ["test.aura", names[0], names[1]] {
        m.cast(name);
        assert_eq!(m.until_x(), None);
    }
    assert_eq!(m.eligible(&names), ["test.two"]);

    // Those that can attack: all but the ones whose power is the X of the effect.
    for (gained, can_attack) in [
        (false, ["test.zero", "test.zero2"]),
        (true, ["test.two", "test.two2"]),
    ] {
        let (device, aura) = if gained {
            (json!([]), grant.clone())
        } else {
            (json!([stop]), json!([]))
        };
        let mut m = Match::new(&[
            card("test.device", "Artifact", "{0}", device),
            card("test.aura", "Enchantment", "{0}", aura),
            runner(names[0], 0),
            runner(names[1], 2),
            runner(names[2], 0),
            runner(names[3], 2),
        ]);
        for name in ["test.device", "test.aura", names[0], names[1]] {
            m.cast(name);
            assert_eq!(m.until_x(), None);
        }
        m.activate("test.device");
        if !gained {
            m.until_x().expect("asked");
            m.answer(number(2));
        }
        assert_eq!(m.until_x(), None);
        for name in &names[2..] {
            m.cast(name);
            assert_eq!(m.until_x(), None);
        }
        let found = m.eligible(&names);
        assert_eq!(found, can_attack, "gained: {gained}");
    }
}

/// REQ-ING-008, REQ-ING-016; CR 107.3f: a format can let an UNSUPPORTED definition into a match.
/// Its X is chosen all the same, so it doesn't stop the match.
#[test]
fn req_ing_008_unsupported_definition_does_not_stop_a_live_match() {
    // The smoke test refuses X * X tokens for the greatest X.
    let square = json!({"MATH":{"op":"MUL","lhs":"X","rhs":"X"}});
    let tokens = json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":square});
    let mut m = Match::with_policy(&[spell(json!([gain(json!("X")), tokens]))], true);
    m.cast("test.spell");
    m.until_x().expect("asked");
    m.answer(number(3));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 23);
}

/// REQ-ING-010, REQ-ING-016: every registration route runs the smoke test.
#[test]
fn req_ing_016_every_registration_route_checks_an_undefined_x() {
    let square = json!({"MATH":{"op":"MUL","lhs":"X","rhs":"X"}});
    let tokens = |n| json!([{"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":n}]);
    for (count, ok) in [(json!("X"), true), (square, false)] {
        let d = spell(tokens(count));
        let mut e = RulesEngine::new();
        e.register_card_database(CardDatabaseArtifact::InMemory {
            database_version: "test".into(),
            cards: vec![d.clone()],
        });
        let found = e
            .card_definition("test.spell")
            .expect("card")
            .support_status;
        assert_eq!(found != SupportStatus::Unsupported, ok);

        // An override is refused as a whole.
        let mut e = RulesEngine::new();
        e.register_card_definitions(vec![card("test.spell", "Sorcery", "{0}", json!([]))]);
        let report = e.register_card_overrides(vec![CardOverride {
            source_id: "test.spell".into(),
            rules_text_hash: d.source.rules_text_hash.clone(),
            override_source: None,
            change: Change::Definition(Box::new(d)),
            tests: vec![],
        }]);
        assert_eq!(report.rejected.is_empty(), ok, "{report:?}");
        assert!(
            ok || report.rejected[0].reason.contains("with X = 255"),
            "{report:?}"
        );
    }
}

pub(super) fn square() -> Value {
    json!({"MATH":{"op":"MUL","lhs":"X","rhs":"X"}})
}

pub(super) fn tokens(count: Value) -> Value {
    json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":count})
}

pub(super) fn may(body: Value) -> Value {
    json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[body]})
}

pub(super) fn tap(id: &str, targets: Option<Value>, effect: Value) -> Value {
    let mut a = json!({"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"TAP_SOURCE"}],
        "effect":effect});
    if let Some(targets) = targets {
        a["targets"] = targets;
    }
    a
}

pub(super) fn device(ability: Value) -> CardDefinitionDSL {
    card("test.device", "Artifact", "{0}", json!([ability]))
}

pub(super) fn creature(id: &str) -> CardDefinitionDSL {
    card(id, "Creature", "{0}", json!([]))
}

/// Abilities that ask for something after X is chosen and then create `count` tokens: the
/// question of an option, or the priority after the announcement for a target.
fn later_tokens(count: &Value) -> [CardDefinitionDSL; 3] {
    // Without abilities, so that thousands of them are quick to list.
    let tokens = |count| {
        json!({"op":"CREATE_TOKEN","count":count,
            "inline":{"name":"Thing","cardTypes":["Artifact"]}})
    };
    let aimed = json!([destroy(), tokens(count.clone())]);
    let option = may(gain(json!({"LITERAL":1})));
    [
        device(tap(
            "go",
            None,
            json!([gain(json!("X")), option, tokens(count.clone())]),
        )),
        device(tap("go", Some(power("LE")), aimed.clone())),
        device(enters(Some(power("LE")), aimed)),
    ]
}

/// The status of `d` after registration and its faults.
fn registered(d: &CardDefinitionDSL) -> (bool, Vec<String>) {
    let mut e = RulesEngine::new();
    e.register_card_definitions(vec![d.clone()]);
    let found = e.card_definition(&d.card_def_id).expect("card");
    let supported = found.support_status != SupportStatus::Unsupported;
    (supported, e.get_card_support_report()[0].faults.clone())
}

impl Match {
    /// A match in which the ability of `device` asks for its X, with a creature to target.
    fn asking(device: &CardDefinitionDSL, unsupported: bool) -> Match {
        let mut m = Match::with_policy(&[device.clone(), creature("test.creature")], unsupported);
        m.cast("test.creature");
        assert_eq!(m.until_x(), None);
        m.cast("test.device");
        if m.until_x().is_none() {
            m.activate("test.device");
            while m.x_range().is_none() {
                m.default();
            }
        }
        m
    }
    pub(super) fn activate(&mut self, name: &str) {
        let offered = self
            .casts()
            .into_iter()
            .find(|a| matches!(a, R::Activate { object, .. } if self.named(*object, name)));
        self.answer(offered.expect("offered"));
    }
    /// The values that the pending question for an X offers.
    fn x_range(&self) -> Option<(u64, u64)> {
        let q = self.question();
        match q.payload {
            ChoicePayload::ChooseCostsAndX { x_range, .. } => x_range,
            _ => is_x(&q).then_some((q.min, q.max)),
        }
    }
    pub(super) fn choose(&mut self, x: u64) -> Result<Option<GameOver>, crate::api::ApiError> {
        let announced = !is_x(&self.question());
        self.try_answer(if announced {
            R::ConfigureCosts {
                alternative: None,
                additional: vec![],
                x: Some(x),
                symbol_options: vec![],
                harmonize: None,
            }
        } else {
            number(x as i64)
        })
    }
    /// Answers `option` to every yes-or-no question, also whether to pay, and the default to the rest until the stack is empty.
    pub(super) fn finish(&mut self, option: &R) {
        for _ in 0..60 {
            let q = self.question();
            assert!(!is_x(&q), "asked again");
            match q.payload {
                ChoicePayload::PayManaAndCosts { .. } if *option == R::Yes => {
                    self.answer(R::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    });
                }
                _ if q.validate(option).is_ok() => self.answer(option.clone()),
                ChoicePayload::PriorityAction { .. }
                    if q.chooser == P1 && self.view()["zones"]["stack"] == json!([]) =>
                {
                    return;
                }
                _ => self.default(),
            }
        }
        panic!("the stack does not empty: {:?}", self.question());
    }
    pub(super) fn count(&self, name: &str) -> usize {
        let v = self.view();
        let all = v["zones"]["battlefield"].as_array().expect("zone").clone();
        all.iter()
            .filter(|o| o["evaluatedCharacteristics"]["name"] == name)
            .count()
    }
}

/// REQ-ING-010, REQ-ING-008, REQ-ING-016, REQ-CAST-001, REQ-CAST-002, REQ-API-002, REQ-DSL-010;
/// CR 107.3f, 608.2d, 101.3: an activated or triggered ability that can't carry out a great X is
/// refused at registration. In a match that has it all the same, every X from 0 to 255 is offered
/// and resolves: above the limit, only the instruction that exceeds it does nothing.
#[test]
fn req_api_002_x_above_a_work_limit_does_not_stall_the_match() {
    for (i, d) in later_tokens(&square()).into_iter().enumerate() {
        let (supported, faults) = registered(&d);
        assert!(!supported, "{i}");
        assert!(
            faults[0].contains("with X = 255: CREATE_TOKEN count 65025")
                && faults[0].contains("4096"),
            "{faults:?}"
        );
        let mut m = Match::asking(&d, true);
        // The question of a trigger starts at the smallest X that has a legal target.
        let min = if i == 2 { 2 } else { 0 };
        assert_eq!(m.x_range(), Some((min, MAX_CHOSEN_X)), "{i}");
        let q = m.question();
        assert!(m.choose(MAX_CHOSEN_X + 1).is_err(), "{i}");
        assert_eq!(m.question(), q, "{i}");
        let saved = m.e.serialize_state(m.id).expect("saved");
        let mut options = vec![(3, R::Yes), (65, R::Yes), (255, R::Yes)];
        if i == 0 {
            options.extend([(64, R::Yes), (3, R::No), (255, R::No)]);
        }
        for (x, option) in options {
            m.id = m.e.deserialize_state(&saved).expect("restored");
            m.choose(x).expect("accepted");
            m.finish(&option);
            let made = if x > 64 { 0 } else { x * x };
            assert_eq!(m.count("Thing"), made as usize, "{i} {x}");
            if i == 0 {
                let more = i64::from(option == R::Yes);
                assert_eq!(m.life(P1), 20 + x as i64 + more, "{x}");
            } else {
                assert_eq!(m.count("test.creature"), 0, "the earlier effect stays");
            }
        }
        // A player who doesn't answer has the default, and the match goes on as well.
        m.id = m.e.deserialize_state(&saved).expect("restored");
        m.e.submit_timeout(m.id, P1).expect("timeout");
        m.finish(&R::No);
    }
}

/// REQ-ING-010, REQ-CAST-001, REQ-CAST-002; CR 107.3f: control. Abilities that can carry out every
/// X are supported, offer the whole range and resolve with the greatest X.
#[test]
fn req_ing_010_abilities_with_a_possible_x_are_unchanged() {
    let me = json!({"ref":"CONTROLLER"});
    let one = gain(json!({"LITERAL":1}));
    let mut all: Vec<_> = later_tokens(&json!("X")).into();
    for effect in [
        gain(json!("X")),
        gain(square()),
        tokens(json!("X")),
        json!({"op":"DRAW","player":me,"count":"X"}),
        json!({"op":"REPEAT","times":"X","body":[one]}),
        // Known limit: a count that also reads the match is not judged.
        tokens(json!({"MATH":{"op":"MUL","lhs":"X",
            "rhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}})),
    ] {
        all.push(device(tap("go", None, json!([effect]))));
        all.push(device(enters(None, json!([effect]))));
    }
    for d in all {
        assert_eq!(registered(&d), (true, vec![]), "{:?}", d.faces[0].abilities);
        let mut m = Match::asking(&d, false);
        assert_eq!(m.x_range().expect("asked").1, MAX_CHOSEN_X);
        // Drawing from an empty library ends the match.
        if m.choose(MAX_CHOSEN_X).expect("accepted").is_none() {
            m.finish(&R::Yes);
        }
    }
}

/// REQ-ING-010; CR 107.3a, 107.3j, 107.3m: an X that a cost supplies, or of an ability that an
/// object gains, is not chosen, so it is not judged.
#[test]
fn req_ing_010_x_that_is_not_chosen_is_not_judged() {
    let effect = || json!([tokens(square())]);
    let x = json!([{"cost":"PAY_MANA","mana":"{X}"}]);
    let mut paid = tap("go", None, effect());
    paid["cost"] = x.clone();
    let kicker = json!({"kind":"KEYWORD","abilityId":"kick","keyword":"KICKER",
        "params":{"cost":x}});
    let flashback = json!({"kind":"KEYWORD","abilityId":"back","keyword":"FLASHBACK",
        "params":{"cost":x}});
    let run = json!({"kind":"SPELL","abilityId":"run","effect":effect()});
    let grant = json!({"kind":"STATIC","abilityId":"grant","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "modification":{"op":"ADD_ABILITY","ability":tap("gained", None, effect())}}]});
    for (kind, cost, abilities) in [
        ("Artifact", "{0}", json!([paid])),
        ("Artifact", "{X}", json!([tap("go", None, effect())])),
        ("Artifact", "{X}", json!([enters(None, effect())])),
        ("Sorcery", "{X}", json!([run])),
        ("Sorcery", "{0}", json!([run, kicker])),
        ("Artifact", "{0}", json!([enters(None, effect()), kicker])),
        (
            "Artifact",
            "{0}",
            json!([tap("go", None, effect()), kicker]),
        ),
        ("Sorcery", "{0}", json!([run, flashback])),
        ("Enchantment", "{0}", json!([grant])),
    ] {
        let d = card("test.card", kind, cost, abilities);
        assert_eq!(registered(&d), (true, vec![]), "{:?}", d.faces[0]);
    }
}

/// REQ-ING-010; CR 701.37c: a "becomes monstrous" ability uses the X of the ability that did it,
/// so only the other triggers of that object are judged.
#[test]
fn req_ing_010_monstrous_x_is_not_judged() {
    let grow = json!({"kind":"ACTIVATED","abilityId":"grow",
        "cost":[{"cost":"PAY_MANA","mana":"{X}"}],
        "effect":[{"op":"SET_DESIGNATION","kind":"Monstrous","value":"X",
            "to":{"ref":"SELF"}}]});
    let mut became = enters(None, json!([tokens(square())]));
    became["trigger"]["event"] = json!({"kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},
        "filters":{"kind":"Monstrous"}});
    let entered = enters(None, json!([tokens(square())]));
    for (trigger, supported) in [(became, true), (entered, false)] {
        let d = card("test.card", "Creature", "{0}", json!([grow, trigger]));
        assert_eq!(registered(&d).0, supported, "{trigger}");
    }
}

/// REQ-CAST-002, REQ-API-002; CR 107.3f, 107.3m: the X of a trigger is not chosen if some cost to
/// cast its source has it. Without a value for that spell it is 0, as with an {X} in the mana cost.
#[test]
fn req_cast_002_trigger_with_x_in_an_additional_cost_does_not_ask() {
    let kicker = json!({"kind":"KEYWORD","abilityId":"kick","keyword":"KICKER",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{X}"}]}});
    let effect = json!([gain(json!("X")), gain(json!({"LITERAL":1}))]);
    let kicked = card(
        "test.device",
        "Artifact",
        "{0}",
        json!([enters(None, effect), kicker]),
    );
    // A token that is a copy was never cast.
    let copy = json!([{"op":"CREATE_COPY_TOKEN","of":{"zones":["BATTLEFIELD"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]);
    let mut m = Match::new(&[kicked, spell(copy)]);
    m.cast("test.device");
    if m.x_range().is_some() {
        m.choose(0).expect("accepted");
    }
    m.finish(&R::No);
    assert_eq!(m.life(P1), 21);
    m.cast("test.spell");
    m.finish(&R::No);
    assert_eq!((m.count("test.device"), m.life(P1)), (2, 22));
}

fn kicker() -> Value {
    json!({"kind":"KEYWORD","abilityId":"kick","keyword":"KICKER",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{X}"}]}})
}

/// Makes {G}{G}{G}{G}.
fn rock(id: &str) -> CardDefinitionDSL {
    let mut make = tap(
        "make",
        None,
        json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":"{G}{G}{G}{G}"}}]),
    );
    make["isManaAbility"] = json!(true);
    card(id, "Artifact", "{0}", json!([make]))
}

/// A creature with "when this enters", "whenever this attacks" and "{1}:", each "gain X life".
fn herald(extra: Option<Value>) -> CardDefinitionDSL {
    let x = || json!([gain(json!("X"))]);
    let mut attacks = enters(None, x());
    attacks["abilityId"] = json!("attacks");
    attacks["trigger"]["event"]["kind"] = json!("ATTACKS");
    let mut pay = tap("pay", None, x());
    pay["cost"] = json!([{"cost":"PAY_MANA","mana":"{1}"}]);
    let haste = json!({"kind":"KEYWORD","abilityId":"haste","keyword":"HASTE"});
    let mut all = vec![enters(None, x()), attacks, pay, haste];
    all.extend(extra);
    card("test.herald", "Creature", "{0}", json!(all))
}

impl Match {
    /// Which of the creatures `names` can attack in the next combat.
    fn eligible<'a>(&mut self, names: &[&'a str]) -> Vec<&'a str> {
        for _ in 0..20 {
            if let ChoicePayload::DeclareAttackers { attackers, .. } = self.question().payload {
                let able = |n: &str| attackers.iter().any(|(id, _)| self.named(*id, n));
                return names.iter().copied().filter(|n| able(n)).collect();
            }
            self.default();
        }
        panic!("no attack: {:?}", self.question());
    }
    /// A match in which player 1 controls two rocks and has made the mana of the first.
    fn with_mana(d: CardDefinitionDSL) -> Match {
        let mut m = Match::new(&[d, rock("test.rock"), rock("test.rock2")]);
        for name in ["test.rock", "test.rock2"] {
            m.cast(name);
            assert_eq!(m.until_x(), None);
        }
        m.activate("test.rock");
        m
    }
    /// Announces the costs of the spell being cast: X, and the kicker or not.
    fn costs(&mut self, x: u64, kick: bool) {
        assert!(self.x_range().is_some(), "{:?}", self.question());
        self.answer(R::ConfigureCosts {
            alternative: None,
            additional: if kick { vec![0] } else { vec![] },
            x: Some(x),
            symbol_options: vec![],
            harmonize: None,
        });
    }
    /// Activates "{1}: gain X life" and returns the question for X, if there is one.
    fn pay_for_x(&mut self) -> Option<PendingChoiceRequest> {
        self.activate("test.rock2");
        self.activate("test.herald");
        self.until_x_paying()
    }
    fn until_x_paying(&mut self) -> Option<PendingChoiceRequest> {
        for _ in 0..60 {
            let q = self.question();
            match q.payload {
                ChoicePayload::PayManaAndCosts { .. } => self.answer(R::PayCosts {
                    auto_pay: true,
                    methods: vec![],
                    mana_abilities: vec![],
                }),
                ChoicePayload::PriorityAction { .. }
                    if q.chooser == P1 && self.view()["zones"]["stack"] == json!([]) =>
                {
                    return None;
                }
                _ if is_x(&q) => return Some(q),
                _ => self.default(),
            }
        }
        panic!("the stack does not empty: {:?}", self.question());
    }
    /// Attacks with the only creature. Returns the question for the X of its trigger.
    fn attack(&mut self) -> Option<PendingChoiceRequest> {
        for _ in 0..20 {
            if let ChoicePayload::DeclareAttackers { attackers, .. } = self.question().payload {
                let (id, targets) = &attackers[0];
                self.answer(R::SubmitAttackers {
                    attacks: vec![(*id, targets[0])],
                });
                assert_ne!(self.view()["zones"]["stack"], json!([]), "triggered");
                return self.until_x();
            }
            self.default();
        }
        panic!("no attack: {:?}", self.question());
    }
}

/// REQ-CAST-001, REQ-CAST-002, REQ-API-002; CR 107.2, 107.3f, 107.3i, 107.3m: with an {X} in an
/// optional cost to cast the object, paid or not, no ability of it asks for X. Its enters trigger
/// has the X of a paid cost, and every other X is 0. Without that cost each ability asks.
#[test]
fn req_cast_002_x_in_an_optional_cost_is_never_chosen() {
    use crate::sandbox::{SandboxCommand, SandboxRequest};
    // Not cast; cast without the kicker, also with an X announced for it; cast with it.
    for (cast, life) in [
        (None, 20),
        (Some((0, false)), 20),
        (Some((3, false)), 20),
        (Some((3, true)), 23),
    ] {
        let mut m = Match::with_mana(herald(Some(kicker())));
        if let Some((x, kick)) = cast {
            m.cast("test.herald");
            m.costs(x, kick);
        } else {
            let command = SandboxCommand::SpawnCard {
                card_def_id: "test.herald".into(),
                zone: crate::zones::ZoneId::Battlefield,
                position: crate::zones::Position::Top,
                owner: P1,
                controller: P1,
                face_down: false,
            };
            let request = SandboxRequest {
                command,
                run_sba_and_triggers_after: true,
            };
            m.e.execute_sandbox_command(m.id, &request)
                .expect("spawned");
        }
        assert_eq!(m.until_x_paying(), None, "{cast:?}");
        assert_eq!((m.count("test.herald"), m.life(P1)), (1, life), "{cast:?}");
        assert_eq!(m.pay_for_x(), None, "{cast:?}");
        assert_eq!(m.life(P1), life, "activated, {cast:?}");
        assert_eq!(m.attack(), None, "{cast:?}");
        assert_eq!(m.life(P1), life, "attacked, {cast:?}");
    }

    let mut m = Match::with_mana(herald(None));
    m.cast("test.herald");
    for (n, life) in [(1, 21), (2, 23), (4, 27)] {
        let q = match n {
            1 => m.until_x_paying(),
            2 => m.pay_for_x(),
            _ => m.attack(),
        };
        assert_eq!(q.expect("asked").chooser, P1);
        m.answer(number(n));
        assert_eq!(m.until_x(), None);
        assert_eq!(m.life(P1), life);
    }
}

/// REQ-CAST-002; CR 107.3m: the X of a spell is the X of the enters trigger of its permanent, and
/// not of its other abilities, also with the {X} in the mana cost.
#[test]
fn req_cast_002_mana_cost_x_is_only_for_the_enters_trigger() {
    let mut d = herald(None);
    d.faces[0].mana_cost = ManaCostDSL::parse("{X}").ok();
    let mut m = Match::with_mana(d.seal().expect("seals"));
    m.cast("test.herald");
    m.costs(3, false);
    assert_eq!(m.until_x_paying(), None);
    assert_eq!(m.life(P1), 23);
    assert_eq!(m.pay_for_x(), None);
    assert_eq!(m.attack(), None);
    assert_eq!(m.life(P1), 23);
}

/// REQ-CAST-001, REQ-CAST-002; CR 107.3a, 107.3e, 107.3f, 107.3i, 113.7a: "when you cast this
/// spell" has the X announced for the spell, also if the spell is countered first, and 0 if the
/// {X} is only in a cost that wasn't paid. It asks only if no casting cost has an {X}.
#[test]
fn req_cast_002_cast_trigger_has_the_x_of_the_spell() {
    let mut cast = enters(None, json!([gain(json!("X"))]));
    cast["trigger"]["event"]["kind"] = json!("CAST");
    cast["functionsIn"] = json!(["STACK"]);
    let plain = |cost: &str| card("test.spell", "Sorcery", cost, json!([cast]));
    let kicked = || card("test.spell", "Sorcery", "{0}", json!([cast, kicker()]));
    for (d, x, kick, life) in [
        (plain("{X}{G}"), 3, false, 23),
        (plain("{X}{G}"), 0, false, 20),
        (kicked(), 3, true, 23),
        (kicked(), 0, false, 20),
        (kicked(), 3, false, 20),
    ] {
        let mut m = Match::with_mana(d);
        m.cast("test.spell");
        m.costs(x, kick);
        assert_eq!(m.until_x_paying(), None);
        assert_eq!(m.life(P1), life, "{x} {kick}");
    }

    // The spell is countered while its trigger is still on the stack.
    let sorcery = json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}}]);
    let counter = json!([{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}}]);
    let mut m = Match::new(&[
        device(tap("go", Some(sorcery), counter)),
        rock("test.rock"),
        plain("{X}{G}"),
    ]);
    for name in ["test.device", "test.rock"] {
        m.cast(name);
        assert_eq!(m.until_x(), None);
    }
    m.activate("test.rock");
    m.cast("test.spell");
    m.costs(3, false);
    let size = |m: &Match| m.view()["zones"]["stack"].as_array().map_or(0, Vec::len);
    while !matches!(m.question().payload, ChoicePayload::PriorityAction { .. }) {
        m.answer(R::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        });
    }
    assert_eq!(size(&m), 2);
    m.activate("test.device");
    for _ in 0..20 {
        if size(&m) == 1 {
            break;
        }
        m.default();
    }
    // Only the trigger is left.
    assert_eq!((size(&m), m.life(P1)), (1, 20));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 23);

    let mut m = Match::with_mana(plain("{G}"));
    m.cast("test.spell");
    assert_eq!(m.until_x_paying().expect("asked").chooser, P1);
    m.answer(number(3));
    assert_eq!(m.until_x(), None);
    assert_eq!(m.life(P1), 23);
}

/// REQ-CAST-001, REQ-CAST-002; CR 107.2, 107.3a, 107.3f: a spell with an {X} in an optional
/// additional or an alternative cost has X = 0 if that cost isn't paid, for its effect and for its
/// targets, and the announced X if it is.
#[test]
fn req_cast_002_spell_with_an_unpaid_optional_x() {
    let run = |targets: Option<Value>, effect: Value| {
        let mut run = json!({"kind":"SPELL","abilityId":"run","effect":effect});
        if let Some(targets) = targets {
            run["targets"] = targets;
        }
        run
    };
    let x = || json!([gain(json!("X"))]);
    for (x_value, kick, life) in [(0, false, 20), (3, false, 20), (3, true, 23)] {
        let mut m = Match::with_mana(card(
            "test.spell",
            "Sorcery",
            "{0}",
            json!([run(None, x()), kicker()]),
        ));
        m.cast("test.spell");
        m.costs(x_value, kick);
        assert_eq!(m.until_x_paying(), None);
        assert_eq!(m.life(P1), life, "{x_value} {kick}");
    }

    // The {X} is in an alternative cost for another zone. Only power 0 is a legal target.
    let flashback = json!({"kind":"KEYWORD","abilityId":"back","keyword":"FLASHBACK",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{X}"}]}});
    for power_of_target in [0, 2] {
        let mut target = creature("test.creature");
        target.faces[0].power = Some(ValueExpressionAST::Literal(power_of_target));
        let effect = json!([destroy(), gain(json!("X"))]);
        let d = card(
            "test.spell",
            "Sorcery",
            "{0}",
            json!([run(Some(power("EQ")), effect), flashback]),
        );
        let mut m = Match::new(&[target.seal().expect("seals"), d]);
        m.cast("test.creature");
        assert_eq!(m.until_x(), None);
        if power_of_target > 0 {
            assert_eq!(m.offers("test.spell"), None);
            continue;
        }
        m.cast("test.spell");
        assert_eq!(m.x_range(), None);
        m.finish(&R::No);
        assert_eq!((m.count("test.creature"), m.life(P1)), (0, 20));
    }
}

/// REQ-ING-010; CR 107.3f: a count is judged wherever the definition states it, and only some
/// modes can be at fault.
#[test]
fn req_ing_010_counts_in_every_body_and_mode_are_judged() {
    let low = json!({"pred":"COMPARE","cmp":"LT","rhs":{"LITERAL":0},
        "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}});
    let many = || tokens(square());
    let mut bodies = vec![
        may(many()),
        json!({"op":"IF","cond":low,"then":[many()]}),
        json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"effect":[many()],
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"ACTIVE_PLAYER"}}}),
        json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain(json!({"LITERAL":1}))],
            "effect":[many()]}),
        json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":square()}),
        json!({"op":"REPEAT","times":square(),"body":[gain(json!({"LITERAL":1}))]}),
    ];
    bodies.push(may(bodies[1].clone()));
    for body in bodies {
        for d in [
            spell(json!([body])),
            device(tap("go", None, json!([body]))),
            device(enters(None, json!([body]))),
        ] {
            let (supported, faults) = registered(&d);
            assert!(!supported, "{body}");
            assert!(faults[0].contains("with X = 255: "), "{faults:?}");
        }
    }

    // Only one mode is at fault (CR 603.3c, 700.2b). In a match both offer the whole range.
    let mut ability = enters(None, json!([]));
    ability["modes"] = json!({"min":1,"max":1,"modes":[
        {"id":"many","targets":power("GE"),"effect":[many()]},
        {"id":"one","targets":power("GE"),"effect":[gain(json!("X"))]}]});
    let mut active = tap("go", None, json!([]));
    active["modes"] = ability["modes"].clone();
    for d in [device(ability), device(active)] {
        assert!(registered(&d).1[0].contains("with X = 255: "));
        for mode in [0, 1] {
            let mut m = Match::with_policy(&[d.clone(), creature("test.creature")], true);
            m.cast("test.creature");
            m.until_x();
            m.cast("test.device");
            for _ in 0..20 {
                if m.x_range().is_some() {
                    break;
                }
                if matches!(m.question().payload, ChoicePayload::ChooseModes { .. }) {
                    m.answer(R::SelectModes { modes: vec![mode] });
                } else if m.offers("test.device").is_some() {
                    m.activate("test.device");
                } else {
                    m.default();
                }
            }
            assert_eq!(m.x_range(), Some((0, MAX_CHOSEN_X)));
        }
    }
}

/// The greatest X up to which none of them causes `effect` to exceed a limit.
fn possible_x(effect: &[Instruction]) -> u64 {
    let counts = limited(effect);
    // Beyond a limit with X = 0 already: the choice of X doesn't cause it.
    let first = (0..=MAX_CHOSEN_X).find(|&x| exceeded(&counts, x).is_some());
    first.filter(|x| *x > 0).map_or(MAX_CHOSEN_X, |x| x - 1)
}

/// REQ-CAST-001; CR 601.2c, 107.3f: an ability is offered only if an X from 0 to 255 has a legal
/// target, whether or not a work limit then leaves out an instruction.
#[test]
fn req_cast_001_offer_does_not_depend_on_a_work_limit() {
    // Only X = 2 has a target. It makes 4096 tokens, or 4098, which is above the limit.
    for (factor, made) in [(2048, 4096), (2049, 0)] {
        let count = json!({"MATH":{"op":"MUL","lhs":"X","rhs":{"LITERAL":factor}}});
        let effect = json!([gain(json!("X")), tokens(count)]);
        let d = device(tap("go", Some(power("EQ")), effect));
        let mut m = Match::with_policy(&[d, creature("test.creature")], true);
        for name in ["test.creature", "test.device"] {
            m.cast(name);
            m.until_x();
        }
        assert!(m.offers("test.device").is_some(), "{factor}");
        m.activate("test.device");
        assert_eq!(m.x_range(), Some((0, MAX_CHOSEN_X)));
        m.choose(2).expect("accepted");
        m.finish(&R::No);
        assert_eq!((m.count("Treasure"), m.life(P1)), (made, 22), "{factor}");
    }
}

/// REQ-ING-010, REQ-API-002; CR 107.2, 107.3j, 107.3n: which values of X an effect can carry out,
/// counting up from 0.
#[test]
fn req_ing_010_values_of_x_that_exceed_a_limit() {
    let greatest = |effect: Value| {
        let effect: Vec<Instruction> = serde_json::from_value(effect).expect("effect");
        possible_x(&effect)
    };
    let math = |op: &str, lhs: Value, rhs: Value| json!({"MATH":{"op":op,"lhs":lhs,"rhs":rhs}});
    let lit = |n: i64| json!({"LITERAL":n});
    let all = MAX_CHOSEN_X;
    for (count, expected) in [
        (json!("X"), all),
        (square(), 64),
        (math("MUL", json!("X"), lit(16)), all),
        (math("MUL", json!("X"), lit(17)), 240),
        (math("MUL", square(), square()), 8),
        // Saturation, not a wrapped or refused product.
        (math("MUL", json!("X"), lit(9_007_199_254_740_991)), 0),
        // X = 0 divides by zero, which is 0. X = 1 is the first value above the limit.
        (math("DIV_FLOOR", lit(10_000), json!("X")), 0),
        (math("DIV_FLOOR", square(), lit(15)), 247),
        (math("DIV_CEIL", square(), lit(15)), 247),
        (math("SUB", lit(100), json!("X")), all),
        // The choice of X doesn't cause it.
        (lit(5000), all),
        (math("ADD", square(), lit(5000)), all),
        // Reads the match.
        (math("MUL", square(), json!({"MEMORY":"n"})), all),
    ] {
        assert_eq!(
            greatest(json!([tokens(count.clone())])),
            expected,
            "{count}"
        );
    }
    assert_eq!(greatest(json!([gain(square())])), all);
    assert_eq!(
        greatest(json!([
            tokens(math("MUL", json!("X"), lit(100))),
            may(tokens(square()))
        ])),
        40
    );
    let gained = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[
        {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":
            {"op":"ADD_ABILITY","ability":tap("gained", None, json!([tokens(square())]))}}]});
    assert_eq!(greatest(json!([gained])), all);
}

/// REQ-ING-010, REQ-CORE-004: an effect nested deeper than any document can be is walked without
/// exhausting the stack.
#[test]
fn req_ing_010_deep_nesting_is_bounded() {
    let mut count = ValueExpressionAST::X;
    for _ in 0..1000 {
        count = ValueExpressionAST::Math {
            op: MathOp::Mul,
            lhs: Box::new(count),
            rhs: Box::new(ValueExpressionAST::X),
        };
    }
    let square: Instruction = serde_json::from_value(tokens(square())).expect("effect");
    let mut effect = vec![
        square,
        Instruction::Repeat {
            with_x: None,
            times: count,
            body: vec![],
        },
    ];
    for _ in 0..1000 {
        effect = vec![Instruction::If {
            cond: PredicateAST::IsCreature,
            then: effect,
            otherwise: None,
        }];
    }
    assert_eq!(possible_x(&effect), 64);
}

/// REQ-ING-010, REQ-API-002, REQ-EVENT-001; CR 107.3f, 122.6a: tokens that get several kinds of
/// counters have the same limit as others: the batch of all those counters always fits its budget.
#[test]
fn req_ing_010_token_counters_do_not_lower_the_limit() {
    let effect = |count| {
        json!([{"op":"CREATE_TOKEN","count":count,"inline":{"name":"Thing","cardTypes":["Artifact"]},
            "modifiers":{"counters":{"charge":1,"time":1}}}])
    };
    let d = device(tap("go", None, effect(square())));
    let faults = registered(&d).1;
    assert!(faults[0].contains("above the limit of 4096"), "{faults:?}");
    let mut m = Match::asking(&d, true);
    assert_eq!(m.x_range(), Some((0, MAX_CHOSEN_X)));
    m.choose(46).expect("accepted");
    m.finish(&R::No);
    assert_eq!(m.count("Thing"), 46 * 46);

    let run = |n: i64| {
        let effect = effect(json!({"LITERAL":n}));
        spell(effect)
    };
    assert_eq!(registered(&run(2049)), (true, vec![]));
    let (supported, faults) = registered(&run(4097));
    assert!(!supported);
    assert!(faults[0].contains("4096"), "{faults:?}");
}

/// REQ-CAST-001; CR 601.2d, 603.3d, 107.3f: a trigger that divides X asks for it as it is put on
/// the stack, and each target gets a share.
#[test]
fn req_cast_001_trigger_divides_x() {
    let slots = json!([{"slot":0,"min":1,"max":2,"selector":{"pred":"IS_PLAYER"}}]);
    let shots = json!([{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
        "recipients":{"ref":"TARGET","slot":0},"amount":"X","divided":true}]);
    let mut m = Match::new(&[device(enters(Some(slots), shots))]);
    m.cast("test.device");
    let q = m.until_x().expect("asked");
    assert_eq!((q.min, q.max), (1, MAX_CHOSEN_X));
    assert!(m.try_answer(number(0)).is_err());
    m.answer(number(5));
    while !matches!(m.question().payload, ChoicePayload::ChooseTargets { .. }) {
        m.default();
    }
    let both = [P1, P2].map(ChoiceTarget::Player).to_vec();
    m.answer(R::SelectTargets {
        targets: vec![both],
    });
    m.finish(&R::No);
    assert_eq!(m.life(P1) + m.life(P2), 35);
    assert!(m.life(P1) < 20 && m.life(P2) < 20);
}

/// REQ-CAST-002; CR 603.12, 107.3f, 107.3i: a reflexive trigger has the X of the ability that
/// creates it, which is asked for once, also if only that trigger uses it.
#[test]
fn req_cast_002_reflexive_trigger_uses_the_chosen_x() {
    let reflexive = json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain(json!({"LITERAL":1}))],
        "effect":[gain(json!("X"))]});
    for (effect, gained) in [
        (json!([reflexive]), 4),
        (json!([gain(json!("X")), reflexive]), 7),
    ] {
        let mut m = Match::asking(&device(tap("go", None, effect)), false);
        m.answer(number(3));
        m.finish(&R::Yes);
        assert_eq!(m.life(P1), 20 + gained);
    }
}

/// REQ-CAST-002; CR 118.12, 118.12a, 107.3f, 608.2d: a cost paid while the object resolves uses its
/// X, chosen before the cost is offered.
#[test]
fn req_cast_002_x_in_a_cost_paid_on_resolution() {
    let life = json!([{"cost":"PAY_LIFE","amount":"X"}]);
    let unless = json!({"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":life,
        "body":[gain(json!({"LITERAL":10}))]});
    let mut m = Match::new(&[spell(json!([unless]))]);
    m.cast("test.spell");
    m.until_x().expect("asked");
    let saved = m.e.serialize_state(m.id).expect("saved");
    for (pay, total) in [(true, 17), (false, 30)] {
        m.id = m.e.deserialize_state(&saved).expect("restored");
        m.answer(number(3));
        m.finish(if pay { &R::Yes } else { &R::No });
        assert_eq!(m.life(P1), total);
    }

    // "Counter target spell unless its controller pays X life."
    let counter = tap(
        "go",
        Some(json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}])),
        json!([{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"unless":life}]),
    );
    let mut m = Match::new(&[device(counter), spell(json!([gain(json!({"LITERAL":7}))]))]);
    m.cast("test.device");
    m.until_x();
    m.cast("test.spell");
    m.activate("test.device");
    m.until_x().expect("asked");
    let saved = m.e.serialize_state(m.id).expect("saved");
    for (pay, total) in [(true, 24), (false, 20)] {
        m.id = m.e.deserialize_state(&saved).expect("restored");
        m.answer(number(3));
        m.finish(if pay { &R::Yes } else { &R::No });
        assert_eq!(m.life(P1), total);
    }
}

/// "Copy target spell or ability."
fn copier() -> CardDefinitionDSL {
    let any = json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}]);
    let copy = json!([{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}]);
    card(
        "test.copier",
        "Artifact",
        "{0}",
        json!([tap("copy", Some(any), copy)]),
    )
}

impl Match {
    /// Player 1 has a creature and [`copier`], and `source` in hand.
    fn copying(source: CardDefinitionDSL) -> Match {
        let mut m = Match::new(&[source, copier(), creature("test.creature")]);
        for name in ["test.creature", "test.copier"] {
            m.cast(name);
            assert_eq!(m.until_x(), None);
        }
        m
    }
    /// Copies the only other object on the stack, once player 1 has priority.
    fn copy(&mut self) {
        while !self.can_cast() {
            self.default();
        }
        self.activate("test.copier");
    }
}

/// REQ-CAST-003, REQ-CAST-001; CR 707.10, 107.3f: a copy of a spell, of an activated or of a
/// triggered ability has the X that was announced, and its controller is not asked. The target
/// stays legal for the original, which resolves after the copy (CR 608.2b).
#[test]
fn req_cast_003_announced_x_is_copied() {
    let effect = || json!([gain(json!("X"))]);
    let spell = aimed(power("EQ"), effect());
    let activated = device(tap("go", Some(power("EQ")), effect()));
    let triggered = device(enters(Some(power("EQ")), effect()));
    for (i, source) in [spell, activated, triggered].into_iter().enumerate() {
        let name = source.card_def_id.clone();
        let mut m = Match::copying(source);
        m.cast(&name);
        if i == 1 {
            assert_eq!(m.until_x(), None);
            m.activate(&name);
        } else if i == 2 {
            m.until_x().expect("asked as it is put on the stack");
        }
        m.choose(2).expect("accepted");
        m.copy();
        m.finish(&R::No);
        assert_eq!(m.life(P1), 24, "{i}");
    }
}

/// REQ-CAST-003, REQ-CAST-002; CR 707.10, 107.3f: a copy of an ability whose X is chosen on
/// resolution has an X of its own, and the original asks for its X as well.
#[test]
fn req_cast_003_copied_ability_chooses_its_own_x_on_resolution() {
    let mut m = Match::copying(device(tap("go", None, json!([gain(json!("X"))]))));
    m.cast("test.device");
    assert_eq!(m.until_x(), None);
    m.activate("test.device");
    m.copy();
    for (x, life) in [(5, 25), (30, 55)] {
        m.until_x().expect("asked");
        m.answer(number(x));
        assert_eq!(m.life(P1), life);
    }
    m.finish(&R::No);
}

/// REQ-ING-008, REQ-API-002; CR 107.3f: an UNSUPPORTED definition that a sandbox command puts onto
/// the battlefield doesn't stall the match either: every X is accepted, and only the instruction
/// that is above a limit with it does nothing.
#[test]
fn req_ing_008_spawned_unsupported_definition_does_not_stall_the_match() {
    use crate::sandbox::{SandboxCommand, SandboxRequest};
    let [d, ..] = later_tokens(&square());
    for (x, made, life) in [(3, 9, 24), (255, 0, 276)] {
        let mut m = Match::with_policy(std::slice::from_ref(&d), true);
        let command = SandboxCommand::SpawnCard {
            card_def_id: "test.device".into(),
            zone: crate::zones::ZoneId::Battlefield,
            position: crate::zones::Position::Top,
            owner: P1,
            controller: P1,
            face_down: false,
        };
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: true,
        };
        m.e.execute_sandbox_command(m.id, &request)
            .expect("spawned");
        m.activate("test.device");
        m.until_x().expect("asked");
        m.choose(x).expect("accepted");
        m.finish(&R::Yes);
        // The instructions around the tokens are carried out with every X.
        assert_eq!((m.count("Thing"), m.life(P1)), (made, life), "{x}");
    }
}

/// REQ-ING-008, REQ-ING-010; CR 107.3f: a compiled database that claims support for an ability
/// that can't carry out a great X is not believed, and one with a possible X is.
#[test]
fn req_ing_008_compiled_database_route_checks_a_chosen_x() {
    use crate::api::artifact::CompiledDatabase;
    for (count, ok) in [(json!("X"), true), (square(), false)] {
        let mut d = device(tap("go", None, json!([tokens(count)])));
        d.source.rules_baseline = RulesEngine::new().engine_info().rules_baseline;
        let d = d.seal().expect("seals");
        let cards = [(d.card_def_id.clone(), d)].into();
        let bytes = CompiledDatabase::encode(
            &cards,
            &Default::default(),
            &Default::default(),
            Default::default(),
            |_| Ok(vec![]),
        )
        .expect("encodes");
        let mut e = RulesEngine::new();
        let database = CardDatabaseArtifact::from_bytes(&bytes).expect("reads");
        let report = e.register_card_database(database);
        assert!(report.rejected.is_empty(), "{report:?}");
        let card = e.card_definition("test.device").expect("kept by name");
        assert_eq!(card.support_status != SupportStatus::Unsupported, ok);
        assert_eq!(!card.faces[0].abilities.is_empty(), ok);
    }
}

#[test]
fn stack_prohibition_protects_only_its_spell_during_resolution() {
    for protected in [false, true] {
        let target = json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}}]);
        let counter = json!([{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}}]);
        let mut abilities =
            vec![json!({"kind":"SPELL","abilityId":"gain","effect":[gain(json!({"LITERAL":3}))]})];
        if protected {
            abilities.push(json!({"kind":"STATIC","abilityId":"protect","functionsIn":["STACK"],"effects":[{"type":"RULE","kind":"PROHIBITION","action":"COUNTER","objects":{"ref":"SELF"}}]}));
        }
        let mut m = Match::new(&[
            device(tap("go", Some(target), counter)),
            card("test.spell", "Sorcery", "{0}", json!(abilities)),
        ]);
        m.cast("test.device");
        assert_eq!(m.until_x(), None);
        m.cast("test.spell");
        m.activate("test.device");
        assert_eq!(m.until_x(), None);
        assert_eq!(m.life(P1), if protected { 23 } else { 20 });
    }
}

#[test]
fn split_cast_resolves_only_selected_half() {
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let half = |id: &str, n| {
        card(
            id,
            "Sorcery",
            "{0}",
            json!([{"kind":"SPELL","abilityId":id,"effect":[gain(json!({"LITERAL":n}))]}]),
        )
    };
    let mut split = half("test.left", 2);
    split.layout = LayoutBehavior::Split;
    split.faces[0].face_kind = FaceKind::LeftHalf;
    let mut right = half("test.right", 5).faces.remove(0);
    right.face_kind = FaceKind::RightHalf;
    split.faces.push(right);
    let split = split.seal().unwrap();
    for (index, life) in [(0, 22), (1, 25)] {
        let mut m = Match::new(std::slice::from_ref(&split));
        let action = m
            .casts()
            .into_iter()
            .find(|a| matches!(a, R::InitiateCast{face_index,..} if *face_index==index))
            .expect("half offered");
        m.answer(action);
        assert_eq!(m.until_x(), None);
        assert_eq!(m.life(P1), life);
    }
}

#[test]
fn prototype_keeps_selected_stats_after_resolution() {
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let mut d = card("test.prototype", "Creature", "{0}", json!([]));
    d.layout = LayoutBehavior::Prototype;
    d.faces[0].power = Some(ValueExpressionAST::Literal(6));
    d.faces[0].toughness = Some(ValueExpressionAST::Literal(6));
    let mut alt = d.faces[0].clone();
    alt.face_kind = FaceKind::Prototype;
    alt.power = Some(ValueExpressionAST::Literal(2));
    alt.toughness = Some(ValueExpressionAST::Literal(3));
    d.faces.push(alt);
    let d = d.seal().unwrap();
    for (index, power) in [(0, 6), (1, 2)] {
        let mut m = Match::new(std::slice::from_ref(&d));
        let action=m.casts().into_iter().find(|a| matches!(a, R::InitiateCast{object,face_index,..} if *face_index==index && m.named(*object,"test.prototype"))).expect("form offered");
        m.answer(action);
        assert_eq!(m.until_x(), None);
        let v = m.view();
        let stats = &v["zones"]["battlefield"][0]["evaluatedCharacteristics"];
        assert_eq!(stats["power"], power, "{stats}");
    }
}
