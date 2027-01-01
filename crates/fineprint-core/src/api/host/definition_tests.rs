// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A match goes on whatever its definitions say, and a wrong answer is asked again (docs/DECISIONS.md
//! "#412 — What a match does when a definition can't be carried out"). Synthetic definitions only.
//!
//! Registration refuses some of these cards. The matches let them in with a warning, as a casual
//! host can.
use super::undefined_x_tests::card;
use crate::api::test_support::{P1, P2, config};
use crate::api::{ApiError, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::loops::{DEFINITION_ERROR, WORK_LIMIT_EXCEEDED};
use crate::view::Viewer;
use fineprint_base::ids::ObjectId;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior, SupportStatus};
use serde_json::{Value, json};

const BROKEN: &str = DEFINITION_ERROR;
const LIMIT: &str = WORK_LIMIT_EXCEEDED;

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}
/// 2^63 - 1.
fn max() -> Value {
    let l = lit((1i64 << 53) - 1);
    json!({"MATH":{"op":"MUL","lhs":l,"rhs":l}})
}
/// 2^63 - 1001.
fn huge() -> Value {
    json!({"MATH":{"op":"SUB","lhs":max(),"rhs":lit(1000)}})
}
fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn itself() -> Value {
    json!({"ref":"SELF"})
}
fn foe() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}
fn gain(v: &Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":v})
}
/// `x` between two gains, of 1 and of 2 life.
fn between(x: &Value) -> Value {
    json!([gain(&lit(1)), x, gain(&lit(2))])
}
fn enters(effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":"enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":itself()}},"effect":effect})
}
fn taps(effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"taps","cost":[{"cost":"TAP_SOURCE"}],"effect":effect})
}
fn thing(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Artifact", "{0}", abilities)
}
fn creature(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", "{0}", abilities)
}
fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":effect}]);
    card(id, "Sorcery", "{0}", run)
}
fn land(id: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = card(id, "Land", "{0}", abilities);
    d.faces[0].mana_cost = None;
    d.seal().expect("seals")
}
fn put(kind: &str, n: &Value) -> Value {
    json!({"op":"PUT_COUNTERS","kind":kind,"count":n,"objects":itself()})
}
fn hit(to: Value, n: &Value) -> Value {
    json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":to,"amount":n})
}
fn keyword(id: &str, name: &str) -> Value {
    json!({"kind":"KEYWORD","abilityId":id,"keyword":name})
}
/// Values that parse but that nothing can evaluate.
fn unknown() -> [Value; 2] {
    [
        json!({"ATTR":{"ref":"BOUND","var":"$Z","attr":"POWER"}}),
        json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"textToken":"nope"}}}),
    ]
}
fn at_least_zero(v: &Value) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":v,"rhs":lit(0)})
}
fn lasting(layer: &str, modification: &Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"CHAR","layer":layer,"affected":itself(),"modification":modification}]})
}
fn fixed(affected: &Value, layer: &str, modification: &Value) -> Value {
    json!({"kind":"STATIC","abilityId":"fixed","functionsIn":["BATTLEFIELD"],
        "effects":[{"type":"CHAR","layer":layer,"affected":affected,"modification":modification}]})
}
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn broken_static() -> Value {
    let power = json!({"op":"MODIFY_PT","power":unknown()[0],"toughness":0});
    fixed(&creatures(), "7c", &power)
}
fn replaces(event: &str, affected: Value, op: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"instead","functionsIn":["BATTLEFIELD"],
        "match":{"event":event,"affected":affected},"replaceWith":[op]})
}

struct Match {
    e: RulesEngine,
    id: MatchSessionId,
}

impl Match {
    /// Player 1 starts and holds every card of `cards`; `library` fillers are left to draw.
    fn new(cards: &[CardDefinitionDSL], library: u32) -> Match {
        let mut e = RulesEngine::new();
        let filler = thing("test.filler", json!([]));
        let mut all = cards.to_vec();
        all.push(filler);
        let report = e.register_card_definitions(all.clone());
        assert!(report.rejected.is_empty(), "{report:?}");
        let last = cards.len();
        let main = all.iter().enumerate().map(|(i, d)| DeckEntry {
            card_def_id: d.card_def_id.clone(),
            count: if i == last { 12 } else { 1 },
        });
        let deck = DeckSubmission {
            leader_colors: Default::default(),
            card_colors: Default::default(),
            sticker_sheets: Vec::new(),
            command_zone: vec![],
            main: main.collect(),
            sideboard: vec![],
        };
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.deck.max_copies = 60;
        c.format.starting_hand_size = last as u32 + 12 - library;
        c.format.card_policy.on_unsupported = PolicyAction::Warn;
        c.starting_player = Some(P1);
        c.decks = vec![deck; 2];
        for seed in 0..5000 {
            let id = e.create_match(c.clone(), seed).expect("match");
            let m = Match { e, id };
            let hand = m.state()["zones"]["hands"]["PLAYER_1"].to_string();
            if cards
                .iter()
                .all(|d| hand.contains(&format!("\"{}\"", d.card_def_id)))
            {
                return m;
            }
            e = m.e;
        }
        panic!("no such hand")
    }

    fn state(&self) -> Value {
        self.state_of(self.id)
    }

    fn state_of(&self, id: MatchSessionId) -> Value {
        let mut state = json!(self.e.get_omniscient_state(id).expect("state"));
        state["matchId"] = Value::Null;
        state
    }

    fn pending(&self) -> Option<PendingChoiceRequest> {
        self.e.get_pending_choice(self.id).expect("session")
    }

    fn answer(&mut self, response: R) -> Result<(), ApiError> {
        let q = self.pending().expect("question");
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        self.e.submit_action(self.id, q.chooser, action).map(drop)
    }

    fn life(&self, player: usize) -> i64 {
        self.state()["players"][player]["life"]
            .as_i64()
            .expect("life")
    }

    /// The definition id of `object` in `state`.
    fn name(state: &Value, object: ObjectId) -> String {
        fn find(v: &Value, id: &str) -> Option<String> {
            match v {
                Value::Object(m) if m.get("objectId").is_some_and(|x| x == id) => {
                    m.get("cardDefId").and_then(Value::as_str).map(Into::into)
                }
                Value::Object(m) => m.values().find_map(|v| find(v, id)),
                Value::Array(a) => a.iter().find_map(|v| find(v, id)),
                _ => None,
            }
        }
        let id = format!("OBJ_{}", object.get());
        find(&state["zones"], &id).unwrap_or_default()
    }

    /// The permanents of player 1 and 2 with this definition.
    fn permanents(&self, name: &str) -> Vec<Value> {
        let all = self.state()["zones"]["battlefield"].clone();
        let all = all.as_array().expect("battlefield").iter();
        all.filter(|o| o["cardDefId"] == name).cloned().collect()
    }

    /// The kinds of the faults that the last answer reported. Every viewer sees the same ones and
    /// none of them a detail (REQ-CORE-004).
    fn faults(&self) -> Vec<String> {
        let seen = |viewer| {
            let events = self.e.get_domain_events(self.id, viewer).expect("events");
            let events = json!(events);
            let faults = events.as_array().expect("events").iter();
            let faults = faults.filter(|e| e["type"] == "EngineFaultEvent");
            faults
                .map(|e| {
                    assert_eq!(e["details"], Value::Null);
                    e["kind"].as_str().expect("kind").to_owned()
                })
                .collect::<Vec<_>>()
        };
        let own = seen(Viewer::Player(P1));
        assert_eq!(own, seen(Viewer::Player(P2)));
        assert_eq!(own, seen(Viewer::Spectator));
        own
    }

    /// The offered action of player 1 that `step` names: a card, a card and a cast mode after "@",
    /// or a permanent after "!".
    fn action(&self, q: &PendingChoiceRequest, step: &str) -> Option<R> {
        let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
            return None;
        };
        let state = self.state();
        let wanted = |a: &&R| match a {
            R::InitiateCast {
                object, cast_mode, ..
            } => {
                let name = Self::name(&state, *object);
                name == step || format!("{name}@{cast_mode}") == step
            }
            R::PlayLand { object, .. } => Self::name(&state, *object) == step,
            R::Activate { object, .. } => {
                step.strip_prefix('!') == Some(&Self::name(&state, *object))
            }
            _ => false,
        };
        actions.iter().find(wanted).cloned()
    }

    /// Whether player 1 has priority in a main phase with an empty stack.
    fn is_open(&self, q: &PendingChoiceRequest) -> bool {
        let v = self.state();
        matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && q.chooser == P1
            && v["zones"]["stack"] == json!([])
            && v["turnInfo"]["phase"]
                .as_str()
                .is_some_and(|p| p.contains("MAIN"))
    }

    /// The answer that brings the match forward without the script.
    fn usual(q: &PendingChoiceRequest) -> R {
        match &q.payload {
            ChoicePayload::PriorityAction { .. } => R::PassPriority,
            ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
            ChoicePayload::DeclareAttackers { attackers, .. } => R::SubmitAttackers {
                attacks: attackers.iter().map(|(a, t)| (*a, t[0])).collect(),
            },
            _ => q.default_on_timeout.clone(),
        }
    }

    /// Carries out `script` and goes on until `turn` is over or the game is. No answer is refused.
    /// Returns the faults, those of one answer together.
    fn run(&mut self, script: &[&str], turn: u64, by_timeout: bool) -> Vec<Vec<String>> {
        let mut script = script.iter();
        let mut next = script.next();
        let mut faults = vec![];
        for _ in 0..500 {
            let Some(q) = self.pending() else {
                break;
            };
            if self.state()["turnInfo"]["turnNumber"].as_u64() > Some(turn) {
                break;
            }
            let step = next.filter(|_| self.is_open(&q));
            if let Some(a) = step.and_then(|s| self.action(&q, s)) {
                next = script.next();
                self.answer(a).expect("an offered action is accepted");
            } else if by_timeout && !matches!(q.payload, ChoicePayload::MulliganDecision { .. }) {
                self.e
                    .submit_timeout(self.id, q.chooser)
                    .expect("a timeout gets past");
            } else {
                self.answer(Self::usual(&q)).expect("no refusal");
            }
            let new = self.faults();
            if !new.is_empty() {
                faults.push(new);
            }
            if by_timeout {
                continue;
            }
            // REQ-CORE-006. Whatever is registered now can be hashed, saved and restored.
            let saved = self.e.serialize_state(self.id).expect("saved");
            let copy = self.e.deserialize_state(&saved).expect("restored");
            assert_eq!(self.state_of(copy), self.state());
        }
        assert_eq!(next, None, "not every step was offered");
        faults
    }
}

