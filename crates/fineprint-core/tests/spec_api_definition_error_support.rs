// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared part of the `spec_api_definition_error_*` tests: what a live match does with a
//! definition, or a number, that it cannot carry out (REQ-CAST-002, REQ-NET-004, REQ-API-002).
//! Included with `#[path]`; on its own it is an empty test target. Synthetic cards only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_work_limit_support.rs"]
mod work_limit;

pub use fineprint_core::api::{ForkOptions, MatchSessionId};
use fineprint_dsl::mana::ManaCostDSL;
pub use work_limit::*;

/// The public fault kind of a definition that cannot be carried out.
pub const BROKEN: &str = "DEFINITION_ERROR";
/// The public fault kind of a number outside the engine's range (and of every other work limit).
pub const TOO_MUCH: &str = KIND;
/// The usual permanent with the ability under test.
pub const THING: &str = "test.thing";

// ---------------------------------------------------------------------------------------------
// Values and effects.

pub fn max() -> Value {
    let l = lit((1_i64 << 53) - 1);
    math("MUL", l.clone(), l)
}
/// 2^63 - 1 - 1000.
pub fn huge() -> Value {
    math("SUB", max(), lit(1000))
}
/// Reads a variable that nothing binds.
pub fn unbound() -> Value {
    json!({"ATTR": {"ref": "BOUND", "var": "$Z", "attr": "POWER"}})
}
/// Reads a text token that the face does not have.
pub fn unknown_token() -> Value {
    json!({"COUNT": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"textToken": "nope"}}})
}
/// The two values that parse and that nothing defines.
pub fn bad_values() -> [(&'static str, Value); 2] {
    [("unbound", unbound()), ("text token", unknown_token())]
}
/// A condition that cannot be evaluated.
pub fn bad_condition() -> Value {
    json!({"pred": "COMPARE", "cmp": "GE", "lhs": unbound(), "rhs": lit(0)})
}
pub fn nobody() -> Value {
    json!({"ref": "BOUND", "var": "$Z"})
}
pub fn gains(amount: Value) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": amount})
}
pub fn foes() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
pub fn loses(amount: Value) -> Value {
    json!({"op": "LOSE_LIFE", "player": foes(), "amount": amount})
}
pub fn damage(to: Value, amount: Value) -> Value {
    json!({"op": "DEAL_DAMAGE", "source": itself(), "recipients": to, "amount": amount})
}
pub fn put_on_self(kind: &str, count: Value) -> Value {
    json!({"op": "PUT_COUNTERS", "kind": kind, "count": count, "objects": itself()})
}
/// "When this enters, `effect`."
pub fn enters(effect: Value) -> Value {
    triggered(
        "enters",
        json!({"kind": "ENTERS", "subject": itself()}),
        effect,
    )
}
/// "When this enters, gain 1 life, `middle`, gain 2 life."
pub fn between(middle: &Value) -> Value {
    enters(json!([gain(1), middle, gain(2)]))
}
pub fn thing(abilities: Value) -> CardDefinitionDSL {
    card(THING, "Artifact", &[], "{0}", abilities)
}
/// A free sorcery with this effect.
pub fn ritual(id: &str, effect: Value) -> CardDefinitionDSL {
    spell_of(id, "Sorcery", "{0}", json!({ "effect": effect }))
}
/// A printed replacement effect.
pub fn replacing(id: &str, event: &str, affected: Value, with: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id, "functionsIn": ["BATTLEFIELD"],
        "match": {"event": event, "affected": affected}, "replaceWith": with})
}
pub fn anything() -> Value {
    json!({"pred": "IS_CARD_OR_TOKEN"})
}
/// "Creatures get +`power`/+0."
pub fn anthem(id: &str, power: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": id, "functionsIn": ["BATTLEFIELD"],
        "effects": [{"type": "CHAR", "layer": "7c",
            "affected": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"},
            "modification": {"op": "MODIFY_PT", "power": power, "toughness": 0}}]})
}
/// A creature 2/2.
pub fn bear(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[], "{0}", abilities)
}
pub fn haste() -> Value {
    keyword("haste", "HASTE", Value::Null)
}

