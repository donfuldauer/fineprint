// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Synthetic double-faced cards, a console of effects and a question-by-question driver for the
//! tests of defeated Sieges and of spells cast transformed (REQ-SBA-001, REQ-OBJ-002). Included
//! with `#[path]`; on its own it is an empty test target.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::StepResult;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

pub use hand::support::{bytes, pending, respond, scripted_answer};
pub use hand::{P1, P2, Table, card, of_type, sorcery};

pub const SIEGE: &str = "test.siege";
pub const BACK: &str = "test.siege_back";
pub const CONSOLE: &str = "test.console";
/// The mana value of the front face of [`siege`].
pub const FRONT_MV: i64 = 3;
/// The defense of [`siege`].
pub const DEFENSE: i64 = 3;
/// What the watcher of [`transform_watcher`] gains for each transformation.
pub const TRANSFORM_BOUNTY: i64 = 100;

// ---------------------------------------------------------------------------------------------
// Cards.

pub fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
pub fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
pub fn opponent() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
pub fn itself() -> Value {
    json!({"ref": "SELF"})
}
pub fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": lit(n)})
}
pub fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": "run", "effect": effect})
}
pub fn keyword(name: &str, params: Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": name, "params": params})
}
pub fn rule(id: &str, effect: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": id, "effects": [effect]})
}
pub fn char_effect(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": layer, "affected": affected, "modification": modification})
}
/// "When this enters, you gain `n` life."
pub fn enters_gain(n: i64) -> Value {
    let id = format!("enters_{n}");
    json!({"kind": "TRIGGERED", "abilityId": id, "trigger": {"mode": "EVENT",
        "event": {"kind": "ENTERS", "subject": itself()}}, "effect": [gain(n)]})
}

/// One physical card with the faces of `front` and `back`. The back face has no mana cost.
pub fn double(
    front: CardDefinitionDSL,
    back: CardDefinitionDSL,
    layout: LayoutBehavior,
) -> CardDefinitionDSL {
    let mut out = front;
    let mut back = back.faces.into_iter().next().unwrap();
    back.face_kind = FaceKind::Back;
    if layout == LayoutBehavior::DfcNonmodal {
        back.mana_cost = None;
    }
    out.layout = layout;
    out.faces.push(back);
    out.seal().unwrap()
}

/// A single-faced battle with `defense`, and these subtypes and mana cost.
pub fn battle(
    id: &str,
    subtypes: &[&str],
    defense: Option<u32>,
    cost: &str,
    abilities: Value,
) -> CardDefinitionDSL {
    let mut c = card(id, "Battle", subtypes, cost, abilities);
    c.faces[0].defense = defense.map(Into::into);
    c.seal().unwrap()
}

/// The front face of the Siege under test alone: mana cost {3}, defense 3, no printed ability.
pub fn siege_front(id: &str) -> CardDefinitionDSL {
    battle(id, &["Siege"], Some(DEFENSE as u32), "{3}", json!([]))
}

/// The Siege under test: [`siege_front`] and this back face.
pub fn siege(back: CardDefinitionDSL) -> CardDefinitionDSL {
    double(siege_front(SIEGE), back, LayoutBehavior::DfcNonmodal)
}

/// A 2/2 creature back face: "When this enters, you gain 10 life."
pub fn creature_back() -> CardDefinitionDSL {
    card(BACK, "Creature", &[], "{0}", json!([enters_gain(10)]))
}

/// A back face of `kind` with this SPELL effect.
pub fn spell_back(kind: &str, effect: Value) -> CardDefinitionDSL {
    card(BACK, kind, &[], "{0}", json!([spell(effect)]))
}