/// Plays `script` twice, with answers and by timeouts. Both go the same way.
fn play(cards: &[CardDefinitionDSL], script: &[&str], turn: u64) -> (Match, Vec<Vec<String>>) {
    let mut m = Match::new(cards, 6);
    let faults = m.run(script, turn, false);
    let mut other = Match::new(cards, 6);
    let same = other.run(script, turn, true);
    if turn == 1 {
        assert_eq!(faults, same);
        assert_eq!(m.life(0), other.life(0));
    }
    (m, faults)
}

/// One resolution leaves out `x`: what is before and after it is carried out, and one public fault
/// of `kind` is reported. The next resolution is not affected.
fn left_out(what: &str, x: &Value, kind: &str) {
    println!("{what}");
    for ability in [enters(between(x)), taps(between(x))] {
        let mut script = vec!["test.maker"];
        if ability["kind"] == "ACTIVATED" {
            script.push("!test.maker");
        }
        script.push("test.next");
        let cards = [
            creature_or_thing(&ability),
            thing("test.next", json!([enters(json!([gain(&lit(4))]))])),
        ];
        let (m, faults) = play(&cards, &script, 1);
        assert_eq!(faults, [[kind]], "{what}");
        assert_eq!(m.life(0), 27, "{what}");
        assert_eq!(m.permanents("test.maker").len(), 1, "{what}");
        assert_eq!(m.permanents("test.next").len(), 1, "{what}");
    }
}

fn creature_or_thing(ability: &Value) -> CardDefinitionDSL {
    thing("test.maker", json!([ability]))
}

// REQ-API-002, REQ-DSL-010, REQ-NET-004, REQ-CORE-004. CR 101.3, 609.3, 608.2c.
#[test]
fn req_api_002_token_instructions_that_cannot_be_read_are_left_out() {
    let inline = |spec: Value| json!({"op":"CREATE_TOKEN","count":lit(1),"inline":spec});
    let copy = |e: Value| json!({"op":"CREATE_COPY_TOKEN","of":itself(),"except":e});
    let mut odd = inline(json!({"name":"Thing","cardTypes":["Artifact"]}));
    odd["modifiers"] = json!({"nonsense":1});
    let inner = json!([taps(json!([gain(&lit(1))]))]);
    for (what, x) in [
        (
            "inline key",
            inline(json!({"name":"Thing","cardTypes":["Artifact"],"nonsense":1})),
        ),
        (
            "object as an ability",
            inline(json!({"name":"Thing","cardTypes":["Artifact"],"abilities":inner})),
        ),
        ("modifiers key", odd),
        (
            "tokenDef",
            json!({"op":"CREATE_TOKEN","count":lit(1),"tokenDef":"no.such.token"}),
        ),
        (
            "predefined kind",
            json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Nonsense","count":lit(1)}),
        ),
        ("except key", copy(json!({"nonsense":1}))),
        (
            "except text",
            copy(json!({"addSubtypes":{"ability":inner}})),
        ),
        ("except abilities", copy(json!({"abilities":inner}))),
        ("except empty type", copy(json!({"cardTypes":[""]}))),
    ] {
        left_out(what, &x, BROKEN);
    }
}

// REQ-API-002, REQ-LAYER-003, REQ-NET-004. CR 101.3, 609.3.
#[test]
fn req_api_002_continuous_effects_that_cannot_be_read_are_left_out() {
    let ability = |a: Value| json!({"op":"ADD_ABILITY","ability":a});
    let text = |category: &str, from: &str, to: &str| json!({"op":"REPLACE_TEXT_WORD","category":category,"from":from,"to":to});
    let mut unnamed = taps(json!([gain(&lit(1))]));
    unnamed
        .as_object_mut()
        .expect("ability")
        .remove("abilityId");
    let mut dangling = lasting("6", &json!({"op":"ADD_KEYWORD","keyword":"FLYING"}));
    dangling["effects"][0]["affected"] = json!({"sameAsLayer":"4"});
    let member = json!({"kind":"ACTIVATED","abilityId":{"no":1},"cost":[],"effect":[]});
    for (what, x) in [
        (
            "member that is no ability",
            lasting("6", &json!({"op":"ADD_ABILITIES","abilities":[member]})),
        ),
        ("ability without an id", lasting("6", &ability(unnamed))),
        ("empty word", lasting("3", &text("COLOR_WORD", "", "green"))),
        (
            "card name",
            lasting("3", &text("CARD_NAME", "one", "other")),
        ),
        (
            "SET_TYPES",
            lasting("4", &json!({"op":"SET_TYPES","cardTypes":7})),
        ),
        (
            "ADD_TYPES",
            lasting("4", &json!({"op":"ADD_TYPES","subtypes":{"no":1}})),
        ),
        (
            "SET_COLORS",
            lasting("5", &json!({"op":"SET_COLORS","colors":["teal"]})),
        ),
        (
            "REMOVE_KEYWORD",
            lasting("6", &json!({"op":"REMOVE_KEYWORD","keyword":7})),
        ),
        ("unknown op", lasting("6", &json!({"op":"NONSENSE"}))),
        (
            "wrong layer",
            lasting("4", &json!({"op":"ADD_KEYWORD","keyword":"FLYING"})),
        ),
        ("dangling sameAsLayer", dangling),
    ] {
        left_out(what, &x, BROKEN);
    }
}

// REQ-API-002, REQ-LAYER-003, REQ-CORE-006. An ability with a name that no keyword can have is
// granted or left out, and nothing that reads it later stops the match.
#[test]
fn req_api_002_granted_ability_with_a_bad_name_never_stops_the_match() {
    for name in ["", "no such", "\u{221e}"] {
        let granted = json!({"op":"ADD_ABILITY","ability":keyword("odd", name)});
        let maker = thing(
            "test.maker",
            json!([taps(between(&lasting("6", &granted)))]),
        );
        let cards = [maker, creature("test.next", json!([]))];
        let (m, faults) = play(&cards, &["test.maker", "!test.maker", "test.next"], 1);
        assert_eq!(m.life(0), 23, "{name}");
        assert_eq!(faults, [[BROKEN]], "{name}");
        assert_eq!(m.permanents("test.next").len(), 1);
    }
}

// REQ-API-002, REQ-DSL-010, REQ-NET-004. CR 101.3, 609.3. The amount is read after the token was
// made, and the token goes back too.
#[test]
fn req_api_002_empowering_with_a_bad_number_is_left_out() {
    for n in unknown() {
        let x = json!({"op":"EMPOWER_ALLY","n":n});
        left_out("EMPOWER_ALLY", &x, BROKEN);
        let maker = thing("test.maker", json!([enters(between(&x))]));
        let (m, _) = play(&[maker], &["test.maker"], 1);
        assert_eq!(
            m.state()["zones"]["battlefield"].as_array().map(Vec::len),
            Some(1)
        );
    }
}

// REQ-CAST-001, REQ-NET-004. CR 734.1, 702.96c, 702.148b. A cast mode that rewrites the text of the
// spell reverses the casting if the definition makes that impossible. The ordinary mode is unharmed.
#[test]
fn req_cast_001_cast_mode_with_an_impossible_text_is_reversed() {
    let mode = |name: &str| {
        json!({"kind":"KEYWORD","abilityId":"mode","keyword":name,
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}})
    };
    // A target of a slot that the ability doesn't have.
    let lost = json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":9}});
    let run = |effect: Value| json!({"kind":"SPELL","abilityId":"run","effect":effect});
    let overload = card(
        "test.maker",
        "Sorcery",
        "{0}",
        json!([mode("OVERLOAD"), run(json!([gain(&lit(1)), lost]))]),
    );
    let mut cleave = card(
        "test.maker",
        "Sorcery",
        "{0}",
        json!([mode("CLEAVE"), run(json!([gain(&lit(1))]))]),
    );
    cleave.faces[0].text = serde_json::from_value(json!([
        {"id":"t","kind":"LITERAL","text":"one] two"}]))
    .expect("text");
    let cleave = cleave.seal().expect("seals");
    for (d, name) in [(overload, "OVERLOAD"), (cleave, "CLEAVE")] {
        let mut m = Match::new(&[d], 6);
        let step = format!("test.maker@{name}");
        for _ in 0..200 {
            let q = m.pending().expect("question");
            if let Some(a) = Some(())
                .filter(|()| m.is_open(&q))
                .and_then(|()| m.action(&q, &step))
            {
                let before = m.state()["zones"]["hands"].clone();
                m.answer(a).expect("an offered action is accepted");
                // The modes, targets and costs of the casting, if it asks for them.
                while m.faults().is_empty() {
                    let q = m.pending().expect("question");
                    let mut a = Match::usual(&q);
                    if let R::ConfigureCosts { alternative, .. } = &mut a {
                        *alternative = Some(0);
                    }
                    m.answer(a).expect("no refusal");
                }
                assert_eq!(m.faults(), [BROKEN], "{name}");
                assert_eq!(m.state()["zones"]["stack"], json!([]), "{name}");
                assert_eq!(m.state()["zones"]["hands"], before, "{name}");
                assert_eq!(m.life(0), 20, "{name}");
                assert!(m.is_open(&m.pending().expect("priority")), "{name}");
                break;
            }
            m.answer(Match::usual(&q)).expect("no refusal");
        }
        assert!(!m.faults().is_empty(), "{name} was not offered");
    }
}