// ---------------------------------------------------------------------------------------------
// The match.

/// Registers the definitions; gives the engine and the faults in its support report.
pub fn register(cards: &[CardDefinitionDSL]) -> (RulesEngine, Vec<String>) {
    let mut engine = RulesEngine::new();
    let mut all = cards.to_vec();
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults = engine
        .get_card_support_report()
        .into_iter()
        .flat_map(|r| r.faults)
        .collect();
    (engine, faults)
}
/// Player 1's first main phase, whether or not registration refuses a definition: a format with
/// `on_unsupported: WARN` lets it in, and the match may not stall then either.
pub fn open(cards: &[CardDefinitionDSL]) -> Live {
    let (engine, _) = register(cards);
    seated(engine, 2, 20)
}
/// [`open`] with `seats` players and `library` cards in each deck.
pub fn seated(mut engine: RulesEngine, seats: usize, library: u32) -> Live {
    let mut config = cfg();
    if seats != 2 {
        config.format = fineprint_core::format::preset("multiplayer").unwrap();
        config.format.banlist_ref = None;
    }
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 1000;
    config.format.deck.max_main = Some(1000);
    config.format.starting_hand_size = 1;
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(FILLER, library)]); seats];
    let session = start(&mut engine, config, 7);
    let mut l = Live::of(engine, session);
    l.t.advance_to(1, "PRECOMBAT_MAIN");
    assert_eq!(l.t.request().chooser, P1);
    l
}

/// The faults of the last accepted call, as every viewer sees them. REQ-NET-004, REQ-CORE-004:
/// all are told the same kinds, and never a detail.
pub fn public_faults(engine: &RulesEngine, session: MatchSessionId) -> Vec<String> {
    let seen = VIEWERS.map(|v| {
        let events = engine.get_domain_events(session, v).unwrap();
        for e in &events {
            let e = json!(e);
            if e["type"] == "EngineFaultEvent" {
                // Nothing but the kind: no instruction, effect, object, card or definition text.
                let members = e.as_object().unwrap();
                for (name, value) in members {
                    assert!(
                        ["type", "kind"].contains(&name.as_str()) || value.is_null(),
                        "{v:?} is told a detail: {e}"
                    );
                }
            }
        }
        // Nothing of a broken definition reaches a player in any event.
        let text = json!(events).to_string();
        for secret in ["$Z", "nope", "nonsense", "NONSENSE", "textToken", "no_such"] {
            assert!(!text.contains(secret), "{v:?} is told {secret:?}: {text}");
        }
        let faults = events.into_iter().filter_map(|e| match e {
            EngineDomainEvent::EngineFault { kind, details } => {
                assert_eq!(details, None, "{v:?} is told a detail of {kind}");
                Some(kind)
            }
            _ => None,
        });
        faults.collect::<Vec<_>>()
    });
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    seen[0].clone()
}

/// Takes the support status out of a view: every visible card carries it, and for a card that
/// registration refuses it is "UNSUPPORTED" (REQ-ING-008), whether or not play met a fault.
fn without_status(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("supportStatus");
            m.values_mut().for_each(without_status);
        }
        Value::Array(a) => a.iter_mut().for_each(without_status),
        _ => {}
    }
}

/// A match and the faults it has reported.
pub struct Live {
    pub t: Table,
    /// Every fault kind so far, in order.
    pub faults: Vec<String>,
}

