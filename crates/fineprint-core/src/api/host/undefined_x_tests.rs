// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An X that no cost announces and nothing defines (CR 107.3f). Synthetic definitions only.
use super::undefined_x::{MAX_CHOSEN_X, UNDEFINED_X_RULE, uses_x};
use crate::api::CardDatabaseArtifact;
use crate::api::test_support::{P1, P2, config, defs};
use crate::api::{ForkOptions, GameOver, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R, ChoiceValue, PendingChoiceRequest};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::support::{CardOverride, Change};
use crate::view::Viewer;
use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn card(id: &str, kind: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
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

fn spell(effect: Value) -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":effect}]);
    card("test.spell", "Sorcery", "{0}", run)
}

fn aimed(targets: Value, effect: Value) -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"run","targets":targets,"effect":effect}]);
    card("test.spell", "Sorcery", "{0}", run)
}

fn enters(targets: Option<Value>, effect: Value) -> Value {
    let mut a = json!({"kind":"TRIGGERED","abilityId":"enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":effect});
    if let Some(targets) = targets {
        a["targets"] = targets;
    }
    a
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount})
}

fn power(cmp: &str) -> Value {
    json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"POWER","cmp":cmp,"value":"X"}]}}])
}

fn destroy() -> Value {
    json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}})
}

fn number(n: i64) -> R {
    R::SubmitChoiceValue {
        value: ChoiceValue::Number(n),
    }
}

fn is_x(q: &PendingChoiceRequest) -> bool {
    q.reason.cr == UNDEFINED_X_RULE
}

/// Player 1 opens with all these cards in hand.
struct Match {
    e: RulesEngine,
    id: MatchSessionId,
}

impl Match {
    fn new(cards: &[CardDefinitionDSL]) -> Match {
        Match::with_policy(cards, false)
    }
    /// `unsupported`: the first card is, and the format only warns about it.
    fn with_policy(cards: &[CardDefinitionDSL], unsupported: bool) -> Match {
        let mut e = RulesEngine::new();
        let filler = card("test.filler", "Artifact", "{0}", json!([]));
        let mut all = cards.to_vec();
        all.push(filler);
        assert!(e.register_card_definitions(all.clone()).rejected.is_empty());
        for d in &all {
            let d = e.card_definition(&d.card_def_id).expect("registered");
            assert_eq!(d.support_status == SupportStatus::Unsupported, unsupported);
            if unsupported {
                break;
            }
        }
        let entry = |d: &CardDefinitionDSL, count| DeckEntry {
            card_def_id: d.card_def_id.clone(),
            count,
        };
        let mut main: Vec<_> = cards.iter().map(|d| entry(d, 1)).collect();
        main.push(entry(&all[cards.len()], 5));
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.starting_hand_size = main.iter().map(|m| m.count).sum();
        c.starting_player = Some(P1);
        if unsupported {
            c.format.card_policy.on_unsupported = PolicyAction::Warn;
        }
        c.decks = vec![
            DeckSubmission {
                command_zone: vec![],
                main,
                sideboard: vec![],
            };
            2
        ];
        let id = e.create_match(c, 3).expect("match");
        let mut m = Match { e, id };
        while !m.can_cast() {
            m.default();
        }
        m
    }
    fn question(&self) -> PendingChoiceRequest {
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
    fn can_cast(&self) -> bool {
        !self.casts().is_empty()
    }
    fn view(&self) -> Value {
        json!(self.e.get_omniscient_state(self.id).expect("state"))
    }
    fn try_answer(&mut self, response: R) -> Result<Option<GameOver>, crate::api::ApiError> {
        let q = self.question();
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        self.e
            .submit_action(self.id, q.chooser, action)
            .map(|r| r.game_over)
    }
    fn answer(&mut self, response: R) {
        self.try_answer(response).expect("accepted");
    }
    fn default(&mut self) {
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
    fn cast(&mut self, name: &str) {
        let action = self.offers(name).expect("offered");
        self.answer(action);
    }
    fn offers(&self, name: &str) -> Option<R> {
        self.casts().into_iter().find(|a| match a {
            R::InitiateCast { object, .. } | R::Activate { object, .. } => {
                self.named(*object, name)
            }
            _ => false,
        })
    }
    /// Answers with the default until an X is asked for or the stack is empty at a priority
    /// decision of player 1. Returns the X question.
    fn until_x(&mut self) -> Option<PendingChoiceRequest> {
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
    fn life(&self, p: PlayerId) -> i64 {
        let v = self.view();
        let all = v["players"].as_array().expect("players").clone();
        let mine = all
            .iter()
            .find(|x| x["playerId"] == format!("PLAYER_{}", p.get()));
        mine.expect("player")["life"].as_i64().expect("life")
    }
    fn hash(&self) -> Value {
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