// REQ-API-002, REQ-DSL-005, REQ-CAST-002, REQ-NET-004. CR 101.3, 609.3, 608.2c.
#[test]
fn req_api_002_values_and_players_that_cannot_be_evaluated_are_left_out() {
    let nobody = json!({"ref":"BOUND","var":"$Z"});
    for v in unknown() {
        left_out("GAIN_LIFE", &gain(&v), BROKEN);
        let shield = json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},"amount":v});
        left_out("PREVENT", &shield, BROKEN);
    }
    let sacrifice = json!({"op":"SACRIFICE","player":nobody,"selector":{"zones":["BATTLEFIELD"]},
        "count":lit(1)});
    left_out("SACRIFICE", &sacrifice, BROKEN);
    let mode = json!({"op":"CHOOSE_MODE","chooser":nobody,"min":1,"max":1,
        "modes":[{"id":"m","effect":[gain(&lit(1))]}]});
    left_out("CHOOSE_MODE", &mode, BROKEN);
    for kind in ["OBJECTS", "MODE", "NUMBER"] {
        let vote = json!({"op":"VOTE","voters":{"players":"ALL_PLAYERS"},
            "choice":{"chooser":me(),"kind":kind},"store":"v"});
        left_out(kind, &vote, BROKEN);
    }
}

// REQ-API-002. A trigger with an instruction that the host doesn't have is never put on the stack,
// as before, and a direct use of the instruction is left out.
#[test]
fn req_api_002_unknown_native_effect_never_stops_the_match() {
    let native = json!({"op":"NATIVE_EFFECT","id":"native.nope","version":1,"params":{}});
    let maker = thing("test.maker", json!([enters(between(&native))]));
    let (m, _) = play(&[maker], &["test.maker"], 1);
    assert_eq!(m.life(0), 20);
    assert_eq!(m.permanents("test.maker").len(), 1);
}

// REQ-DSL-010, REQ-CAST-002. CR 608.2c. A flow instruction whose own condition can't be evaluated
// does nothing; one inside it that can't be carried out is left out alone.
#[test]
fn req_dsl_010_flow_instructions_leave_out_the_smallest_part() {
    let v = &unknown()[0];
    let cond = json!({"op":"IF","cond":at_least_zero(v),"then":[gain(&lit(8))]});
    let repeat = json!({"op":"REPEAT","times":v,"body":[gain(&lit(8))]});
    for (x, life) in [
        (cond, 23),
        (repeat, 23),
        (
            json!({"op":"IF","cond":at_least_zero(&lit(1)),"then":[gain(&lit(8)), gain(v)]}),
            31,
        ),
        (
            json!({"op":"REPEAT","times":lit(3),"body":[gain(v), gain(&lit(8))]}),
            47,
        ),
    ] {
        let maker = thing("test.maker", json!([enters(between(&x))]));
        let (m, faults) = play(&[maker], &["test.maker"], 1);
        assert_eq!(m.life(0), life, "{x}");
        assert_eq!(faults, [[BROKEN]], "{x}");
    }
}

// REQ-CORE-001, REQ-NET-004, REQ-API-002. Life, counters and marked damage stay at the end of the
// 64-bit range, at both ends, and the match goes on.
#[test]
fn req_core_001_numbers_stay_at_the_end_of_their_range() {
    let top = i64::MAX;
    let one = |effect: Value| creature("test.maker", json!([enters(effect)]));

    let (m, faults) = play(
        &[one(json!([gain(&max()), gain(&max())]))],
        &["test.maker"],
        1,
    );
    assert_eq!((m.life(0), faults), (top, vec![vec![LIMIT.to_owned()]]));

    let lose = json!({"op":"LOSE_LIFE","player":foe(),"amount":max()});
    let (m, faults) = play(
        &[one(json!([lose, lose, gain(&lit(2))]))],
        &["test.maker"],
        1,
    );
    assert_eq!((m.life(1), m.life(0)), (i64::MIN, 22));
    assert_eq!(faults, [[LIMIT]]);

    let twice = json!([hit(foe(), &max()), hit(foe(), &max())]);
    let (m, faults) = play(&[one(twice.clone())], &["test.maker"], 1);
    assert_eq!(
        (m.life(1), faults),
        (i64::MIN, vec![vec![LIMIT.to_owned()]])
    );

    let infects = json!([keyword("k", "INFECT"), enters(twice)]);
    let (m, faults) = play(&[creature("test.maker", infects)], &["test.maker"], 1);
    assert_eq!(faults, [[LIMIT]]);
    assert_eq!(m.life(1), 20);
    assert_eq!(m.state()["players"][1]["counters"]["poison"], json!(top));

    let own = json!([hit(itself(), &max()), hit(itself(), &max()), gain(&lit(2))]);
    let (m, faults) = play(&[one(own)], &["test.maker"], 1);
    assert_eq!((m.life(0), faults), (22, vec![vec![LIMIT.to_owned()]]));
    assert!(m.permanents("test.maker").is_empty(), "it is destroyed");

    let puts = json!([
        put("charge", &huge()),
        gain(&lit(1)),
        put("charge", &huge())
    ]);
    let (m, faults) = play(&[one(puts)], &["test.maker"], 1);
    assert_eq!((m.life(0), faults), (21, vec![vec![LIMIT.to_owned()]]));
    assert_eq!(
        m.permanents("test.maker")[0]["counters"]["charge"],
        json!(top)
    );
}

// REQ-CORE-001, REQ-EVENT-001, REQ-NET-004. CR 614.1. A doubling effect is applied, up to the end
// of the range.
#[test]
fn req_core_001_doubled_counters_stay_at_the_end_of_their_range() {
    let any = json!({"pred":"IS_CARD_OR_TOKEN"});
    let doubles = replaces(
        "COUNTERS_PUT",
        any,
        json!({"op":"MODIFY_EVENT","set":{"multiply":2}}),
    );
    let cards = [
        thing("test.doubler", json!([doubles])),
        thing(
            "test.maker",
            json!([enters(between(&put("charge", &huge())))]),
        ),
    ];
    let (m, faults) = play(&cards, &["test.doubler", "test.maker"], 1);
    assert_eq!((m.life(0), faults), (23, vec![vec![LIMIT.to_owned()]]));
    let counters = &m.permanents("test.maker")[0]["counters"]["charge"];
    assert_eq!(*counters, json!(i64::MAX));
}

// REQ-CORE-001, REQ-NET-004, REQ-API-002. CR 510.2. Combat damage from two sources, whose sum
// leaves the range, is dealt, outside any resolution.
#[test]
fn req_core_001_combat_damage_of_two_sources_is_dealt() {
    for (word, n, two) in [
        ("TRAMPLE", huge(), true),
        ("INFECT", huge(), true),
        ("LIFELINK", max(), false),
    ] {
        let big = |id: &str| {
            let grows = enters(json!([put("+1/+1", &n)]));
            creature(
                id,
                json!([keyword("h", "HASTE"), keyword("k", word), grows]),
            )
        };
        let mut cards = vec![big("test.one")];
        let mut script = vec!["test.one"];
        if two {
            cards.push(big("test.other"));
            script.push("test.other");
        }
        let mut m = Match::new(&cards, 6);
        let faults = m.run(&script, 1, false);
        assert!(faults.iter().all(|f| f == &[LIMIT]), "{word} {faults:?}");
        assert!(!faults.is_empty(), "{word}");
        assert!(
            m.e.game_over(m.id).expect("session").is_some(),
            "{word}: the damage was lethal"
        );
        match word {
            "INFECT" => {
                assert_eq!(
                    m.state()["players"][1]["counters"]["poison"],
                    json!(i64::MAX)
                );
            }
            "LIFELINK" => assert_eq!(m.life(0), i64::MAX),
            _ => assert_eq!(m.life(1), i64::MIN),
        }
    }
}

// REQ-CAST-002, REQ-NET-004. CR 614.6. The event is replaced, and only the broken instruction of
// the body is left out, in a resolution and in the draw step.
#[test]
fn req_cast_002_instead_body_leaves_out_one_instruction() {
    for v in unknown() {
        let body = json!({"op":"INSTEAD","instructions":between(&gain(&v))});
        let card = thing("test.maker", json!([replaces("DRAWN", me(), body)]));
        let (m, faults) = play(&[card], &["test.maker"], 3);
        // Player 1 draws for the first time in turn 3.
        assert_eq!(m.life(0), 23);
        assert_eq!(faults, [[BROKEN]]);
    }
}

// REQ-API-002, CR 614.6. The untapping of the untap step is replaced, only the broken instruction
// is left out, and the turn goes on.
#[test]
fn req_api_002_replaced_untapping_never_stops_the_match() {
    let odd = json!({"op":"INSTEAD","instructions":[gain(&unknown()[0]), gain(&lit(2))]});
    let abilities = json!([
        taps(json!([gain(&lit(1))])),
        replaces("UNTAPPED", itself(), odd)
    ]);
    let card = thing("test.maker", abilities);
    let (m, faults) = play(&[card], &["test.maker", "!test.maker"], 3);
    assert_eq!(faults, [["DEFINITION_ERROR"]]);
    // One life for tapping in turn 1, and two instead of untapping in turn 3.
    assert_eq!(m.life(0), 23);
    let maker = m.permanents("test.maker");
    assert_eq!(maker.len(), 1);
    assert_eq!(maker[0]["status"]["tapped"], json!(true));
}

// REQ-CAST-002, REQ-EVENT-001, REQ-NET-004. CR 614.1c. One entry rule that can't be carried out is
// left out; the others apply and the permanent enters, for every permanent that it would affect.
#[test]
fn req_cast_002_only_the_broken_entry_rule_is_left_out() {
    let any = json!({"pred":"IS_CARD_OR_TOKEN"});
    let odd = json!({"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCountFrom":"NOPE"}});
    let mut good = replaces(
        "ENTERS",
        itself(),
        json!({"op":"MODIFY_EVENT","set":{"tapped":true}}),
    );
    good["abilityId"] = json!("good");
    let cards = [
        thing("test.maker", json!([replaces("ENTERS", any, odd)])),
        thing("test.next", json!([good, enters(json!([gain(&lit(1))]))])),
    ];
    let (m, faults) = play(&cards, &["test.maker", "test.next"], 1);
    assert_eq!((m.life(0), faults), (21, vec![vec![BROKEN.to_owned()]]));
    assert_eq!(
        m.permanents("test.next")[0]["status"]["tapped"],
        json!(true)
    );

    let choice = json!({"chooser":me(),"kind":"YES_NO"});
    let asks = json!({"op":"CHOOSE","choice":choice,"store":"k"});
    let card = thing("test.maker", json!([replaces("ENTERS", itself(), asks)]));
    let (m, faults) = play(&[card], &["test.maker"], 1);
    assert_eq!(m.permanents("test.maker").len(), 1);
    assert_eq!(faults, [[BROKEN]]);
}