/// An artifact with one ability per effect list, each "Pay 1 life: ...".
pub fn console(abilities: &[(&str, Value)]) -> CardDefinitionDSL {
    let abilities: Vec<Value> = abilities
        .iter()
        .map(|(id, effect)| {
            json!({"kind": "ACTIVATED", "abilityId": id,
                "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}], "effect": effect})
        })
        .collect();
    card(CONSOLE, "Artifact", &[], "{0}", json!(abilities))
}

/// "Put the battles in your hand onto the battlefield."
pub fn deploy() -> (&'static str, Value) {
    ("deploy", json!([put_from_hand(you(), "Battle")]))
}
/// "Put the `kind` cards `owner` owns in hand onto the battlefield under your control."
pub fn put_from_hand(owner: Value, kind: &str) -> Value {
    json!({"op": "MOVE", "toZone": "BATTLEFIELD", "underControlOf": you(),
        "objects": owned(owner, "HAND", kind)})
}
/// The `kind` cards `owner` owns in `zone`.
pub fn owned(owner: Value, zone: &str, kind: &str) -> Value {
    json!({"zones": [zone], "op": "AND", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": kind}},
        {"pred": "OWNED_BY", "player": owner}]})
}
/// "Remove `n` defense counters from each battle."
pub fn pull(n: i64) -> Value {
    json!({"op": "REMOVE_COUNTERS", "objects": of_type("Battle"), "kind": "defense",
        "count": lit(n)})
}
/// "This deals `n` damage to each battle."
pub fn hit(n: i64) -> Value {
    json!({"op": "DEAL_DAMAGE", "source": itself(), "recipients": of_type("Battle"),
        "amount": lit(n)})
}
/// "Move each battle to `zone`."
pub fn send_battles(zone: &str) -> Value {
    json!({"op": "MOVE", "objects": of_type("Battle"), "toZone": zone})
}
/// "Counter each `kind` spell."
pub fn counter(kind: &str) -> Value {
    json!({"op": "COUNTER_SPELL", "objects": {"zones": ["STACK"], "pred": "HAS_CARD_TYPE",
        "value": {"name": kind}}})
}
/// "Until end of turn, `effect`."
pub fn this_turn(effect: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [effect]})
}
/// "`player` gains control of each `kind`."
pub fn hand_over(player: Value, kind: &str) -> Value {
    json!({"op": "GAIN_CONTROL", "objects": of_type(kind), "player": player,
        "duration": {"kind": "PERMANENT"}})
}

/// An enchantment with "Whenever a permanent transforms or converts, you gain 100 life."
pub fn transform_watcher() -> CardDefinitionDSL {
    let watch = |id: &str, kind: &str| {
        json!({"kind": "TRIGGERED", "abilityId": id, "trigger": {"mode": "EVENT",
            "event": {"kind": kind, "subject": {"zones": ["BATTLEFIELD"]}}},
            "effect": [gain(TRANSFORM_BOUNTY)]})
    };
    card(
        "test.watcher",
        "Enchantment",
        &[],
        "{0}",
        json!([watch("t", "TRANSFORMED"), watch("c", "CONVERTED")]),
    )
}

/// An enchantment with this RULE effect.
pub fn law(effect: Value) -> CardDefinitionDSL {
    card(
        "test.law",
        "Enchantment",
        &[],
        "{0}",
        json!([rule("law", effect)]),
    )
}
/// "Players can't cast `kind` spells."
pub fn cannot_cast(kind: &str) -> CardDefinitionDSL {
    law(
        json!({"type": "RULE", "kind": "PROHIBITION", "players": {"players": "ALL_PLAYERS"},
        "action": "CAST", "objects": {"zones": ["STACK"], "pred": "HAS_CARD_TYPE",
            "value": {"name": kind}}}),
    )
}
/// "Creature spells cost {1} more to cast."
pub fn tax() -> CardDefinitionDSL {
    law(json!({"type": "RULE", "kind": "COST_INCREASE",
        "objects": {"zones": ["STACK"], "pred": "IS_CREATURE"},
        "cost": [{"cost": "PAY_MANA", "mana": "{1}"}]}))
}
/// An artifact with "{T}: Add `mana`."
pub fn rock(mana: &str) -> CardDefinitionDSL {
    card(
        "test.rock",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind": "ACTIVATED", "abilityId": "make", "isManaAbility": true,
            "cost": [{"cost": "TAP_SOURCE"}],
            "effect": [{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
                "params": {"mana": mana}}]}]),
    )
}

