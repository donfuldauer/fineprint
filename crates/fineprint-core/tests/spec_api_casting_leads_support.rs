// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A live match whose board, libraries and mana pools are arranged card by card, for the
//! `spec_api_casting_leads_*` tests (REQ-CAST-001, REQ-API-002). Included with `#[path]`; on its
//! own it is an empty test target. Synthetic cards only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, RulesEngine, StepResult};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget, PendingChoiceRequest};
use fineprint_core::format::PolicyAction;
use fineprint_core::mana::{ManaRestriction, ManaType, ManaUnit};
use fineprint_core::sandbox::{PermanentMutation, PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

pub use fineprint_core::choice::ChoiceResponse as R;
pub use hand::support::{cfg, deck, pending, respond, scripted_answer, start};
pub use hand::{P1, P2, Table, card, of_type, sorcery};

pub const FILLER: &str = "test.filler";
pub const CONSOLE: &str = "test.console";

// ---------------------------------------------------------------------------------------------
// Cards.

pub fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
pub fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
pub fn itself() -> Value {
    json!({"ref": "SELF"})
}
pub fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": lit(n)})
}
pub fn mana(cost: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": cost})
}
pub fn tap() -> Value {
    json!({"cost": "TAP_SOURCE"})
}
pub fn has_type(kind: &str) -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": kind}})
}
pub fn both(conditions: &[Value]) -> Value {
    json!({"op": "AND", "conditions": conditions})
}
/// `predicate` in `zone`.
pub fn within(zone: &str, mut predicate: Value) -> Value {
    predicate["zones"] = json!([zone]);
    predicate
}
pub fn power(cmp: &str, value: Value) -> Value {
    json!({"pred": "POWER", "cmp": cmp, "value": value})
}
/// One required target slot.
pub fn target(slot: u32, selector: Value) -> Value {
    json!({"slot": slot, "selector": selector, "min": 1, "max": 1})
}
/// "Destroy the target in slot 0. You gain 5 life."
pub fn destroy_and_gain() -> Value {
    json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}, gain(5)])
}
pub fn keyword(id: &str, name: &str, params: Value) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": id, "keyword": name});
    if !params.is_null() {
        k["params"] = params;
    }
    k
}
/// A static ability with these effects.
pub fn fixed(id: &str, effects: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": id, "effects": effects})
}
pub fn activated(id: &str, cost: Value, effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": id, "cost": cost, "effect": effect})
}
/// "Until end of turn, `modification` in `layer` for `affected`."
pub fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": layer, "affected": affected,
            "modification": modification}]})
}
/// A creature with this power, toughness 9 and no abilities.
pub fn creature(id: &str, strength: i32) -> CardDefinitionDSL {
    with_power(card(id, "Creature", &[], "{0}", json!([])), strength)
}
pub fn with_power(mut c: CardDefinitionDSL, strength: i32) -> CardDefinitionDSL {
    let toughness = c.faces[0].toughness.clone();
    let mut v = serde_json::to_value(&c.faces[0]).unwrap();
    assert!(toughness.is_some());
    v["power"] = lit(strength.into());
    v["toughness"] = lit(9);
    c.faces[0] = serde_json::from_value(v).unwrap();
    c.seal().unwrap()
}
/// An artifact with "{T}: Add `mana`."
pub fn rock(id: &str, mana: &str) -> CardDefinitionDSL {
    let mut make = activated(
        "make",
        json!([tap()]),
        json!([{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": mana}}]),
    );
    make["isManaAbility"] = json!(true);
    card(id, "Artifact", &[], "{0}", json!([make]))
}
/// An artifact with one ability per effect list, each "Pay 1 life: ...", at instant speed.
pub fn console(abilities: &[(&str, Value)]) -> CardDefinitionDSL {
    let abilities: Vec<Value> = abilities
        .iter()
        .map(|(id, effect)| {
            let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
            activated(id, cost, effect.clone())
        })
        .collect();
    card(CONSOLE, "Artifact", &[], "{0}", json!(abilities))
}

/// Whether registration accepts `d` as supported, and the faults it reports.
pub fn registered(d: CardDefinitionDSL) -> (bool, Vec<String>) {
    let mut e = RulesEngine::new();
    let id = d.card_def_id.clone();
    let r = e.register_card_definitions(vec![d]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let ok = e.card_definition(&id).unwrap().support_status != SupportStatus::Unsupported;
    let faults = e.get_card_support_report().into_iter();
    (ok, faults.flat_map(|r| r.faults).collect())
}

// ---------------------------------------------------------------------------------------------
// The match.

/// Player 1's first main phase. Each player has one hand card and a library, all of a card that
/// nobody can pay for. Every definition of `cards` may then be [`put`] anywhere.
pub fn game(cards: Vec<CardDefinitionDSL>) -> Table {
    let mut engine = RulesEngine::new();
    let mut all = cards;
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults: Vec<_> = engine
        .get_card_support_report()
        .into_iter()
        .flat_map(|r| r.faults)
        // Whether the smoke test finds targets is a requirement of its own
        // (spec_api_casting_leads_smoke.rs), so it never hides a live one.
        .filter(|f| !f.contains("missing legal targets"))
        .collect();
    assert!(faults.is_empty(), "registration: {faults:?}");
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

/// Arranges the match and asks the pending question again.
pub fn arrange(t: &mut Table, command: SandboxCommand) -> StepResult {
    let request = SandboxRequest {
        command,
        run_sba_and_triggers_after: true,
    };
    t.engine
        .execute_sandbox_command(t.session, &request)
        .unwrap_or_else(|e| panic!("{e:?}: {request:?}"))
}
fn object_ids(v: &Value, id: &str, out: &mut Vec<u64>) {
    match v {
        Value::Object(m) => {
            if m.get("cardDefId").is_some_and(|d| d == id)
                && let Some(o) = m.get("objectId").and_then(Value::as_str)
            {
                out.push(o.trim_start_matches("OBJ_").parse().unwrap());
            }
            m.values().for_each(|v| object_ids(v, id, out));
        }
        Value::Array(a) => a.iter().for_each(|v| object_ids(v, id, out)),
        _ => {}
    }
}
/// The newest object with this definition, in `zone` (a view name).
pub fn find(t: &Table, zone: &str, id: &str) -> Option<ObjectId> {
    let mut out = vec![];
    object_ids(&t.view()["zones"][zone], id, &mut out);
    out.into_iter().max().map(ObjectId::new)
}
pub fn found(t: &Table, zone: &str, id: &str) -> ObjectId {
    find(t, zone, id).unwrap_or_else(|| panic!("no {id} in {zone}: {}", t.view()["zones"]))
}
/// Puts a new card of `owner` on top of an ordered zone, or into the zone.
pub fn put(t: &mut Table, id: &str, zone: ZoneId, owner: PlayerId) -> ObjectId {
    let name = match zone {
        ZoneId::Library(_) => "libraries",
        ZoneId::Hand(_) => "hands",
        ZoneId::Graveyard(_) => "graveyards",
        ZoneId::Battlefield => "battlefield",
        ZoneId::Exile => "exile",
        _ => panic!("{zone:?}"),
    };
    arrange(
        t,
        SandboxCommand::SpawnCard {
            card_def_id: id.into(),
            zone,
            position: Position::Top,
            owner,
            controller: owner,
            face_down: false,
        },
    );
    found(t, name, id)
}
pub fn field(t: &mut Table, id: &str) -> ObjectId {
    put(t, id, ZoneId::Battlefield, P1)
}
pub fn in_hand(t: &mut Table, id: &str) -> ObjectId {
    put(t, id, ZoneId::Hand(P1), P1)
}
pub fn on_top(t: &mut Table, id: &str) -> ObjectId {
    put(t, id, ZoneId::Library(P1), P1)
}
/// Player 1's mana pool becomes `units`.
pub fn pool(t: &mut Table, units: Vec<ManaUnit>) {
    arrange(
        t,
        SandboxCommand::MutatePlayer {
            player: P1,
            mutations: vec![PlayerMutation::SetManaPool(units)],
        },
    );
}
/// `n` colorless mana, spendable only for `only` if it names a purpose.
pub fn units(n: usize, only: &[&str]) -> Vec<ManaUnit> {
    let unit = ManaUnit::new(ManaType::Colorless, ObjectId::new(1));
    let unit = if only.is_empty() {
        unit
    } else {
        unit.restricted(ManaRestriction::only_for(only.iter().copied()))
    };
    vec![unit; n]
}
pub fn mana_left(t: &Table) -> i64 {
    t.view()["players"][0]["manaPool"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["amount"].as_i64().unwrap())
        .sum()
}

// ---------------------------------------------------------------------------------------------
// Offers and answers.

pub fn actions(t: &Table) -> Vec<R> {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    actions
}
/// The object an action is about.
pub fn about(a: &R) -> Option<ObjectId> {
    match a {
        R::InitiateCast { object, .. }
        | R::PlayLand { object, .. }
        | R::Activate { object, .. }
        | R::SpecialAction { object, .. } => Some(*object),
        _ => None,
    }
}
/// The offered cast modes of `object`, ascending.
pub fn modes(t: &Table, object: ObjectId) -> Vec<String> {
    let mut out: Vec<String> = actions(t)
        .into_iter()
        .filter_map(|a| match a {
            R::InitiateCast {
                object: o,
                cast_mode,
                ..
            } if o == object => Some(cast_mode),
            _ => None,
        })
        .collect();
    out.sort();
    out
}
pub fn offered(t: &Table, object: ObjectId) -> bool {
    actions(t).iter().any(|a| about(a) == Some(object))
}
pub fn ability_offered(t: &Table, object: ObjectId, id: &str) -> bool {
    actions(t).iter().any(|a| {
        matches!(a, R::Activate { object: o, ability_id }
        if *o == object && ability_id.starts_with(id))
    })
}
pub fn submit(t: &mut Table, a: R) -> StepResult {
    let q = t.request();
    respond(&mut t.engine, t.session, q.chooser, q.request_id, a.clone())
        .unwrap_or_else(|e| panic!("{e:?}: {a:?} to {q:?}"))
}
/// Takes the offered cast of `object` in `mode`, up to the first question.
pub fn cast(t: &mut Table, object: ObjectId, mode: &str) {
    let action = actions(t)
        .into_iter()
        .find(|a| {
            matches!(a, R::InitiateCast { object: o, cast_mode, .. }
                if *o == object && cast_mode == mode)
        })
        .unwrap_or_else(|| panic!("{mode} cast not offered: {:?}", actions(t)));
    submit(t, action);
}
/// Takes the offered activation of the ability `id` (or an ability it expands into).
pub fn activate(t: &mut Table, object: ObjectId, id: &str) {
    let action = actions(t)
        .into_iter()
        .find(|a| {
            matches!(a, R::Activate { object: o, ability_id }
                if *o == object && ability_id.starts_with(id))
        })
        .unwrap_or_else(|| panic!("{id} not offered: {:?}", actions(t)));
    submit(t, action);
}
pub fn has_priority(t: &Table) -> bool {
    matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
}
pub fn x_range(t: &Table) -> Option<(u64, u64)> {
    let ChoicePayload::ChooseCostsAndX { x_range, .. } = t.request().payload else {
        panic!("no cost question: {:?}", t.request())
    };
    x_range
}
/// The default cost choices, with the alternative cost of the chosen cast mode.
fn costs(q: &PendingChoiceRequest) -> R {
    let ChoicePayload::ChooseCostsAndX {
        alternative_costs, ..
    } = &q.payload
    else {
        panic!("no cost question: {q:?}")
    };
    let mut answer = q.default_on_timeout.clone();
    let R::ConfigureCosts { alternative, .. } = &mut answer else {
        panic!("{answer:?}")
    };
    *alternative = (!alternative_costs.is_empty()).then_some(0);
    answer
}
/// Announces X.
pub fn choose_x(t: &mut Table, value: u64) {
    let mut answer = costs(&t.request());
    if let R::ConfigureCosts { x, .. } = &mut answer {
        *x = Some(value);
    }
    submit(t, answer);
}
pub fn legal_targets(t: &Table) -> Vec<Vec<ChoiceTarget>> {
    let ChoicePayload::ChooseTargets { slots, .. } = t.request().payload else {
        panic!("no target question: {:?}", t.request())
    };
    slots.into_iter().map(|s| s.legal).collect()
}
pub fn choose_targets(t: &mut Table, objects: &[ObjectId]) {
    let targets = objects
        .iter()
        .map(|o| vec![ChoiceTarget::Object(*o)])
        .collect();
    submit(t, R::SelectTargets { targets });
}
/// Pays: every mana ability until the payment is covered. Any other question gets its default,
/// and an offer gets `yes`.
pub fn reply(q: &PendingChoiceRequest, yes: bool) -> R {
    if q.validate(&R::Yes).is_ok() {
        return if yes { R::Yes } else { R::No };
    }
    match &q.payload {
        ChoicePayload::PayManaAndCosts {
            auto_pay,
            mana_abilities,
            ..
        } => R::PayCosts {
            auto_pay: *auto_pay,
            methods: vec![],
            mana_abilities: if *auto_pay {
                vec![]
            } else {
                mana_abilities.clone()
            },
        },
        ChoicePayload::ChooseCostsAndX { .. } => costs(q),
        _ => scripted_answer(q),
    }
}
/// Answers questions until a player has priority; gives those questions.
pub fn finish(t: &mut Table) -> Vec<PendingChoiceRequest> {
    let mut asked = vec![];
    while !has_priority(t) {
        let q = t.request();
        submit(t, reply(&q, true));
        asked.push(q);
        assert!(asked.len() < 40, "endless questions: {asked:?}");
    }
    asked
}
pub fn stack(t: &Table) -> usize {
    t.view()["zones"]["stack"].as_array().unwrap().len()
}
/// Resolves the whole stack; player 1 has priority afterwards in their own turn.
pub fn settle(t: &mut Table) {
    for _ in 0..80 {
        finish(t);
        if stack(t) == 0 {
            return;
        }
        submit(t, R::PassPriority);
    }
    panic!("the stack does not empty");
}
/// [`settle`], from the announcement of a spell or ability on.
pub fn complete(t: &mut Table) {
    finish(t);
    settle(t);
}
/// Player 1 activates `id` of the console in response and only that resolves.
pub fn respond_with(t: &mut Table, console: ObjectId, id: &str) {
    let before = stack(t);
    assert_eq!(t.request().chooser, P1);
    activate(t, console, id);
    finish(t);
    assert_eq!(stack(t), before + 1, "{id} is on the stack");
    for _ in 0..10 {
        if stack(t) == before {
            return;
        }
        submit(t, R::PassPriority);
        finish(t);
    }
    panic!("{id} does not resolve");
}

/// Passes until `player` has priority with an empty stack in `step` (or a main phase) of `turn`.
pub fn until(t: &mut Table, turn: u64, phase: &str, step: Option<&str>, player: PlayerId) {
    for _ in 0..400 {
        let info = &t.view()["turnInfo"];
        if has_priority(t)
            && t.request().chooser == player
            && stack(t) == 0
            && info["turnNumber"] == turn
            && info["phase"] == phase
            && step.is_none_or(|s| info["step"] == s)
        {
            return;
        }
        let q = t.request();
        submit(t, reply_passing(&q));
    }
    panic!("not reached: {}", t.view()["turnInfo"]);
}
fn reply_passing(q: &PendingChoiceRequest) -> R {
    match q.payload {
        ChoicePayload::PriorityAction { .. } => R::PassPriority,
        _ => reply(q, true),
    }
}

// ---------------------------------------------------------------------------------------------
// Views.

pub fn seen_by(t: &Table, viewer: Viewer) -> Value {
    json!(t.engine.get_player_view(t.session, viewer).unwrap())
}
/// What player 1 knows about positions in their library: index to definition.
pub fn known_positions(t: &Table) -> Value {
    seen_by(t, Viewer::Player(P1))["zones"]["libraries"]["PLAYER_1"]["knownPositions"].clone()
}
/// The definition player 1 sees on top of their library.
pub fn known_top(t: &Table) -> Option<String> {
    known_positions(t)["0"].as_str().map(str::to_owned)
}
/// The views of the opponent and of a spectator, without the state hash: it covers the
/// omniscient state by definition and is the same for every viewer.
pub fn outsiders(t: &Table) -> [String; 2] {
    [Viewer::Player(P2), Viewer::Spectator].map(|v| {
        let mut v = seen_by(t, v);
        assert!(v.as_object_mut().unwrap().remove("stateHash").is_some());
        v.to_string()
    })
}
/// What the last accepted answer told the opponent and a spectator.
pub fn told(t: &Table) -> [String; 2] {
    [Viewer::Player(P2), Viewer::Spectator]
        .map(|v| json!(t.engine.get_domain_events(t.session, v).unwrap()).to_string())
}
/// Nothing about the card `id` reaches the opponent or a spectator: not in their views, not in
/// what they are told, not in a question the opponent is asked.
pub fn assert_hidden(t: &Table, id: &str) {
    for v in outsiders(t).into_iter().chain(told(t)) {
        assert!(!v.contains(id), "{id} leaks: {v}");
    }
    let q = t.request();
    if q.chooser == P2 {
        let q = format!("{q:?}");
        assert!(!q.contains(id), "{id} leaks: {q}");
    }
}