// REQ-CAST-002, REQ-NET-004. A replacement that sends an object to a zone it can't go to is left
// out: the creature dies, by an effect or by the state-based actions, and the fault is reported.
#[test]
fn req_cast_002_only_the_broken_redirection_is_left_out() {
    let odd = json!({"op":"MODIFY_EVENT","set":{"to":"OUTSIDE_GAME"}});
    let mut redirect = replaces("ZONE_CHANGE", creatures(), odd);
    redirect["match"]["filters"] = json!({"from":"BATTLEFIELD","to":"GRAVEYARD"});
    for kill in [
        json!({"op":"DESTROY","objects":creatures()}),
        hit(creatures(), &lit(9)),
    ] {
        let cards = [
            thing("test.maker", json!([redirect])),
            creature("test.bear", json!([])),
            spell("test.next", json!([kill, gain(&lit(1))])),
        ];
        let script = ["test.maker", "test.bear", "test.next"];
        let (m, faults) = play(&cards, &script, 1);
        assert_eq!(m.life(0), 21);
        assert!(m.permanents("test.bear").is_empty());
        let dead = m.state()["zones"]["graveyards"]["PLAYER_1"].to_string();
        assert!(dead.contains("test.bear"));
        assert_eq!(faults, [[BROKEN]], "{kill}");
    }
}

// REQ-CAST-002, REQ-DSL-010. CR 112.1, 405.1, 601.2a. A card that is moved or found stays where it is
// if it would go to the stack, the ante or outside the game.
#[test]
fn req_dsl_010_moves_to_no_destination_are_left_out() {
    for zone in ["STACK", "ANTE", "OUTSIDE_GAME"] {
        let moves = json!({"op":"MOVE","objects":itself(),"toZone":zone});
        left_out(&format!("MOVE to {zone}"), &moves, BROKEN);
        let finds = json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"zones":["LIBRARY"]},
            "count":lit(1),"toZone":zone});
        left_out(&format!("SEARCH_LIBRARY to {zone}"), &finds, BROKEN);
    }
}

// REQ-CAST-002, REQ-DSL-009. CR 112.1, 614.6. A replacement that sends a creature to the stack or the
// ante is left out for an effect and for the state-based actions: it dies. A matcher may name the
// stack: the resolved spell is exiled.
#[test]
fn req_dsl_009_redirections_to_no_destination_are_left_out() {
    for zone in ["STACK", "ANTE"] {
        let odd = json!({"op":"MODIFY_EVENT","set":{"to":zone}});
        let mut redirect = replaces("ZONE_CHANGE", creatures(), odd);
        redirect["match"]["filters"] = json!({"from":"BATTLEFIELD","to":"GRAVEYARD"});
        for kill in [
            json!({"op":"DESTROY","objects":creatures()}),
            hit(creatures(), &lit(9)),
        ] {
            let cards = [
                thing("test.maker", json!([redirect])),
                creature("test.bear", json!([])),
                spell("test.next", json!([kill, gain(&lit(1))])),
            ];
            let script = ["test.maker", "test.bear", "test.next"];
            let (m, faults) = play(&cards, &script, 1);
            assert_eq!(m.life(0), 21);
            let zones = m.state()["zones"].clone();
            assert_eq!(zones["stack"], json!([]));
            let dead = zones["graveyards"]["PLAYER_1"].to_string();
            assert!(dead.contains("test.bear"), "{zone} {kill}");
            assert_eq!(faults, [[BROKEN]], "{zone} {kill}");
        }
    }
}

// REQ-CAST-002, REQ-DSL-010. CR 610.3, 112.1. A spell isn't exiled until something, because it can't
// return to the stack. It is exiled for good, and nothing brings it back on a later turn.
#[test]
fn req_dsl_010_exile_of_a_spell_until_something_is_left_out() {
    let until = |kind: &str| {
        json!({"op":"EXILE_UNTIL","objects":itself(),
        "duration":{"kind":kind}})
    };
    let good = json!({"op":"MOVE","objects":itself(),"toZone":"EXILE"});
    for (i, broken) in [
        (until("UNTIL_END_OF_TURN"), true),
        (until("PERMANENT"), false),
        (until("PERPETUAL"), false),
        (good, false),
    ] {
        let cards = [spell("test.next", between(&i))];
        let (m, faults) = play(&cards, &["test.next"], 2);
        assert_eq!(m.life(0), 23, "{i}");
        let zones = m.state()["zones"].clone();
        assert_eq!(zones["stack"], json!([]), "{i}");
        let place = if broken {
            &zones["graveyards"]["PLAYER_1"]
        } else {
            &zones["exile"]
        };
        assert!(place.to_string().contains("test.next"), "{i}");
        let expected: &[[&str; 1]] = if broken { &[[BROKEN]] } else { &[] };
        assert_eq!(faults, expected, "{i}");
    }
}

// REQ-ING-008, REQ-DSL-010. CR 610.3. What is exiled is the permanent that is the target, though the
// target could have been a spell: the creature leaves, enters again and no fault is reported.
#[test]
fn req_dsl_010_exile_of_the_permanent_that_is_a_target_works() {
    let exile = json!({"op":"EXILE_UNTIL","duration":{"kind":"UNTIL_END_OF_TURN"},
        "objects":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"TARGET","slot":0}});
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":[exile, gain(&lit(4))],
        "targets":[{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD","STACK"],"pred":"IS_CREATURE"}}]}]);
    let next = card("test.next", "Sorcery", "{0}", run);
    assert_eq!(registered(&next), (SupportStatus::AutoParsed, vec![]));
    let bear = creature("test.bear", json!([enters(json!([gain(&lit(1))]))]));
    let (m, faults) = play(&[bear, next], &["test.bear", "test.next"], 1);
    assert_eq!(faults, Vec::<Vec<String>>::new());
    assert_eq!(m.permanents("test.bear").len(), 1);
    // It entered twice.
    assert_eq!(m.life(0), 26);
}

// REQ-API-002. An invalid amount disables only its prevention ability.
// The damage is still dealt and the following instruction still runs.
#[test]
fn req_api_002_printed_prevention_never_stops_the_match() {
    for v in unknown() {
        let player = json!({"pred":"IS_PLAYER"});
        let shield = replaces("DAMAGE_DEALT", player, json!({"op":"PREVENT","amount":v}));
        let cards = [
            thing("test.maker", json!([shield])),
            spell("test.next", json!([hit(foe(), &lit(3)), gain(&lit(1))])),
        ];
        let (m, _) = play(&cards, &["test.maker", "test.next"], 1);
        assert_eq!((m.life(0), m.life(1)), (21, 17));
        assert_eq!(m.permanents("test.maker").len(), 1);
    }
}

// REQ-EVENT-002, REQ-API-002. CR 603.3d. A trigger with choices that nothing can satisfy is left
// out; the other one of the same event is put on the stack.
#[test]
fn req_event_002_only_the_broken_trigger_is_left_out() {
    // One damage divided among two targets.
    let recipients = json!({"ref":"TARGET","slot":0});
    let mut odd = enters(json!([gain(&lit(8)), hit(recipients, &lit(1))]));
    odd["abilityId"] = json!("odd");
    odd["effect"][1]["divided"] = json!(true);
    odd["targets"] = json!([{"slot":0,"min":2,"max":2,"selector":{"pred":"IS_PLAYER"}}]);
    // The same division in a mode is found only when the targets are chosen.
    let mut late = enters(json!([]));
    late["abilityId"] = json!("odd");
    late["targets"] = odd["targets"].clone();
    late["modes"] = json!({"min":1,"max":1,"modes":[{"id":"m","effect":odd["effect"]}]});
    for (odd, order) in [&odd, &late].map(|a| [(a, [0, 1]), (a, [1, 0])]).concat() {
        let both = [odd.clone(), enters(json!([gain(&lit(1))]))];
        let abilities = json!(order.map(|i: usize| both[i].clone()));
        let (m, faults) = play(&[thing("test.maker", abilities)], &["test.maker"], 1);
        assert_eq!((m.life(0), m.life(1)), (21, 20), "{odd}");
        assert_eq!(faults, [[BROKEN]], "{odd}");
    }
}

// REQ-EVENT-002, REQ-DSL-005. What can't be evaluated is false: no trigger, no replacement, no
// target and no activation, and no stall.
#[test]
fn req_event_002_conditions_that_cannot_be_evaluated_are_false() {
    for v in unknown() {
        let mut conditional = enters(json!([gain(&lit(1))]));
        conditional["interveningIf"] = at_least_zero(&v);
        let state = json!({"kind":"TRIGGERED","abilityId":"s",
            "trigger":{"mode":"STATE","state":at_least_zero(&v)},"effect":[gain(&lit(1))]});
        let mut aimed = enters(json!([gain(&lit(1))]));
        aimed["targets"] = json!([{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"POWER","cmp":"GE","value":v}}]);
        let mut skip = replaces("DRAWN", me(), json!({"op":"SKIP"}));
        skip["condition"] = at_least_zero(&v);
        let mut restricted = taps(json!([gain(&lit(1))]));
        restricted["activateOnlyIf"] = at_least_zero(&v);
        for ability in [conditional, state, aimed, skip, restricted.clone()] {
            let card = thing("test.maker", json!([ability]));
            let (m, _) = play(&[card], &["test.maker"], 3);
            assert_eq!(m.life(0), 20, "{ability}");
            assert_eq!(m.permanents("test.maker").len(), 1);
        }
        assert!(!offered(&restricted), "{restricted}");
        restricted["activateOnlyIf"] = at_least_zero(&lit(0));
        assert!(offered(&restricted), "{restricted}");
        let unless = json!({"op":"UNLESS","payer":me(),
            "cost":[{"cost":"PAY_LIFE","amount":v}],"body":[gain(&lit(5))]});
        let card = thing("test.maker", json!([enters(between(&unless))]));
        assert_eq!(play(&[card], &["test.maker"], 1).0.life(0), 28);
    }
}