impl Live {
    pub fn of(engine: RulesEngine, session: MatchSessionId) -> Live {
        Live {
            t: Table {
                engine,
                session,
                asked: vec![],
                accept: true,
            },
            faults: vec![],
        }
    }
    fn note(&mut self, r: &StepResult) {
        let new = public_faults(&self.t.engine, self.t.session);
        for kind in &new {
            assert!([BROKEN, TOO_MUCH].contains(&kind.as_str()), "{new:?}");
        }
        assert!(r.game_over.is_some() || r.pending.is_some(), "paused");
        self.faults.extend(new);
    }
    /// How many faults of each kind so far: definitions, numbers.
    pub fn counted(&self) -> (usize, usize) {
        let of = |k: &str| self.faults.iter().filter(|f| *f == k).count();
        (of(BROKEN), of(TOO_MUCH))
    }
    #[track_caller]
    pub fn send(&mut self, a: R) -> StepResult {
        let q = self.t.request();
        let (e, s) = (&mut self.t.engine, self.t.session);
        let r = respond(e, s, q.chooser, q.request_id, a.clone())
            .unwrap_or_else(|e| panic!("{e:?}: {a:?} to {q:?}"));
        self.note(&r);
        r
    }
    /// An answer that must be refused: the same question stays open, and nothing changed.
    #[track_caller]
    pub fn refused(&mut self, a: &R) {
        let q = self.t.request();
        let events = |t: &Table| VIEWERS.map(|v| t.engine.get_domain_events(t.session, v).unwrap());
        let heard = events(&self.t);
        let before = (self.save(), self.hash(), self.t.view());
        let (e, s) = (&mut self.t.engine, self.t.session);
        match respond(e, s, q.chooser, q.request_id, a.clone()) {
            Err(e @ ApiError::IllegalResponse(_)) => {
                for text in [format!("{e}"), format!("{e:?}")] {
                    for secret in ["test.", "OBJ_", "ObjectId", "$Z", "nope", "nonsense"] {
                        assert!(
                            !text.contains(secret),
                            "the refusal tells {secret:?}: {text}"
                        );
                    }
                }
            }
            other => panic!("not refused: {other:?}: {a:?} to {q:?}"),
        }
        assert_eq!(self.t.request(), q, "another question is open");
        assert_eq!(events(&self.t), heard, "the refusal is an event");
        assert!(
            before == (self.save(), self.hash(), self.t.view()),
            "the state changed: {a:?}"
        );
    }
    #[track_caller]
    pub fn timeout(&mut self) -> StepResult {
        let q = self.t.request();
        let r = self
            .t
            .engine
            .submit_timeout(self.t.session, q.chooser)
            .unwrap_or_else(|e| panic!("timeout: {e:?}: {q:?}"));
        self.note(&r);
        r
    }
    pub fn save(&self) -> Vec<u8> {
        self.t.engine.serialize_state(self.t.session).unwrap()
    }
    pub fn hash(&self) -> String {
        self.t.view()["stateHash"].as_str().unwrap().to_owned()
    }
    pub fn arrange(&mut self, command: SandboxCommand) {
        let r = arrange(&mut self.t, command);
        self.note(&r);
    }
    /// Answers the pending question: passes priority, or takes an offer and the default.
    #[track_caller]
    pub fn advance(&mut self) {
        let a = if has_priority(&self.t) {
            R::PassPriority
        } else {
            reply(&self.t.request(), true)
        };
        self.send(a);
    }
    #[track_caller]
    fn finish(&mut self) {
        for _ in 0..40 {
            if has_priority(&self.t) {
                return;
            }
            self.advance();
        }
        panic!("endless questions: {:?}", self.t.request());
    }
    /// Puts the card into player 1's hand and casts it or plays it; the spell is then on the
    /// stack and player 1 has priority.
    #[track_caller]
    pub fn begin(&mut self, id: &str) -> ObjectId {
        let it = in_hand(&mut self.t, id);
        self.take(it);
        self.finish();
        it
    }
    /// Takes the offered cast or land play of a hand card, up to the first question.
    #[track_caller]
    pub fn take(&mut self, it: ObjectId) {
        let all = actions(&self.t);
        let action = all.iter().find(|a| about(a) == Some(it));
        let action = action.unwrap_or_else(|| panic!("not offered: {all:?}"));
        self.send(action.clone());
    }
    /// Activates an ability; it is then on the stack.
    #[track_caller]
    pub fn activate(&mut self, it: ObjectId, id: &str) {
        let action = actions(&self.t).into_iter().find(|a| {
            matches!(a, R::Activate { object, ability_id }
                if *object == it && ability_id.starts_with(id))
        });
        self.send(action.unwrap_or_else(|| panic!("{id} is not offered")));
        self.finish();
    }
    /// Passes until the stack is empty and a player has priority. Gives the other questions.
    #[track_caller]
    pub fn resolve(&mut self) -> Vec<PendingChoiceRequest> {
        let mut asked = vec![];
        for _ in 0..200 {
            if has_priority(&self.t) {
                if stack(&self.t) == 0 {
                    return asked;
                }
            } else {
                asked.push(self.t.request());
            }
            self.advance();
        }
        panic!("the match does not go on: {asked:?}");
    }
    /// [`Live::begin`], then [`Live::resolve`].
    #[track_caller]
    pub fn play(&mut self, id: &str) {
        self.begin(id);
        self.resolve();
    }
    /// Passes until player `who` has priority with an empty stack in `phase` of `turn`. Player
    /// 1's creatures attack if `attack`.
    #[track_caller]
    pub fn until(&mut self, turn: u64, phase: &str, who: PlayerId, attack: bool) {
        for _ in 0..600 {
            let q = self.t.request();
            if has_priority(&self.t) && q.chooser == who {
                let v = self.t.view();
                let info = &v["turnInfo"];
                if v["zones"]["stack"] == json!([])
                    && info["turnNumber"] == turn
                    && info["phase"] == phase
                {
                    return;
                }
            }
            match &q.payload {
                ChoicePayload::DeclareAttackers { attackers, .. } if attack => {
                    let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
                    self.send(R::SubmitAttackers { attacks });
                }
                _ => self.advance(),
            }
        }
        panic!("not reached: {}", self.t.view()["turnInfo"]);
    }
    /// REQ-CORE-004, REQ-NET-004: no view speaks of a fault or of what it was about.
    #[track_caller]
    fn tells_nothing(&self) {
        for viewer in VIEWERS {
            let engine = &self.t.engine;
            let mut v = json!(engine.get_player_view(self.t.session, viewer).unwrap());
            without_status(&mut v);
            let text = v.to_string().to_lowercase();
            for secret in [
                "definition_error",
                "work_limit",
                "unbound",
                "unsupported",
                "overflow",
                "unknown",
                "interpreter",
            ] {
                assert!(!text.contains(secret), "{viewer:?} sees {secret:?}");
            }
        }
    }
    /// The match goes on into the next player's turn without another fault, and every open
    /// question can also be answered by a timeout.
    #[track_caller]
    pub fn goes_on(&mut self) {
        self.tells_nothing();
        let before = self.faults.clone();
        let turn = self.t.view()["turnInfo"]["turnNumber"].as_u64().unwrap();
        for _ in 0..100 {
            if self.t.view()["turnInfo"]["turnNumber"].as_u64().unwrap() > turn {
                assert_eq!(self.faults, before, "the fault is reported again");
                return;
            }
            self.timeout();
        }
        panic!("no next turn: {}", self.t.view()["turnInfo"]);
    }
    pub fn life(&self) -> (i64, i64) {
        (self.t.life(1), self.t.life(2))
    }
    /// The number of tokens on the battlefield.
    pub fn tokens(&self) -> usize {
        battlefield(&self.t, "test.").1
    }
    /// The one permanent with this definition.
    #[track_caller]
    pub fn permanent(&self, id: &str) -> Value {
        let all = self.t.objects("battlefield", id);
        assert_eq!(all.len(), 1, "{id}: {all:?}");
        all[0].clone()
    }
    pub fn power(&self, id: &str) -> Value {
        self.permanent(id)["evaluatedCharacteristics"]["power"].clone()
    }
    /// A copy of the match, restored from a save in an engine of its own.
    pub fn restored(&self) -> Live {
        let mut engine = RulesEngine::new();
        let session = engine.deserialize_state(&self.save()).expect("restores");
        Live::of(engine, session)
    }
}

/// Runs every case and names the ones that fail: one broken case must not hide the others.
pub fn each_case<T>(cases: impl IntoIterator<Item = (String, T)>, run: impl Fn(T)) {
    let mut failed = vec![];
    let mut count = 0;
    for (name, case) in cases {
        count += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(case)));
        if let Err(e) = result {
            let text = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default();
            let text: String = text.chars().take(400).collect();
            failed.push(format!("{name}: {text}"));
        }
    }
    assert!(count > 0);
    assert!(
        failed.is_empty(),
        "{} of {count} cases fail:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
