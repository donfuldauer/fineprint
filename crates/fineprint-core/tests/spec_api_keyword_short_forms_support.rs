// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `spec_api_keyword_short_forms_*` tests (REQ-DSL-014; issue #450).
//! Included with `#[path = "spec_api_keyword_short_forms_support.rs"] mod support;`.

#![allow(dead_code)]

#[path = "spec_api_casting_leads_support.rs"]
pub mod leads;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::format::PolicyAction;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use leads::*;
use serde_json::{Value, json};

/// The card with the keyword under test.
pub const PROBE: &str = "test.probe";
/// An enchantment that grants the keyword under test.
pub const GRANTER: &str = "test.granter";
/// A 2/9 creature.
pub const BEAR: &str = "test.bear";
pub const LUMINARY: &str = "test.luminary";
pub const LAND: &str = "test.land";
/// An artifact with a static ability that makes creatures.
pub const DEVICE: &str = "test.device";
/// An artifact with "Pay 1 life: Destroy target creature."
pub const ZAPPER: &str = "test.zapper";

// ---------------------------------------------------------------------------------------------
// Forms of a cost.

/// One cost object.
pub fn one(cost: &str) -> Value {
    mana(cost)
}
/// A list of one cost.
pub fn list(cost: &str) -> Value {
    json!([mana(cost)])
}

// ---------------------------------------------------------------------------------------------
// Grants.

pub fn add_keyword(name: &str, params: &Value) -> Value {
    json!({"op": "ADD_KEYWORD", "keyword": name, "params": params})
}
pub fn add_ability(name: &str, params: &Value) -> Value {
    json!({"op": "ADD_ABILITY", "ability": keyword("given", name, params.clone())})
}
pub fn of_subtype(name: &str) -> Value {
    json!({"pred": "HAS_SUBTYPE", "value": {"name": name}})
}
/// "`affected` gets `modification` for the rest of the game", as one instruction.
pub fn for_good(affected: Value, modification: Value) -> Value {
    let mut effect = change("6", affected, modification);
    effect["duration"] = json!({"kind": "PERMANENT"});
    json!([effect])
}
/// The enchantment "`affected` have `modification`".
pub fn granter(affected: Value, modification: Value) -> CardDefinitionDSL {
    let effect = json!([{"type": "CHAR", "layer": "6", "affected": affected,
        "modification": modification}]);
    let ability = fixed("grant", effect);
    card(GRANTER, "Enchantment", &[], "{0}", json!([ability]))
}

// ---------------------------------------------------------------------------------------------
// The match.

/// [`leads::game`] without its assertion about registration faults: a card with a fault can be
/// played under the `Warn` policy, so a test of the play shows what the keyword does there.
pub fn open_game(mut cards: Vec<CardDefinitionDSL>) -> Table {
    cards.push(filler());
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 1;
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(FILLER, 20)]); 2];
    let session = start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "PRECOMBAT_MAIN");
    assert_eq!(t.request().chooser, P1);
    t
}
/// The card in every deck. Nobody can pay for it.
pub fn filler() -> CardDefinitionDSL {
    card(FILLER, "Artifact", &[], "{99}", json!([]))
}

/// The object with this id, wherever it is.
pub fn object(t: &Table, id: ObjectId) -> Value {
    fn walk(v: &Value, id: &str) -> Option<Value> {
        match v {
            Value::Object(m) if m.get("objectId").is_some_and(|o| o == id) => Some(v.clone()),
            Value::Object(m) => m.values().find_map(|v| walk(v, id)),
            Value::Array(a) => a.iter().find_map(|v| walk(v, id)),
            _ => None,
        }
    }
    walk(&t.view()["zones"], &format!("OBJ_{}", id.get())).unwrap_or(Value::Null)
}
/// The special actions offered for `object`.
pub fn specials(t: &Table, object: ObjectId) -> Vec<String> {
    actions(t)
        .into_iter()
        .filter_map(|a| match a {
            R::SpecialAction { kind, object: o } if o == object => Some(kind),
            _ => None,
        })
        .collect()
}
/// Takes the special action `kind` of `object` and pays for it.
pub fn special(t: &mut Table, kind: &str, object: ObjectId) {
    submit(
        t,
        R::SpecialAction {
            kind: kind.into(),
            object,
        },
    );
    finish(t);
}
/// A player's mana pool becomes `n` colorless mana.
pub fn pool_of(t: &mut Table, player: PlayerId, n: usize) {
    use fineprint_core::sandbox::{PlayerMutation, SandboxCommand};
    arrange(
        t,
        SandboxCommand::MutatePlayer {
            player,
            mutations: vec![PlayerMutation::SetManaPool(units(n, &[]))],
        },
    );
}
/// The next main phase of player 1.
pub fn main_phase(t: &mut Table, turn: u64) {
    until(t, turn, "PRECOMBAT_MAIN", None, P1);
}
pub fn theirs(t: &mut Table, id: &str) -> ObjectId {
    put(t, id, ZoneId::Battlefield, P2)
}