// REQ-LAYER-001, REQ-NET-004, REQ-CAST-002. CR 611.3, 613.7a. One static ability that can't be
// evaluated is skipped, before or after a good one, and no instruction is undone for it. It is
// reported once while its object exists.
#[test]
fn req_layer_001_only_the_broken_static_is_skipped() {
    let good = fixed(
        &creatures(),
        "7c",
        &json!({"op":"MODIFY_PT","power":3,"toughness":3}),
    );
    let odd = json!([broken_static()]);
    let cards = [
        thing("test.good", json!([good])),
        thing("test.odd", odd),
        creature(
            "test.bear",
            json!([enters(json!([gain(&lit(1)), gain(&lit(2))]))]),
        ),
        creature("test.next", json!([enters(json!([gain(&lit(4))]))])),
    ];
    for order in [["test.good", "test.odd"], ["test.odd", "test.good"]] {
        let script = [order[0], order[1], "test.bear", "test.next"];
        let (m, faults) = play(&cards, &script, 1);
        assert_eq!(faults, [[BROKEN]], "{order:?}");
        assert_eq!(m.life(0), 27);
        for id in ["test.bear", "test.next"] {
            let bear = &m.permanents(id)[0]["evaluatedCharacteristics"];
            assert_eq!((&bear["power"], &bear["toughness"]), (&json!(5), &json!(5)));
        }
    }
}