/// `c` with this mana cost on face `face`.
pub fn with_cost(mut c: CardDefinitionDSL, face: usize, cost: &str) -> CardDefinitionDSL {
    c.faces[face].mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    c.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// The match.

/// Player 1's first main phase; both players hold exactly `cards`.
pub fn table(cards: Vec<CardDefinitionDSL>) -> Table {
    let list: Vec<_> = cards.into_iter().map(|c| (c, 1)).collect();
    Table::new(&list, 2, 0)
}

/// [`table`], with the console and then each of `first` cast, and the console's "deploy" used.
pub fn deployed(cards: Vec<CardDefinitionDSL>, first: &[&str]) -> Table {
    let mut t = table(cards);
    for id in first {
        t.act(id, None);
    }
    t.act(CONSOLE, None);
    fire(&mut t, "deploy");
    t
}

/// Answers the pending question.
pub fn submit(t: &mut Table, a: R) -> StepResult {
    let q = t.request();
    respond(&mut t.engine, t.session, q.chooser, q.request_id, a.clone())
        .unwrap_or_else(|e| panic!("{e:?}: {a:?} to {q:?}"))
}

pub fn has_priority(t: &Table) -> bool {
    matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
}
/// A yes or no question.
pub fn is_offer(q: &PendingChoiceRequest) -> bool {
    q.validate(&R::Yes).is_ok() && q.validate(&R::No).is_ok()
}

/// A complete answer to a question other than priority: `yes` for an offer, every mana ability
/// until the payment is covered, no optional cost.
pub fn sensible(q: &PendingChoiceRequest, yes: bool) -> R {
    if is_offer(q) {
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
        _ => scripted_answer(q),
    }
}

/// Answers questions until a player has priority; gives those questions.
pub fn finish(t: &mut Table, yes: bool) -> Vec<PendingChoiceRequest> {
    let mut asked = vec![];
    while !has_priority(t) {
        let q = t.request();
        submit(t, sensible(&q, yes));
        asked.push(q);
        assert!(asked.len() < 40, "endless questions: {asked:?}");
    }
    asked
}

/// Passes priority until a question other than priority comes up, or the stack is empty.
pub fn question(t: &mut Table) -> Option<PendingChoiceRequest> {
    for _ in 0..60 {
        let q = t.request();
        if !has_priority(t) {
            return Some(q);
        }
        if stack(t).is_empty() {
            return None;
        }
        submit(t, R::PassPriority);
    }
    panic!("the stack does not empty");
}

/// The next question, which must be a yes or no question.
pub fn offer(t: &mut Table) -> PendingChoiceRequest {
    let q = question(t).unwrap_or_else(|| panic!("no offer; zones: {}", t.view()["zones"]));
    assert!(is_offer(&q), "not an offer: {q:?}");
    q
}

/// Resolves the whole stack, answering offers `yes`; gives the questions asked.
pub fn settle(t: &mut Table, yes: bool) -> Vec<PendingChoiceRequest> {
    let mut asked = vec![];
    while question(t).is_some() {
        asked.extend(finish(t, yes));
    }
    asked
}

pub fn stack(t: &Table) -> Vec<Value> {
    t.view()["zones"]["stack"].as_array().unwrap().clone()
}
fn ids(objects: &[Value]) -> Vec<Value> {
    objects.iter().map(|o| o["objectId"].clone()).collect()
}

/// Activates `ability` of player 1's console and resolves only it: what triggered is on the
/// stack. Player 1 takes priority first if another player has it.
pub fn fire(t: &mut Table, ability: &str) {
    for _ in 0..4 {
        if t.request().chooser == P1 && has_priority(t) {
            break;
        }
        submit(t, R::PassPriority);
    }
    let before = ids(&stack(t));
    t.begin(CONSOLE, Some(ability));
    let own: Vec<Value> = ids(&stack(t))
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect();
    assert_eq!(own.len(), 1, "{ability} is on the stack");
    while ids(&stack(t)).contains(&own[0]) {
        if has_priority(t) {
            submit(t, R::PassPriority);
        } else {
            finish(t, true);
        }
    }
    finish(t, true);
}

/// Where a physical card is: every zone with an object of it, and the object.
pub fn places(t: &Table, card: &Value) -> Vec<(String, Value)> {
    let mut out = vec![];
    let v = t.view();
    for (zone, content) in v["zones"].as_object().unwrap() {
        let lists: Vec<&Value> = match content {
            Value::Object(m) => m.values().collect(),
            other => vec![other],
        };
        for o in lists.iter().filter_map(|l| l.as_array()).flatten() {
            if o["cardId"] == *card {
                out.push((zone.clone(), o.clone()));
            }
        }
    }
    out
}
/// The one zone the card is in, and its object there.
pub fn place(t: &Table, card: &Value) -> (String, Value) {
    let mut all = places(t, card);
    assert_eq!(all.len(), 1, "one place: {all:?}");
    all.remove(0)
}
pub fn zone_of(t: &Table, card: &Value) -> String {
    place(t, card).0
}

/// The physical card of the one permanent with this definition.
pub fn permanent_card(t: &Table, id: &str) -> Value {
    let v = t.view();
    let all: Vec<&Value> = v["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["cardDefId"] == id)
        .collect();
    assert_eq!(all.len(), 1, "one {id}: {all:?}");
    assert!(all[0]["cardId"].is_string(), "{}", all[0]);
    all[0]["cardId"].clone()
}

/// The face an object shows: name, card types and mana value.
pub fn shows(o: &Value) -> (String, Vec<String>, i64) {
    let c = &o["evaluatedCharacteristics"];
    let types = c["cardTypes"].as_array().unwrap_or_else(|| panic!("{o}"));
    (
        c["name"].as_str().unwrap().to_owned(),
        types
            .iter()
            .map(|t| t.as_str().unwrap().to_owned())
            .collect(),
        c["manaValue"].as_i64().unwrap(),
    )
}
/// [`shows`] for a face named `name` with one card type (views spell types in capitals).
pub fn face(name: &str, kind: &str, mana_value: i64) -> (String, Vec<String>, i64) {
    (name.to_owned(), vec![kind.to_uppercase()], mana_value)
}
/// The front face of [`siege`].
pub fn front_face() -> (String, Vec<String>, i64) {
    face(SIEGE, "Battle", FRONT_MV)
}

/// The Siege's own ability and nothing else is on the stack, and the Siege is still on the
/// battlefield with no defense counter (CR 603.2c, 704.5v).
pub fn assert_one_trigger(t: &Table, siege: &Value, controller: &str) {
    let on_stack = stack(t);
    assert_eq!(on_stack.len(), 1, "one trigger: {on_stack:?}");
    assert_eq!(on_stack[0]["controllerId"], controller, "{}", on_stack[0]);
    let (zone, o) = place(t, siege);
    assert_eq!(zone, "battlefield");
    assert!(
        o["counters"]["defense"].is_null() || o["counters"]["defense"] == 0,
        "{o}"
    );
}

/// The card is the only object on the stack, as a spell of `controller` showing `expected`.
pub fn assert_spell(
    t: &Table,
    card: &Value,
    controller: &str,
    expected: &(String, Vec<String>, i64),
) {
    let (zone, o) = place(t, card);
    assert_eq!(zone, "stack");
    assert_eq!(&shows(&o), expected);
    assert_eq!(o["controllerId"], controller);
    assert_eq!(stack(t).len(), 1, "the ability has left: {:?}", stack(t));
}