/// Puts one line of the trace together.
#[macro_export]
macro_rules! note {
    ($log:expr, $($arg:tt)*) => { $log.push(format!($($arg)*)) };
}

// ---------------------------------------------------------------------------------------------
// Scenarios: what can be seen of a form of the parameters in play, one line for each step.

/// Called between the steps of a scenario.
pub type Hook<'a> = &'a mut dyn FnMut(&mut Table);
/// Plays the keyword with these parameters. It reports a step that is not possible in the trace
/// and never panics for it.
pub type Scenario<'a> = &'a dyn Fn(&Value, Hook) -> Vec<String>;

pub fn trace(scenario: Scenario, params: &Value) -> Vec<String> {
    scenario(params, &mut |_| {})
}

/// The long form does what `expected` says (the control), and so does each other form.
pub fn assert_forms(scenario: Scenario, long: &Value, others: &[Value], expected: &[&str]) {
    assert_eq!(trace(scenario, long), expected, "control, long form {long}");
    let failures: Vec<String> = others
        .iter()
        .filter_map(|form| {
            let got = trace(scenario, form);
            (got != expected).then(|| format!("{form}: {got:#?}"))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "not like the long form.\nexpected: {expected:#?}\n{}",
        failures.join("\n")
    );
}

fn state_hash(t: &Table) -> String {
    t.view()["stateHash"].to_string()
}

/// REQ-CORE-001, REQ-API-005: two runs give the same states; a match that is saved and restored
/// between all steps, in the same engine and in a new one, and a replayed match go on in the same
/// way; and the trace is still `expected`. The long form is the control.
pub fn assert_deterministic(scenario: Scenario, forms: [&Value; 2], expected: &[&str]) {
    for form in forms {
        assert_form_deterministic(scenario, form, expected);
    }
}
fn assert_form_deterministic(scenario: Scenario, form: &Value, expected: &[&str]) {
    let run = |arrange: &dyn Fn(&mut Table)| {
        let mut hashes = vec![];
        let lines = scenario(form, &mut |t| {
            arrange(t);
            hashes.push(state_hash(t));
        });
        (hashes, lines)
    };
    let first = run(&|_| {});
    assert_eq!(first.1, expected, "{form}");
    assert!(first.0.len() > 1, "the scenario has steps");
    assert_eq!(run(&|_| {}), first, "second run");
    let restored = run(&|t| t.session = t.restored());
    assert_eq!(restored, first, "restored");
    let elsewhere = run(&|t| {
        let saved = t.engine.serialize_state(t.session).expect("a save");
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(definitions(t));
        assert!(report.rejected.is_empty(), "{report:?}");
        t.session = engine.deserialize_state(&saved).expect("restores");
        t.engine = engine;
    });
    assert_eq!(elsewhere, first, "restored in a new engine");
    let replayed = run(&|t| {
        let log = t.engine.export_replay_log(t.session).expect("the log");
        let mut engine = RulesEngine::new();
        let loaded = engine
            .load_replay_log(&log, &definitions(t), None)
            .expect("the log loads");
        assert!(loaded.drift.is_empty(), "{:?}", loaded.drift);
        assert_eq!(loaded.state_hash.as_deref(), Some(log.final_state_hash()));
        let session = loaded.session.expect("a session");
        let view = json!(engine.get_omniscient_state(session).unwrap());
        assert_eq!(view, t.view(), "replayed");
    });
    assert_eq!(replayed, first, "replayed");
}

/// Every definition of the match, as it was registered.
fn definitions(t: &Table) -> Vec<CardDefinitionDSL> {
    [
        PROBE, GRANTER, CONSOLE, FILLER, BEAR, LUMINARY, LAND, DEVICE, ZAPPER,
    ]
    .iter()
    .filter_map(|id| t.engine.card_definition(id).cloned())
    .collect()
}