// REQ-LAYER-001, REQ-NET-004. Every way a broken static ability can come onto the battlefield.
#[test]
fn req_layer_001_broken_statics_never_stop_the_match() {
    let bad = broken_static();
    let plain = land("test.land", json!([bad]));
    let (m, faults) = play(std::slice::from_ref(&plain), &["test.land"], 1);
    assert_eq!(faults, [[BROKEN]]);
    assert_eq!(m.permanents("test.land").len(), 1, "a land is played");

    let lands = json!({"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}});
    let puts = json!({"op":"MOVE","objects":lands,"toZone":"BATTLEFIELD"});
    let maker = thing("test.maker", json!([enters(between(&puts))]));
    let (m, faults) = play(&[maker, plain], &["test.maker"], 1);
    assert_eq!((m.life(0), faults), (23, vec![vec![BROKEN.to_owned()]]));
    assert_eq!(m.permanents("test.land").len(), 1);

    let turns = json!({"op":"TRANSFORM","objects":itself()});
    let mut d = thing("test.maker", json!([enters(between(&turns))]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities = serde_json::from_value(json!([bad])).expect("static");
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    let (m, faults) = play(&[d.seal().expect("seals")], &["test.maker"], 1);
    assert_eq!((m.life(0), faults), (23, vec![vec![BROKEN.to_owned()]]));

    for part in [
        json!({"op":"MODIFY_PT","power":1,"toughness":0}),
        json!({"op":"NONSENSE"}),
    ] {
        let tapped = json!({"zones":["BATTLEFIELD"],"pred":"TAPPED"});
        let mut odd = fixed(&tapped, "7c", &part);
        odd["condition"] = at_least_zero(&unknown()[1]);
        let cards = [
            thing("test.maker", json!([odd])),
            creature("test.next", json!([enters(json!([gain(&lit(1))]))])),
        ];
        let (m, faults) = play(&cards, &["test.maker", "test.next"], 1);
        assert_eq!(m.life(0), 21);
        assert_eq!(faults, [[BROKEN]]);
    }

    // One that an effect or another static ability grants.
    let grant = json!({"op":"ADD_ABILITY","ability":bad});
    let things =
        json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    let next = creature("test.next", json!([enters(json!([gain(&lit(1))]))]));
    for ability in [
        enters(json!([lasting("6", &grant)])),
        fixed(&things, "6", &grant),
    ] {
        let cards = [thing("test.maker", json!([ability])), next.clone()];
        let (m, faults) = play(&cards, &["test.maker", "test.next"], 1);
        assert_eq!(m.life(0), 21);
        // REQ-NET-004. Both grant paths now install the characteristic
        // effect. A malformed grant must be skipped and reported once
        // for the receiving object, just like the printed case above.
        assert_eq!(faults, [[BROKEN]]);
    }
}

// REQ-CAST-001, REQ-API-002. CR 601.2, 734.1. A cost or restriction that can't be evaluated never
// makes an action that then fails.
#[test]
fn req_cast_001_costs_that_cannot_be_evaluated_are_not_offered() {
    for v in unknown() {
        for cost in [
            json!({"cost":"PAY_LIFE","amount":v}),
            json!({"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"]},"count":v}),
            json!({"cost":"REMOVE_COUNTERS","from":itself(),"kind":"charge","amount":v}),
        ] {
            let a =
                json!({"kind":"ACTIVATED","abilityId":"x","cost":[cost],"effect":[gain(&lit(1))]});
            let (m, faults) = play(&[thing("test.maker", json!([a]))], &["test.maker"], 1);
            assert_eq!((m.life(0), faults.len()), (20, 0));
            assert!(!offered(&a), "{a}");
        }
    }
    let a = json!({"kind":"ACTIVATED","abilityId":"x",
        "cost":[{"cost":"PAY_LIFE","amount":lit(1)}],"effect":[gain(&lit(1))]});
    assert!(offered(&a), "a cost that can be evaluated");
}

/// Whether player 1 is offered the activated ability of a permanent in the main phase.
fn offered(ability: &Value) -> bool {
    let mut m = Match::new(&[thing("test.maker", json!([ability]))], 6);
    for _ in 0..40 {
        let q = m.pending().expect("question");
        let here = m.permanents("test.maker").len();
        if here == 0 && m.is_open(&q) {
            let cast = m.action(&q, "test.maker").expect("offered");
            m.answer(cast).expect("cast");
        } else if m.is_open(&q) {
            return m.action(&q, "!test.maker").is_some();
        } else {
            m.answer(Match::usual(&q)).expect("answer");
        }
    }
    panic!("no main phase with the permanent")
}

/// `wrong` is refused, and the same question stays open with nothing changed.
fn refuse(m: &mut Match, wrong: R) {
    let (question, state) = (m.pending(), m.state());
    let error = m.answer(wrong).expect_err("an illegal answer");
    assert!(matches!(error, ApiError::IllegalResponse(_)), "{error:?}");
    assert_eq!(m.pending(), question);
    assert_eq!(m.state(), state);
}

// REQ-API-002, REQ-EVENT-001. CR 615.7. More of a prevention than one source deals is refused, asked
// again, and cancels nothing.
#[test]
fn req_api_002_division_above_the_damage_of_a_source_is_asked_again() {
    let grows = |n| {
        json!([
            keyword("h", "HASTE"),
            enters(json!([put("+1/+1", &lit(n))]))
        ])
    };
    let shield = json!([{"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "recipients":foe(),"amount":lit(4)}]);
    let cards = [
        creature("test.one", grows(0)),
        creature("test.other", grows(5)),
        spell("test.shield", shield),
    ];
    let mut m = Match::new(&cards, 6);
    let mut script = ["test.one", "test.other", "test.shield"]
        .into_iter()
        .peekable();
    let mut asked = 0;
    while m.state()["turnInfo"]["turnNumber"].as_u64() <= Some(1) {
        let q = m.pending().expect("question");
        if let ChoicePayload::DivideValue { total, recipients } = &q.payload {
            asked += 1;
            let all_on = |first: bool| {
                let n = recipients.len() - 1;
                let share = |i: usize| if (i == 0) == first { *total } else { 0 };
                let shares = recipients.iter().take(n + 1).enumerate();
                R::SubmitDivision {
                    assignments: shares.map(|(i, (t, _))| (*t, share(i))).collect(),
                }
            };
            refuse(&mut m, all_on(true));
            m.answer(all_on(false)).expect("a legal division");
            continue;
        }
        let step = script.peek().filter(|_| m.is_open(&q));
        if let Some(a) = step.and_then(|s| m.action(&q, s)) {
            script.next();
            m.answer(a).expect("action");
        } else {
            m.answer(Match::usual(&q)).expect("answer");
        }
        assert!(m.faults().is_empty());
    }
    assert_eq!(asked, 1);
    // 2 and 7 damage, less 4.
    assert_eq!(m.life(1), 15);
}

/// Announces every additional cost that is offered.
fn everything(q: &PendingChoiceRequest) -> Option<R> {
    let ChoicePayload::ChooseCostsAndX {
        additional_costs,
        symbol_slots,
        ..
    } = &q.payload
    else {
        return None;
    };
    Some(R::ConfigureCosts {
        alternative: None,
        additional: (0..additional_costs.len() as u32).collect(),
        x: None,
        symbol_options: vec![0; symbol_slots.len()],
        harmonize: None,
    })
}

// REQ-CAST-001, REQ-API-002, REQ-NET-004. CR 601.2, 601.2b, 601.2h, 734.1. Additional costs that were
// announced and turn out unpayable reverse the whole casting, also after other questions. That is no
// fault, and the spell can be cast again without them. A cost that can't be paid even alone isn't
// asked for, so the first casting stands.
#[test]
fn req_cast_001_announced_costs_that_cannot_be_paid_reverse_the_casting() {
    let offering = |id: &str| {
        json!({"kind":"KEYWORD","abilityId":id,"keyword":"OFFERING",
            "params":{"quality":{"pred":"IS_CREATURE"}}})
    };
    let teamwork = |id: &str, n: i64| json!({"kind":"KEYWORD","abilityId":id,"keyword":"TEAMWORK","params":{"n":n}});
    for (creatures, castings, costs) in [
        (0, 1, vec![offering("k")]),
        (1, 2, vec![offering("k"), offering("l")]),
        (2, 2, vec![offering("k"), offering("l"), offering("m")]),
        (0, 1, vec![teamwork("k", 9)]),
        (1, 2, vec![teamwork("k", 2), teamwork("l", 2)]),
        (2, 2, vec![teamwork("k", 2), teamwork("l", 3)]),
        (1, 1, vec![offering("k"), teamwork("l", 9)]),
        (2, 1, vec![offering("k"), offering("l"), teamwork("m", 9)]),
    ] {
        let mut abilities = costs.clone();
        abilities.push(json!({"kind":"SPELL","abilityId":"run","effect":[gain(&lit(1))]}));
        let names = ["test.one", "test.other"];
        let mut cards: Vec<_> = (names[..creatures].iter())
            .map(|id| creature(id, json!([])))
            .collect();
        cards.push(card("test.spell", "Sorcery", "{0}", json!(abilities)));
        for by_timeout in [false, true] {
            let mut m = Match::new(&cards, 6);
            let mut entered = names[..creatures].iter().peekable();
            let mut cast = 0;
            for _ in 0..80 {
                let q = m.pending().expect("question");
                if m.life(0) == 21 {
                    break;
                }
                let a = if let Some(all) = everything(&q) {
                    // The second time, none of them.
                    if cast == 1 { Some(all) } else { None }
                } else if m.is_open(&q) {
                    let step = entered.next().copied().unwrap_or_else(|| {
                        cast += 1;
                        "test.spell"
                    });
                    Some(m.action(&q, step).expect("offered, and offered again"))
                } else {
                    None
                };
                match a {
                    Some(a) => m.answer(a).expect("accepted"),
                    None if by_timeout && cast > 0 => {
                        m.e.submit_timeout(m.id, q.chooser)
                            .map(drop)
                            .expect("timeout");
                    }
                    None => m.answer(Match::usual(&q)).expect("accepted"),
                }
                assert!(m.faults().is_empty(), "{costs:?}");
                if cast == 2 && m.life(0) == 20 {
                    // What was tapped or sacrificed for the reversed casting is back.
                    for id in &names[..creatures] {
                        assert_eq!(
                            m.permanents(id)[0]["status"]["tapped"],
                            json!(false),
                            "{costs:?}"
                        );
                    }
                }
            }
            assert_eq!((m.life(0), cast), (21, castings), "{creatures} {costs:?}");
        }
    }
}

// REQ-API-002, REQ-CORE-004. CR 702.106a. A secret name that isn't registered, or was named before,
// is refused and asked again.
#[test]
fn req_api_002_wrong_secret_names_are_asked_again() {
    let mut agenda = thing("test.agenda", json!([keyword("agenda", "DOUBLE_AGENDA")]));
    agenda.layout = LayoutBehavior::Intrigue;
    agenda.faces[0].card_types = vec!["Intrigue".into()];
    agenda.faces[0].mana_cost = None;
    let agenda = agenda.seal().expect("seals");
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![agenda, thing("test.filler", json!([]))]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let entry = |id: &str, count| DeckEntry {
        card_def_id: id.into(),
        count,
    };
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format = crate::format::preset("intrigue").expect("format");
    c.format.deck.min_main = 15;
    c.format.deck.max_copies = 60;
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: vec![entry("test.filler", 15)],
        sideboard: vec![entry("test.agenda", 1)],
    };
    c.decks = vec![deck; 3];
    let id = e.create_match(c, 3).expect("match");
    let mut m = Match { e, id };
    let name = |n: &str| R::SubmitCardName { name: n.into() };
    let mut asked = 0;
    for _ in 0..40 {
        let q = m.pending().expect("question");
        match q.payload {
            ChoicePayload::PriorityAction { .. } => break,
            ChoicePayload::ChooseCardName => {
                refuse(&mut m, name("no such name"));
                if asked % 2 == 1 {
                    refuse(&mut m, name("test.filler"));
                }
                let right = ["test.filler", "test.agenda"][asked % 2];
                m.answer(name(right)).expect("a legal name");
                asked += 1;
            }
            _ => m.answer(Match::usual(&q)).expect("answer"),
        }
    }
    assert_eq!(asked, 6);
}

// REQ-API-002, REQ-NET-004. CR 702.106a. If too few different names are registered for a secret name, the
// match begins all the same, and that is one fault without details.
#[test]
fn req_api_002_match_begins_with_too_few_secret_names() {
    let mut agenda = thing("test.same", json!([keyword("agenda", "DOUBLE_AGENDA")]));
    agenda.layout = LayoutBehavior::Intrigue;
    agenda.faces[0].card_types = vec!["Intrigue".into()];
    agenda.faces[0].mana_cost = None;
    let agenda = agenda.seal().expect("seals");
    for enough in [false, true] {
        let mut filler = thing("test.filler", json!([]));
        if !enough {
            filler.faces[0].name = "test.same".into();
        }
        let mut e = RulesEngine::new();
        let filler = filler.seal().expect("seals");
        let report = e.register_card_definitions(vec![agenda.clone(), filler]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let entry = |id: &str, count| DeckEntry {
            card_def_id: id.into(),
            count,
        };
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format = crate::format::preset("intrigue").expect("format");
        c.format.deck.min_main = 15;
        c.format.deck.max_copies = 60;
        c.format.card_policy.on_unsupported = PolicyAction::Warn;
        let deck = |agendas| DeckSubmission {
            leader_colors: Default::default(),
            card_colors: Default::default(),
            sticker_sheets: Vec::new(),
            command_zone: vec![],
            main: vec![entry("test.filler", 15)],
            sideboard: vec![entry("test.same", agendas)],
        };
        c.decks = vec![deck(1), deck(0), deck(0)];
        for d in &mut c.decks[1..] {
            d.sideboard.clear();
        }
        let id = e.create_match(c, 3).expect("match");
        let mut m = Match { e, id };
        let (mut asked, mut faults) = (0, vec![]);
        // The faults of the start belong to the first question.
        faults.extend(m.faults());
        let begun = (0..40).any(|_| {
            let q = m.pending().expect("question");
            if matches!(q.payload, ChoicePayload::PriorityAction { .. }) {
                return true;
            }
            asked += usize::from(matches!(q.payload, ChoicePayload::ChooseCardName));
            m.answer(Match::usual(&q)).expect("answer");
            faults.extend(m.faults());
            false
        });
        assert!(begun);
        assert_eq!(asked, if enough { 2 } else { 1 });
        assert_eq!(faults, if enough { vec![] } else { vec![BROKEN] });
    }
}

/// The status of `d` and its faults after registration.
fn registered(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![d.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let status = e.card_definition(&d.card_def_id).expect("card");
    let status = status.support_status;
    (status, e.get_card_support_report().remove(0).faults)
}

// REQ-ING-008, REQ-ING-010. Whatever kind of ability holds it, registration refuses a token
// instruction that the definition alone shows to be wrong, and only that.
#[test]
fn req_ing_008_token_instructions_are_read_at_registration() {
    let plain = || json!({"name":"Thing","cardTypes":["Artifact"]});
    let make = |inline: Value| json!({"op":"CREATE_TOKEN","count":lit(1),"inline":inline});
    let with = |modifiers: Value| {
        let mut i = make(plain());
        i["modifiers"] = modifiers;
        i
    };
    let kind = |k: &str| json!({"op":"CREATE_PREDEFINED_TOKEN","kind":k,"count":lit(1)});
    let copy = |e: Value| json!({"op":"CREATE_COPY_TOKEN","of":itself(),"except":e});
    let inner = json!([taps(json!([gain(&lit(1))]))]);
    let mut holds = plain();
    holds["abilities"] = inner.clone();
    let good_kind = fineprint_dsl::vocab::RulesVocabulary::bundled().expect("vocabulary");
    let good_kind = &good_kind.predefined_tokens[0].name;
    for (i, why) in [
        (with(json!({"nonsense":1})), Some("nonsense")),
        (with(json!({"tapped":1})), Some("tapped")),
        (with(json!({"counters":{"charge":"x"}})), Some("counters")),
        (kind("Nonsense"), Some("Nonsense")),
        (copy(json!({"nonsense":1})), Some("nonsense")),
        (copy(json!({"abilities":inner})), Some("abilities")),
        (copy(json!({"addSubtypes":{"no":1}})), Some("addSubtypes")),
        (copy(json!({"power":"x"})), Some("power")),
        (copy(json!({"cardTypes":[""]})), Some("invalid token")),
        // An object where the inline token has the text of an ability.
        (make(holds), Some("abilities")),
        (make(plain()), None),
        (with(json!({"tapped":true,"counters":{"charge":2}})), None),
        (kind(good_kind), None),
        (
            copy(json!({"addSubtypes":["Bird"],"power":1,"tapped":true})),
            None,
        ),
        // What else is registered decides, so play leaves it out.
        (
            json!({"op":"CREATE_TOKEN","count":lit(1),"tokenDef":"no.such.token"}),
            None,
        ),
    ] {
        for ability in [taps(json!([i])), enters(json!([i]))] {
            let (status, faults) = registered(&thing("test.maker", json!([ability])));
            match why {
                Some(why) => {
                    assert_eq!(status, SupportStatus::Unsupported, "{ability}");
                    assert!(faults[0].contains(why), "{faults:?}");
                }
                None => assert_ne!(status, SupportStatus::Unsupported, "{ability} {faults:?}"),
            }
        }
    }
}

// REQ-API-002, REQ-ING-008. CR 205.3d, 707.9. The copied object and the exceptions together decide
// whether a subtype fits.
#[test]
fn req_api_002_copy_exceptions_join_the_types_of_the_copied_object() {
    let animated = json!({"addCardTypes":["Creature"],"addSubtypes":["Equipment"],
        "power":1,"toughness":1});
    for (types, except, made) in [
        (
            vec!["Artifact"],
            animated,
            json!([["ARTIFACT", "CREATURE"], ["Equipment"]]),
        ),
        (
            vec!["Artifact", "Land"],
            json!({"addSubtypes":["Forest","Equipment"]}),
            json!([["ARTIFACT", "LAND"], ["Equipment", "Forest"]]),
        ),
        (
            vec!["Creature", "Enchantment"],
            json!({"subtypes":["Cartouche","Bird"]}),
            json!([["CREATURE", "ENCHANTMENT"], ["Bird", "Cartouche"]]),
        ),
    ] {
        let mut original = card("test.original", types[0], "{0}", json!([]));
        original.faces[0].card_types = types.iter().map(|t| (*t).to_owned()).collect();
        if types.contains(&"Land") {
            original.faces[0].mana_cost = None;
        }
        let original = original.seal().expect("seals");
        let i = copying(json!({"zones":["BATTLEFIELD"]}), except);
        let maker = spell("test.maker", between(&i));
        assert_ne!(registered(&maker).0, SupportStatus::Unsupported, "{i}");
        let (m, faults) = play(&[original, maker], &["test.original", "test.maker"], 1);
        assert_eq!(copies(&m), [made], "{i}");
        assert_eq!(faults, Vec::<Vec<String>>::new(), "{i}");
        assert_eq!(m.life(0), 23, "{i}");
    }
}

/// The card types and subtypes of each permanent that isn't "test.original", of which there is one.
fn copies(m: &Match) -> Vec<Value> {
    let state = m.state();
    let all = state["zones"]["battlefield"].as_array();
    let all = all.expect("battlefield").iter();
    let (originals, made): (Vec<_>, Vec<_>) = all.partition(|o| o["cardDefId"] == "test.original");
    assert_eq!(originals.len(), 1);
    let types = made.iter().map(|o| &o["evaluatedCharacteristics"]);
    types
        .map(|t| json!([t["cardTypes"], t["subtypes"]]))
        .collect()
}

/// The first subtype of each list with a card type that it belongs to, for every such pair.
fn subtypes() -> Vec<(&'static str, &'static str)> {
    let vocabulary = fineprint_dsl::vocab::RulesVocabulary::bundled().expect("vocabulary");
    let lists = vocabulary.subtype_groups.iter();
    lists
        .flat_map(|g| g.card_types.iter().map(|t| (&t[..], &g.subtypes[0][..])))
        .collect()
}

fn copying(of: Value, except: Value) -> Value {
    json!({"op":"CREATE_COPY_TOKEN","of":of,"except":except})
}

// REQ-ING-008, REQ-ING-010a. CR 205.3d, 707.9. Registration doesn't know what will be copied, so it
// refuses only the exceptions that make no valid token of any object.
#[test]
fn req_ing_008_copy_exceptions_that_fit_some_object_are_accepted() {
    let vocabulary = fineprint_dsl::vocab::RulesVocabulary::bundled().expect("vocabulary");
    let mut fine = vec![
        json!({"addSubtypes":["Equipment"]}),
        json!({"subtypes":["Forest"]}),
        json!({"addSubtypes":["Forest"]}),
        json!({"addSubtypes":["Equipment","Forest"]}),
        // An enchantment creature.
        json!({"addSubtypes":["Bird","Cartouche"]}),
        // An artifact: what is added needn't match what is added with it.
        json!({"addCardTypes":["Creature"],"addSubtypes":["Equipment"],"power":1,"toughness":1}),
        json!({"power":1,"toughness":1,"names":["Other"],"colors":["green"],"noManaCost":true}),
    ];
    let mut odd = vec![
        json!({"cardTypes":[""]}),
        json!({"cardTypes":["Nonsense"]}),
        json!({"addCardTypes":["Nonsense"]}),
        json!({"supertypes":["Nonsense"]}),
        json!({"addSupertypes":[""]}),
        json!({"subtypes":["Nonsense"]}),
        json!({"addSubtypes":["Equipment",""]}),
        json!({"cardTypes":["Artifact"],"addSubtypes":["Forest"]}),
        json!({"cardTypes":["Creature"],"subtypes":["Equipment"]}),
    ];
    let pairs = subtypes();
    assert!(pairs.len() >= 11, "{pairs:?}");
    for (card_type, subtype) in pairs {
        fine.push(json!({"addSubtypes":[subtype]}));
        fine.push(json!({"subtypes":[subtype]}));
        fine.push(json!({"cardTypes":[card_type],"addSubtypes":[subtype]}));
        // The card types that the exceptions set decide.
        let other = if card_type == "Artifact" {
            "Land"
        } else {
            "Artifact"
        };
        odd.push(json!({"cardTypes":[other],"subtypes":[subtype]}));
    }
    for card_type in &vocabulary.card_types {
        fine.push(json!({"cardTypes":[card_type]}));
        fine.push(json!({"addCardTypes":[card_type]}));
    }
    for supertype in &vocabulary.supertypes {
        fine.push(json!({"supertypes":[supertype]}));
        fine.push(json!({"addSupertypes":[supertype]}));
    }
    // Every subtype, not only the first of each list.
    for subtype in vocabulary.subtype_groups.iter().flat_map(|g| &g.subtypes) {
        for key in ["addSubtypes", "subtypes"] {
            let i = copying(itself(), json!({key:[subtype]}));
            let (status, faults) = registered(&spell("test.maker", json!([i])));
            assert_ne!(status, SupportStatus::Unsupported, "{i} {faults:?}");
        }
    }
    for (all, accepted) in [(fine, true), (odd, false)] {
        for except in all {
            let i = copying(json!({"zones":["BATTLEFIELD"]}), except);
            for d in [
                spell("test.maker", json!([i])),
                thing("test.maker", json!([taps(json!([i]))])),
                land("test.maker", json!([enters(json!([i]))])),
            ] {
                let (status, faults) = registered(&d);
                let got = status != SupportStatus::Unsupported;
                assert_eq!(got, accepted, "{i} {faults:?}");
                assert!(
                    accepted || faults[0].contains("invalid token: "),
                    "{i} {faults:?}"
                );
            }
        }
    }
}

// REQ-API-002, REQ-ING-008. CR 205.3d, 707.9. In play the object that is really copied decides. The
// copy is made, or left out with one fault.
#[test]
fn req_api_002_copy_exceptions_are_tried_on_the_copied_object() {
    let kinds = ["Artifact", "Creature", "Enchantment", "Land"];
    for (card_type, subtype) in [
        ("Artifact", "Equipment"),
        ("Creature", "Bird"),
        ("Enchantment", "Cartouche"),
        ("Land", "Forest"),
    ] {
        for key in ["addSubtypes", "subtypes"] {
            for kind in kinds {
                let of =
                    json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":kind}});
                let i = copying(of, json!({key:[subtype]}));
                let maker = spell("test.maker", between(&i));
                assert_ne!(registered(&maker).0, SupportStatus::Unsupported, "{i}");
                let original = match kind {
                    "Land" => land("test.original", json!([])),
                    _ => card("test.original", kind, "{0}", json!([])),
                };
                let (m, faults) = play(&[original, maker], &["test.original", "test.maker"], 1);
                let made = copies(&m);
                assert_eq!(m.life(0), 23, "{kind} {i}");
                if kind == card_type {
                    assert_eq!(
                        made,
                        [json!([[kind.to_uppercase()], [subtype]])],
                        "{kind} {i}"
                    );
                    assert_eq!(faults, Vec::<Vec<String>>::new(), "{kind} {i}");
                } else {
                    assert_eq!(made, Vec::<Value>::new(), "{kind} {i}");
                    assert_eq!(faults, [[BROKEN]], "{kind} {i}");
                }
            }
        }
    }
}

// REQ-ING-008. CR 702.192a. The copy that the keyword makes has members of its own.
#[test]
fn req_ing_008_copies_of_keywords_are_not_refused() {
    let run = json!({"kind":"SPELL","abilityId":"run","effect":[gain(&lit(1))]});
    let d = card(
        "test.spell",
        "Sorcery",
        "{0}",
        json!([keyword("k", "PARADIGM"), run]),
    );
    let (status, faults) = registered(&d);
    assert_ne!(status, SupportStatus::Unsupported, "{faults:?}");
}

// REQ-ING-008, REQ-ING-010. CR 116.2a. The smoke test of a land applies its static abilities and its
// entry rules, on both faces of a modal card.
#[test]
fn req_ing_010_smoke_test_plays_a_land() {
    let tapped = replaces(
        "ENTERS",
        itself(),
        json!({"op":"MODIFY_EVENT","set":{"tapped":true}}),
    );
    let odd = json!({"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCountFrom":"NOPE"}});
    let power = json!({"op":"MODIFY_PT","power":1,"toughness":0});
    let good = fixed(&creatures(), "7c", &power);
    for (abilities, fine) in [
        (json!([]), true),
        (json!([good, tapped]), true),
        (json!([broken_static()]), false),
        (json!([good, broken_static()]), false),
        (json!([replaces("ENTERS", itself(), odd)]), false),
    ] {
        let one = land("test.land", abilities.clone());
        let mut two = land("test.land", json!([]));
        let mut back = one.faces[0].clone();
        back.face_kind = FaceKind::Back;
        back.name = "test.back".into();
        two.faces.push(back);
        two.layout = LayoutBehavior::DfcModal;
        // The entry rules of a back face are not read when it is played, so only the
        // static abilities are tried there.
        let both = [one, two.seal().expect("seals")];
        let entry_only = abilities[0]["kind"] == "REPLACEMENT";
        for d in both.iter().take(if entry_only { 1 } else { 2 }) {
            let (status, faults) = registered(d);
            assert_eq!(
                status != SupportStatus::Unsupported,
                fine,
                "{abilities} {faults:?}"
            );
        }
    }
}

mod units;

mod host {
    //! The boundaries themselves, on one world.
    use super::super::host_tests::{faults, with_choices, world};
    use super::super::*;
    use super::*;
    use crate::choice::{DefinitionError, WorkLimit, WorkLimitKind};
    use crate::resolve::{
        EntryKind, FinalRoute, NoResolveReason, PermanentSpellKind, ResolveOutcome, StackEntry,
    };
    use fineprint_dsl::effect::Instruction;

    fn run(w: &mut World, c: &mut ChoiceContext<'_>, source: ObjectId, i: Value) {
        let i: Instruction = serde_json::from_value(i).expect("instruction");
        w.instruction(c, &environment::context(P1, source), &i)
            .expect("never refused");
    }

    fn life(w: &World, p: PlayerId) -> i64 {
        w.game.player(p).expect("player").life()
    }

    // REQ-API-002, REQ-CORE-004. A definition error and a work limit are faults; a broken invariant
    // and a wrong answer are errors, which nothing leaves out.
    #[test]
    fn req_api_002_only_typed_errors_are_left_out() {
        let (w, _) = world(1, 0);
        with_choices(w, |w, c| {
            let outcome = |w: &mut World, c: &mut ChoiceContext<'_>, e: ChoiceError| {
                w.leaving_out(c, None, None, |_, _| Err(e.into()))
            };
            let invariant = ChoiceError::Procedure("broken".into());
            let wrong = ChoiceError::Invalid {
                request_id: c.next_request_id(),
                explanation: "no".into(),
            };
            for e in [invariant, wrong] {
                assert_eq!(outcome(w, c, e.clone()), Err(Interrupt::Error(e)));
            }
            assert!(faults(w).is_empty());
            let odd = DefinitionError::new("secret 7").of_ability("odd");
            let shown = ChoiceError::from(odd.clone()).to_string();
            assert!(
                !shown.contains("secret") && !shown.contains("odd"),
                "{shown}"
            );
            assert_eq!(outcome(w, c, odd.into()), Ok(()));
            let limit = WorkLimit::new(WorkLimitKind::Number, 2, 1);
            assert_eq!(
                outcome(w, c, ChoiceError::WorkLimit(Box::new(limit))),
                Ok(())
            );
            let all = faults(w);
            let kinds: Vec<_> = all.iter().map(|(kind, _)| kind.as_str()).collect();
            assert_eq!(kinds, [BROKEN, LIMIT]);
            assert!(all[0].1.contains("secret 7") && all[0].1.contains("odd"));
        });
    }

    // REQ-CAST-001, REQ-NET-004. CR 734.1. An action whose definition can't be carried out is reversed
    // whole and reported; one that a wrong answer stopped is refused.
    #[test]
    fn req_cast_001_action_with_a_definition_error_is_reversed() {
        let (mut w, id) = world(1, 0);
        w.permanents.set_tapped(id, false).expect("untaps");
        let hash = w.state_hash();
        let odd: ChoiceError = DefinitionError::new("odd cost").into();
        let wrong = ChoiceError::Invalid {
            request_id: crate::choice::RequestId::new(1),
            explanation: "no".into(),
        };
        for (e, reversed) in [(odd, true), (wrong, false)] {
            let mut w = w.clone();
            let result = w.reversing(|w| {
                w.permanents.set_tapped(id, true).expect("taps");
                Err(e.clone().into())
            });
            assert_eq!(result.is_ok(), reversed);
            assert_eq!(w.play.reversed, reversed);
            assert_eq!(faults(&w).len(), usize::from(reversed));
            // The smoke test, a scripted scenario and a subgame look at this.
            assert_eq!(w.work_fault().is_some(), reversed);
            if reversed {
                assert_eq!(w.state_hash(), hash);
            }
        }
    }

    // REQ-NET-004, REQ-DSL-010. One outermost instruction reports each kind once, and the next one
    // reports again.
    #[test]
    fn req_net_004_each_kind_is_reported_once_in_a_scope() {
        let (w, id) = world(3, 0);
        with_choices(w, |w, c| {
            let odd = gain(&unknown()[0]);
            let count = |n: i64| json!({"op":"DRAW","player":me(),"count":lit(n)});
            let body = json!([
                gain(&lit(1)),
                odd,
                gain(&max()),
                odd,
                gain(&max()),
                count(1)
            ]);
            run(w, c, id, json!({"op":"REPEAT","times":lit(2),"body":body}));
            let all = faults(w);
            let kinds: Vec<_> = all.iter().map(|(kind, _)| kind.as_str()).collect();
            assert_eq!(kinds, [BROKEN, LIMIT]);
            assert_eq!(life(w, P1), i64::MAX);
            run(w, c, id, odd);
            assert_eq!(faults(w).len(), 3, "the next scope reports again");
            let native = json!({"op":"NATIVE_EFFECT","id":"native.nope","version":1,"params":{}});
            run(w, c, id, native);
            assert_eq!(faults(w).len(), 4);
            assert!(faults(w)[3].1.contains("native.nope"));
        });
    }

    // REQ-CAST-002, REQ-NET-004. CR 608.2n, 608.3e. If no smaller part can be left out, the resolution
    // ends: the spell is in its owner's graveyard, the generator isn't rewound, and nothing says
    // that it was countered.
    #[test]
    fn req_cast_002_resolution_without_a_smaller_unit_ends() {
        let (mut w, land) = world(1, 0);
        let card = w.zones.object(land).expect("card").card;
        w.permanents.leave(land).expect("removed");
        let id = w
            .zones
            .move_object(&mut w.ids, land, MoveRequest::new(ZoneKind::Stack))
            .expect("moved")
            .new;
        let mut facts = super::super::resolve::spell_facts(&w.defs[&card].faces[0]);
        facts.permanent = Some(PermanentSpellKind::Mutating);
        w.play.stack.push(StackEntry {
            id,
            source: Some(id),
            owner: P1,
            controller: P1,
            kind: EntryKind::Spell(facts),
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        let slot = json!({"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}});
        let script = super::super::resolve::Script {
            slots: vec![serde_json::from_value(slot).expect("slot")],
            ..Default::default()
        };
        let player = crate::choice::ChoiceTarget::Player(P2);
        w.bind(id, script, &[vec![player]]).expect("bound");
        with_choices(w, |w, c| {
            let outcome = w.resolve_host_top(c).expect("the match goes on");
            let ended = ResolveOutcome::DidNotResolve {
                object: id,
                reason: NoResolveReason::NotCarriedOut,
                route: FinalRoute::Graveyard,
            };
            assert_eq!(outcome, ended);
            assert!(w.play.stack.is_empty());
            let now = w
                .zones
                .object_of_card(card)
                .and_then(|id| w.zones.object(id));
            assert_eq!(now.expect("card").zone, ZoneId::Graveyard(P1));
            assert_eq!(faults(w).len(), 1);
            assert_eq!(faults(w)[0].0, BROKEN);
        });
    }

    /// A small deterministic generator for the property tests.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            (self.0 >> 33) % n
        }
    }

    /// A random script and the life it gives when only its broken parts do nothing.
    fn script(d: &mut Dice, depth: u32) -> (Value, i64, bool) {
        match d.below(if depth == 0 { 3 } else { 6 }) {
            0 | 1 => {
                let n = d.below(9) as i64 + 1;
                (gain(&lit(n)), n, false)
            }
            2 => {
                let v = unknown()[d.below(2) as usize].clone();
                let odd = [
                    gain(&v),
                    json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Nonsense","count":lit(1)}),
                    lasting("6", &json!({"op":"NONSENSE"})),
                    json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":v,"rhs":lit(0)},
                        "then":[gain(&lit(5))]}),
                    json!({"op":"REPEAT","times":v,"body":[gain(&lit(5))]}),
                ];
                (odd[d.below(5) as usize].clone(), 0, true)
            }
            3 => {
                let (body, n, odd) = list(d, depth - 1);
                let times = d.below(3) as i64 + 1;
                let i = json!({"op":"REPEAT","times":lit(times),"body":body});
                (i, n * times, odd)
            }
            4 => {
                let (body, n, odd) = list(d, depth - 1);
                (
                    json!({"op":"IF","cond":at_least_zero(&lit(1)),"then":body}),
                    n,
                    odd,
                )
            }
            _ => {
                let (body, n, odd) = list(d, depth - 1);
                let i = json!({"op":"FOR_EACH","iterator":{"ref":"SELF"},"bind":"$o","body":body});
                (i, n, odd)
            }
        }
    }

    fn list(d: &mut Dice, depth: u32) -> (Value, i64, bool) {
        let parts: Vec<_> = (0..d.below(3) + 1).map(|_| script(d, depth)).collect();
        let life = parts.iter().map(|p| p.1).sum();
        let odd = parts.iter().any(|p| p.2);
        (parts.into_iter().map(|p| p.0).collect(), life, odd)
    }

    // REQ-DSL-010, REQ-API-002, REQ-CORE-001. CR 101.3, 608.2c. For any nesting: every instruction that
    // can be carried out is, exactly the broken ones do nothing, at most one fault is reported in a
    // scope, and the result is the same every time.
    #[test]
    fn req_dsl_010_property_exactly_the_broken_instructions_do_nothing() {
        let (w, id) = world(0, 0);
        let mut left_out = 0;
        for seed in 0..300 {
            let mut d = Dice(seed);
            let (i, gained, odd) = script(&mut d, 3);
            left_out += usize::from(odd);
            let results = [(); 2].map(|()| {
                let i = i.clone();
                with_choices(w.clone(), move |w, c| {
                    run(w, c, id, i.clone());
                    (
                        life(w, P1),
                        faults(w),
                        w.permanents.ids().len(),
                        w.state_hash(),
                    )
                })
            });
            let (now, reported, permanents, _) = &results[0];
            assert_eq!(*now, life(&w, P1) + gained, "{i}");
            assert_eq!(reported.len(), usize::from(odd), "{i} {reported:?}");
            assert_eq!(*permanents, w.permanents.ids().len());
            assert_eq!(results[0], results[1]);
        }
        assert!((50..250).contains(&left_out), "both kinds: {left_out}");
    }

    // REQ-CORE-006, REQ-CORE-001. For any sequence of gains, losses and counters, a number is the sum
    // held at the ends of the 64-bit range after each step, and a step that leaves it is reported.
    #[test]
    fn req_core_006_property_numbers_are_clamped_sums() {
        let (w, id) = world(0, 0);
        let literal = |top: bool| if top { max() } else { huge() };
        for seed in 0..60 {
            let mut d = Dice(seed);
            let steps: Vec<_> = (0..6).map(|_| (d.below(3), d.below(2) == 0)).collect();
            with_choices(w.clone(), move |w, c| {
                let (mut total, mut counters) = (i128::from(life(w, P1)), 0);
                let mut expected = 0;
                for &(what, top) in &steps {
                    let n = i128::from(if top { i64::MAX } else { i64::MAX - 1000 });
                    let v = literal(top);
                    let (i, number) = match what {
                        0 => (gain(&v), &mut total),
                        1 => {
                            total -= 2 * n;
                            let i = json!({"op":"LOSE_LIFE","player":me(),"amount":v});
                            (i, &mut total)
                        }
                        _ => (put("charge", &v), &mut counters),
                    };
                    *number += n;
                    let ends = (i128::from(i64::MIN), i128::from(i64::MAX));
                    expected += usize::from(*number < ends.0 || *number > ends.1);
                    *number = (*number).clamp(ends.0, ends.1);
                    run(w, c, id, i);
                    assert_eq!(faults(w).len(), expected);
                    assert!(faults(w).iter().all(|(kind, _)| kind == LIMIT));
                    assert_eq!(i128::from(life(w, P1)), total);
                    let held = w.events.markers().counter(id, "charge");
                    assert_eq!(i128::from(held), counters);
                }
            });
        }
    }
}
