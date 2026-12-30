// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A sweep over broken definitions: whatever registers without a fault never leaves a match
//! unable to continue (REQ-ING-008, REQ-CORE-001, REQ-API-002; by analogy with CR 101.3, 609.3).
//! Public API only; synthetic cards only.
//!
//! Every node of the JSON of many abilities is replaced in turn by something that nothing defines.
//! What the DSL does not parse and what registration refuses is skipped; everything else is played.
//! The order and the number of the cases are fixed, and a failure names its case.
//!
//! Issues of their own, so not generated: replacements and printed power expressions that are
//! ignored (#406), chains of state-based actions (#422), destroying thousands of creatures (#423),
//! resolving every ability at registration (#428), malformed keyword names (#429), the type line
//! and the abilities of an inline token (#433), and moving an object to the stack (#440).

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::events::GameEvent;
use support::*;

// ---------------------------------------------------------------------------------------------
// Broken variants.

/// Strings that are never changed: selecting a variant by them is what the parser checks, and a
/// malformed keyword name is #429.
const FIXED: [&str; 6] = ["kind", "abilityId", "keyword", "mode", "type", "castMode"];

/// What can stand in the place of `v`, the member `key` of its parent.
fn variants(key: &str, v: &Value) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = vec![];
    match v {
        Value::Object(m) => {
            if m.contains_key("LITERAL") {
                out.push(("unbound value", unbound()));
                out.push(("unknown token", unknown_token()));
                out.push(("greatest number", max()));
                out.push(("least number", math("SUB", lit(-1), max())));
                out.push(("negative", lit(-3)));
                return out;
            }
            if m.contains_key("ref") || m.contains_key("players") {
                out.push(("unbound reference", nobody()));
                out.push(("no such target", json!({"ref": "TARGET", "slot": 7})));
                out.push((
                    "nothing remembered",
                    json!({"ref": "REMEMBERED", "key": "nope"}),
                ));
                out.push(("wrong selector", json!({"zones": ["EXILE"]})));
            }
            if m.contains_key("name") && m.len() == 1 {
                out.push(("unknown token", json!({"textToken": "nope"})));
            }
            if m.contains_key("pred") && !m.contains_key("zones") {
                out.push(("bad condition", bad_condition()));
            }
            if m.contains_key("zones") {
                let mut bad = both(&[json!({"pred": "POWER", "cmp": "GE", "value": unbound()})]);
                bad["zones"] = m["zones"].clone();
                out.push(("bad selector", bad));
                out.push(("other kind", json!({"players": "ALL_PLAYERS"})));
            }
            if m.contains_key("op") && key == "instruction" {
                for kind in [
                    "OBJECTS", "MODE", "NUMBER", "COLOR", "YES_NO", "PILE", "DIVISION",
                ] {
                    let mut with = v.clone();
                    with["choice"] = json!({"chooser": you(), "kind": kind});
                    out.push(("choice without candidates", with));
                }
                let mut with = v.clone();
                with["choice"] = json!({"chooser": nobody(), "kind": "OBJECTS",
                    "candidates": {"SELECTOR": {"zones": ["BATTLEFIELD"]}}, "min": lit(9)});
                out.push(("choice of nobody", with));
            }
            let mut more = v.clone();
            more["nonsense"] = json!(1);
            out.push(("unknown key", more));
            for name in m.keys() {
                let mut less = v.clone();
                less.as_object_mut().unwrap().remove(name);
                out.push(("member missing", less));
            }
        }
        Value::Array(a) => {
            out.push(("empty list", json!([])));
            for (what, item) in [
                ("number in the list", json!(7)),
                ("empty name in the list", json!("")),
                ("unknown name in the list", json!("NOPE")),
                ("object in the list", json!({"nonsense": 1})),
            ] {
                let mut more = a.clone();
                more.push(item);
                out.push((what, json!(more)));
            }
        }
        Value::String(_) if FIXED.contains(&key) => {}
        Value::String(_) => {
            out.push(("unknown name", json!("NOPE")));
            out.push(("empty name", json!("")));
            out.push(("number for a name", json!(7)));
            out.push(("object for a name", json!({"nonsense": 1})));
        }
        Value::Number(_) => {
            out.push(("zero", json!(0)));
            out.push(("negative number", json!(-7)));
            out.push(("great number", json!((1_i64 << 53) - 1)));
            out.push(("name for a number", json!("NOPE")));
            out.push(("unbound for a number", unbound()));
        }
        Value::Bool(b) => {
            out.push(("other flag", json!(!b)));
            out.push(("name for a flag", json!("NOPE")));
        }
        Value::Null => {}
    }
    out
}
/// Every copy of `v` with one node replaced, and where and how.
fn broken(v: &Value, key: &str) -> Vec<(String, Value)> {
    fn walk(v: &Value, key: &str, at: &str, out: &mut Vec<(String, Value)>) {
        for (what, new) in variants(key, v) {
            out.push((format!("{at}: {what}"), new));
        }
        let mut child = |key: &str, at: String, old: &Value, put: &dyn Fn(Value) -> Value| {
            let mut inner = vec![];
            walk(old, key, &at, &mut inner);
            out.extend(inner.into_iter().map(|(at, new)| (at, put(new))));
        };
        match v {
            Value::Object(m) => {
                for (member, old) in m {
                    // The parser checks the numbers of a literal; #433: what an inline token is
                    // made of.
                    if ["LITERAL", "inline"].contains(&member.as_str()) {
                        continue;
                    }
                    child(member, format!("{at}/{member}"), old, &|new| {
                        let mut v = v.clone();
                        v[member] = new;
                        v
                    });
                }
            }
            Value::Array(a) => {
                let of = match key {
                    "effect" | "body" | "then" | "else" | "instructions" => "instruction",
                    _ => key,
                };
                for (i, old) in a.iter().enumerate() {
                    child(of, format!("{at}/{i}"), old, &|new| {
                        let mut v = v.clone();
                        v[i] = new;
                        v
                    });
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    walk(v, key, "", &mut out);
    out
}

// ---------------------------------------------------------------------------------------------
// A match.

const BEAR: &str = "test.bear";
const STEPS: usize = 160;

/// The card under test, or `None` if the DSL does not parse it.
fn made(kind: &str, abilities: &Value) -> Option<CardDefinitionDSL> {
    let mut c = card(THING, kind, &[], "{0}", json!([]));
    c.faces[0].abilities = serde_json::from_value(abilities.clone()).ok()?;
    let c = c.seal().ok()?;
    // What the DSL cannot read back cannot be registered either.
    CardDefinitionDSL::from_json(&serde_json::to_vec(&c).ok()?).ok()
}
fn turns_begun(r: &StepResult) -> usize {
    let begins = |e: &GameEvent| matches!(e, GameEvent::TurnBegins { .. });
    r.events
        .iter()
        .filter(|e| begins(e.instance.event()))
        .count()
}
/// Plays the card with a creature of each player there, activates every ability that
/// is offered (each at most once) and attacks with everything, until another `turns` turns have
/// begun or the game ends. The card itself must have been played. Gives the public faults and how
/// many of its abilities were activated, or `None` if registration refuses the card.
fn play(c: &CardDefinitionDSL, turns: usize) -> Option<(Vec<String>, usize)> {
    let cards = [c.clone(), bear(BEAR, json!([haste()]))];
    let mut engine = RulesEngine::new();
    let mut all = cards.to_vec();
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    if !engine.register_card_definitions(all).rejected.is_empty()
        || engine
            .get_card_support_report()
            .iter()
            .any(|r| !r.faults.is_empty())
    {
        return None;
    }
    let mut l = seated(engine, 2, 12);
    put(&mut l.t, BEAR, ZoneId::Battlefield, P2);
    field(&mut l.t, BEAR);
    let it = in_hand(&mut l.t, THING);
    let (mut begun, mut actions_taken) = (0, 0);
    let (mut played, mut activated) = (false, 0);
    let mut used = std::collections::BTreeMap::new();
    for step in 0..STEPS {
        let Some(q) = pending(&l.t.engine, l.t.session) else {
            assert!(played, "the card was not played");
            return Some((l.faults, activated));
        };
        let mut answers = vec![];
        match &q.payload {
            ChoicePayload::PriorityAction { actions, .. } => {
                for a in actions {
                    let n = used.entry(format!("{a:?}")).or_insert(0);
                    if q.chooser == P1 && *n == 0 && actions_taken < 6 {
                        *n += 1;
                        actions_taken += 1;
                        answers.push(a.clone());
                        break;
                    }
                }
                answers.push(R::PassPriority);
            }
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
                answers.push(R::SubmitAttackers { attacks });
            }
            // Now and then the default instead of the willing answer.
            _ if step % 7 != 6 => answers.push(reply(&q, true)),
            _ => {}
        }
        let (e, s) = (&mut l.t.engine, l.t.session);
        let mut errors = vec![];
        let mut done = None;
        for a in answers {
            match respond(e, s, q.chooser, q.request_id, a.clone()) {
                Ok(r) => {
                    played |= about(&a) == Some(it);
                    activated += usize::from(matches!(a, R::Activate { .. }));
                    done = Some(r);
                    break;
                }
                Err(e) => errors.push(format!("{a:?}: {e}")),
            }
        }
        if done.is_none() {
            match e.submit_timeout(s, q.chooser) {
                Ok(r) => done = Some(r),
                Err(e) => panic!("STALL: timeout: {e}; {errors:?}"),
            }
        }
        let r = done.unwrap();
        assert!(r.game_over.is_some() || r.pending.is_some(), "paused");
        if (r.domain_events.iter()).any(|e| matches!(e, EngineDomainEvent::EngineFault { .. })) {
            l.faults.extend(public_faults(&l.t.engine, l.t.session));
        }
        begun += turns_begun(&r);
        if begun == turns {
            assert!(played, "the card was not played");
            return Some((l.faults, activated));
        }
    }
    panic!("no later turn: {}", l.t.view()["turnInfo"]);
}
/// Plays every broken variant of every seed. At least `least` of them must have been played and
/// at least one must have reported a fault, so that the sweep can't become empty unnoticed.
fn sweep(kind: &str, seeds: &[Value], least: usize) {
    // Into turn 3: each player has had a turn.
    assert!(
        sweep_with(kind, seeds, 2, with_enters, least) > 0,
        "no case reported a fault"
    );
}
/// The ability, next to a trigger that puts a counter on its source and draws a card.
fn with_enters(ability: &Value) -> Value {
    let mut count = enters(json!([put_on_self("charge", lit(1)), draw(lit(1))]));
    count["abilityId"] = json!("count");
    json!([ability, count])
}
/// [`sweep`] where registration may refuse, or play may skip in silence, whatever is broken. Gives
/// the number of cases with a public fault.
fn sweep_quietly(kind: &str, seeds: &[Value], turns: usize, least: usize) -> usize {
    sweep_with(kind, seeds, turns, with_enters, least)
}
fn sweep_with(
    kind: &str,
    seeds: &[Value],
    turns: usize,
    wrap: impl Fn(&Value) -> Value,
    least: usize,
) -> usize {
    let mut cases = vec![];
    for (i, seed) in seeds.iter().enumerate() {
        let op = seed["op"].as_str().unwrap_or("ability").to_owned();
        let good = made(kind, &wrap(seed));
        let good = good.unwrap_or_else(|| panic!("seed {i} is not read: {seed}"));
        // How often the seed itself is activated at least; a broken variant may not be on offer.
        let uses = usize::from(seed["kind"] == "ACTIVATED");
        cases.push((format!("seed {i} {op}, unbroken"), (good, Some(uses))));
        let key = if seed["op"].is_string() {
            "instruction"
        } else {
            ""
        };
        for (what, v) in broken(seed, key) {
            // Everything is exiled and returned in each cleanup step for ever: a valid effect.
            if op == "EXILE_UNTIL" && what == "/objects: member missing" {
                continue;
            }
            // Activated abilities differ in their costs; the rest is broken once.
            if i > 0 && seed["cost"].is_array() && !what.starts_with("/cost") {
                continue;
            }
            if let Some(c) = made(kind, &wrap(&v)) {
                cases.push((format!("seed {i} {op} {what}"), (c, None)));
            }
        }
    }
    let played = std::cell::Cell::new(0);
    let faulty = std::cell::Cell::new(0);
    each_case(cases, |(c, good)| {
        let result = play(&c, turns);
        if let Some(uses) = good {
            let (faults, activated) = result.as_ref().expect("the seed itself is refused");
            assert_eq!(*faults, Vec::<String>::new(), "the seed itself");
            assert!(*activated >= uses, "the seed is not activated");
        }
        // What registration refuses is not played; `least` bounds how much of that there is.
        if let Some((faults, _)) = result {
            played.set(played.get() + 1);
            faulty.set(faulty.get() + usize::from(!faults.is_empty()));
        }
    });
    assert!(
        played.get() >= least,
        "only {} cases were played",
        played.get()
    );
    faulty.get()
}

// ---------------------------------------------------------------------------------------------
// Instructions.

fn creatures_there() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn hand_card() -> Value {
    json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": you(), "count": lit(1)})
}
fn end() -> Value {
    json!({"kind": "UNTIL_END_OF_TURN"})
}
fn on(op: &str) -> Value {
    json!({"op": op, "objects": creatures_there()})
}
fn with(mut v: Value, more: Value) -> Value {
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}
/// Each instruction as the middle of an enters trigger, broken in every way. Registration refuses
/// some of the variants that would report a fault, or all of them: `reported` is whether any is left.
fn sweep_instructions(all: &[Value], least: usize, reported: bool) {
    let faulty = sweep_with("Artifact", all, 1, |i| json!([between(i)]), least);
    assert_eq!(faulty > 0, reported, "{faulty} cases reported a fault");
}

#[test]
fn req_ing_008_life_damage_and_counters_never_stall() {
    let seeds = vec![
        gain(1),
        loses(lit(1)),
        json!({"op": "SET_LIFE", "player": you(), "amount": lit(9)}),
        damage(foes(), lit(2)),
        with(damage(creatures_there(), lit(2)), json!({"divided": true})),
        json!({"op": "PREVENT", "duration": end(), "recipients": you(), "amount": lit(1)}),
        json!({"op": "FIGHT", "first": creatures_there(), "second": creatures_there()}),
        json!({"op": "BITE", "source": itself(), "target": creatures_there()}),
        with(
            on("PUT_COUNTERS"),
            json!({"kind": "+1/+1", "count": lit(2)}),
        ),
        with(
            on("REMOVE_COUNTERS"),
            json!({"kind": "charge", "count": lit(1)}),
        ),
        json!({"op": "MOVE_COUNTERS", "from": itself(), "to": creatures_there(),
            "kind": "charge", "count": lit(1)}),
        json!({"op": "PROLIFERATE"}),
        json!({"op": "INCREASE_SPEED", "player": you(), "amount": lit(1)}),
        json!({"op": "SET_DESIGNATION", "kind": "citysBlessing", "value": true, "to": you()}),
    ];
    sweep_instructions(&seeds, 60, true);
}

#[test]
fn req_ing_008_tokens_never_stall() {
    let body = json!({"name": "Body", "cardTypes": ["Creature"], "power": 1, "toughness": 1});
    let seeds = vec![
        with(bodies(lit(1)), json!({"controller": you()})),
        json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": body,
            "modifiers": {"tapped": true}}),
        json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": "Treasure", "count": lit(1)}),
        json!({"op": "CREATE_COPY_TOKEN", "of": creatures_there(), "except": {
            "power": 3, "toughness": 3, "addSubtypes": ["Wall"], "colors": ["red"]}}),
        json!({"op": "AMASS", "n": lit(1)}),
        json!({"op": "INCUBATE", "n": lit(1)}),
        json!({"op": "POPULATE"}),
        json!({"op": "EMPOWER_ALLY", "n": lit(1)}),
        json!({"op": "BLIGHT", "n": lit(1)}),
    ];
    sweep_instructions(&seeds, 25, true);
}

#[test]
fn req_ing_008_cards_and_zones_never_stall() {
    let seeds = vec![
        draw(lit(1)),
        json!({"op": "MILL", "player": you(), "count": lit(1)}),
        json!({"op": "DISCARD", "player": you(), "count": lit(1)}),
        json!({"op": "MOVE", "objects": hand_card(), "toZone": "BATTLEFIELD", "tapped": true,
            "underControlOf": you()}),
        json!({"op": "MOVE", "objects": hand_card(), "toZone": "LIBRARY", "position": "TOP"}),
        json!({"op": "SEARCH_LIBRARY", "player": you(), "selector": {"zones": ["LIBRARY"]},
            "count": lit(1), "toZone": "HAND"}),
        json!({"op": "SHUFFLE", "player": you()}),
        json!({"op": "REVEAL", "objects": hand_card(), "to": foes()}),
        json!({"op": "LOOK_AT", "objects": hand_card(), "player": you()}),
        json!({"op": "PUT_ON_TOP_OR_BOTTOM", "objects": hand_card(), "player": you()}),
        json!({"op": "PLAY_PERMISSION_GRANT", "objects": hand_card(), "duration": end(),
            "who": you()}),
        json!({"op": "SACRIFICE", "player": you(), "selector": creatures_there(),
            "count": lit(1)}),
        with(on("EXILE_UNTIL"), json!({"duration": end()})),
        json!({"op": "MANIFEST", "objects": hand_card()}),
        json!({"op": "CLOAK", "objects": hand_card()}),
        json!({"op": "DISCOVER", "n": lit(1)}),
        json!({"op": "CAST_FROM", "objects": {"zones": ["HAND"]}, "withoutPaying": true}),
        on("EXPLORE"),
        on("CONNIVE"),
    ];
    sweep_instructions(&seeds, 100, false);
}

#[test]
fn req_ing_008_permanents_never_stall() {
    let seeds = vec![
        on("DESTROY"),
        on("REGENERATE"),
        with(on("TAP_OR_UNTAP"), json!({"action": "TAP"})),
        on("TRANSFORM"),
        on("TURN_FACE_DOWN"),
        on("TURN_FACE_UP"),
        on("PHASE_OUT"),
        with(on("ATTACH"), json!({"to": itself()})),
        with(
            on("GAIN_CONTROL"),
            json!({"duration": end(), "player": you()}),
        ),
        json!({"op": "EXCHANGE_CONTROL", "first": creatures_there(), "second": itself()}),
        on("GOAD"),
        json!({"op": "WATERBEND", "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}]}),
        json!({"op": "COUNTER_SPELL", "objects": {"zones": ["STACK"]},
            "unless": [{"cost": "PAY_LIFE", "amount": lit(1)}]}),
        json!({"op": "COPY_SPELL_OR_ABILITY", "objects": {"zones": ["STACK"]}}),
    ];
    sweep_instructions(&seeds, 28, false);
}

#[test]
fn req_ing_008_flow_never_stalls() {
    let small = json!({"pred": "COMPARE", "cmp": "LE", "lhs": lit(1), "rhs": lit(1)});
    let players = json!({"players": "ALL_PLAYERS"});
    let seeds = vec![
        json!({"op": "IF", "cond": small, "then": [gain(1)], "else": [gain(2)]}),
        json!({"op": "FOR_EACH", "iterator": players, "body": [gain(1)]}),
        json!({"op": "FOR_EACH", "iterator": creatures_there(), "bind": "$c",
            "body": [{"op": "PUT_COUNTERS", "objects": {"ref": "BOUND", "var": "$c"},
                "kind": "charge", "count": lit(1)}]}),
        repeat(lit(2), json!([gain(1)])),
        json!({"op": "REPEAT_WHILE", "maxIter": 9, "body": [gain(1)], "cond": {
            "pred": "COMPARE", "cmp": "LT", "rhs": lit(23),
            "lhs": {"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}}}}),
        may(json!([gain(1)])),
        json!({"op": "UNLESS", "payer": you(), "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}],
            "body": [gain(5)]}),
        json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
            "modes": [{"id": "a", "effect": [gain(1)]}, {"id": "b", "effect": [gain(2)]}]}),
        json!({"op": "VOTE", "voters": players, "store": "v",
            "choice": {"chooser": you(), "kind": "MODE", "candidates": {"ENUM": ["n", "s"]}}}),
        json!({"op": "REMEMBER", "key": "k", "value": lit(1), "into": "MEMORY"}),
        json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain(1)], "effect": [gain(2)]}),
        json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [gain(1)],
            "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}}),
    ];
    sweep_instructions(&seeds, 70, true);
}

#[test]
fn req_ing_008_continuous_effects_never_stall() {
    let nested = triggered(
        "t",
        json!({"kind": "ATTACKS", "subject": itself()}),
        json!([gain(1)]),
    );
    let seeds = [
        (
            "7c",
            json!({"op": "MODIFY_PT", "power": 1, "toughness": lit(1)}),
        ),
        (
            "7b",
            json!({"op": "SET_BASE_PT", "power": 3, "toughness": 3}),
        ),
        (
            "4",
            json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"], "subtypes": ["Wall"]}),
        ),
        ("4", json!({"op": "SET_TYPES", "cardTypes": ["Creature"]})),
        ("5", json!({"op": "SET_COLORS", "colors": ["B"]})),
        ("6", json!({"op": "ADD_ABILITY", "ability": nested})),
        (
            "3",
            json!({"op": "REPLACE_TEXT_WORD", "category": "COLOR_WORD", "from": "red",
            "to": "blue"}),
        ),
    ]
    .map(|(layer, m)| change(layer, creatures_there(), m));
    sweep_instructions(&seeds, 40, true);
}

// ---------------------------------------------------------------------------------------------
// Abilities.

#[test]
fn req_ing_008_triggers_never_stall() {
    let small = json!({"pred": "COMPARE", "cmp": "GE", "lhs": lit(1), "rhs": lit(1)});
    let mut aimed = enters(json!([damage(json!({"ref": "TARGET", "slot": 0}), lit(1))]));
    aimed["targets"] = json!([target(0, creatures_there())]);
    let mut held = enters(json!([gain(1)]));
    held["interveningIf"] = small.clone();
    held["limit"] = json!({"perTurn": 1});
    held["optional"] = json!(true);
    let mut modal = enters(json!([]));
    modal["modes"] = json!({"min": 1, "max": 1, "modes": [
        {"id": "a", "effect": [gain(1)]}, {"id": "b", "effect": [gain(2)]}]});
    let step = json!({"kind": "TRIGGERED", "abilityId": "s", "effect": [gain(1)],
        "trigger": {"mode": "PHASE_STEP", "step": "UPKEEP", "whose": foes()}});
    let hears = |kind: &str, filters: Value| {
        let mut event = json!({"kind": kind, "subject": creatures_there()});
        if !filters.is_null() {
            event["filters"] = filters;
        }
        triggered("h", event, json!([gain(1)]))
    };
    let seeds: Vec<Value> = [
        aimed,
        held,
        modal,
        step,
        hears("ATTACKS", Value::Null),
        hears("DAMAGE_DEALT", json!({"combat": true})),
        hears(
            "ZONE_CHANGE",
            json!({"from": "BATTLEFIELD", "to": "GRAVEYARD"}),
        ),
    ]
    .into_iter()
    .collect();
    sweep("Artifact", &seeds, 60);
}

#[test]
fn req_ing_008_replacements_never_stall() {
    let mut held = replacing("r", "DRAWN", you(), json!([{"op": "SKIP"}]));
    held["condition"] = json!({"pred": "COMPARE", "cmp": "GE", "lhs": lit(1), "rhs": lit(1)});
    let modify = |set: Value| json!([{"op": "MODIFY_EVENT", "set": set}]);
    let mut leaves = replacing(
        "r",
        "ZONE_CHANGE",
        creatures_there(),
        modify(json!({"to": "EXILE"})),
    );
    leaves["match"]["filters"] = json!({"to": "GRAVEYARD"});
    let seeds: Vec<Value> = [
        held,
        replacing(
            "r",
            "DRAWN",
            you(),
            json!([{"op": "INSTEAD", "instructions": [gain(1), gain(2)]}]),
        ),
        replacing(
            "r",
            "ENTERS",
            creatures_there(),
            modify(json!({"counterKind": "charge",
            "counterCount": 1})),
        ),
        replacing(
            "r",
            "ENTERS",
            itself(),
            modify(json!({"counterKind": "charge",
            "counterCount": 1})),
        ),
        replacing("r", "ENTERS", itself(), modify(json!({"tapped": true}))),
        replacing(
            "r",
            "COUNTERS_PUT",
            anything(),
            modify(json!({"multiply": 2})),
        ),
        replacing(
            "r",
            "DAMAGE_DEALT",
            you(),
            json!([{"op": "PREVENT", "amount": lit(1)}]),
        ),
        leaves,
    ]
    .into_iter()
    .collect();
    sweep("Artifact", &seeds, 45);
}

#[test]
fn req_ing_008_costs_never_stall() {
    let pay = json!({"cost": "PAY_LIFE", "amount": lit(1)});
    let seeds: Vec<Value> = [
        pay.clone(),
        json!({"cost": "TAP_SOURCE"}),
        json!({"cost": "PAY_MANA", "mana": "{0}"}),
        json!({"cost": "SACRIFICE", "selector": creatures_there(), "count": lit(1)}),
        json!({"cost": "DISCARD", "selector": {"zones": ["HAND"]}, "count": lit(1)}),
        json!({"cost": "TAP_OBJECTS", "selector": creatures_there(), "count": lit(1)}),
        json!({"cost": "EXILE_FROM_ZONE", "zone": "HAND", "selector": {"zones": ["HAND"]},
            "count": lit(1)}),
        json!({"cost": "PUT_COUNTERS", "on": itself(), "kind": "charge", "amount": lit(1)}),
        json!({"cost": "RETURN_TO_HAND", "selector": creatures_there()}),
        json!({"cost": "REVEAL", "selector": hand_card()}),
        json!({"cost": "COMPOSITE", "costs": [pay, {"cost": "TAP_SOURCE"}]}),
    ]
    .into_iter()
    .map(|cost| {
        let mut a = activated("x", json!([cost]), json!([gain(1)]));
        a["activateOnlyIf"] = json!({"pred": "COMPARE", "cmp": "GE", "lhs": lit(1), "rhs": lit(1)});
        a
    })
    .collect();
    sweep_quietly("Artifact", &seeds, 1, 35);
}

#[test]
fn req_ing_008_statics_never_stall() {
    let fixed_here = |effects: Value| {
        let mut s = fixed("s", effects);
        s["functionsIn"] = json!(["BATTLEFIELD"]);
        s
    };
    let char = |layer: &str, m: Value| json!([{"type": "CHAR", "layer": layer, "affected": creatures_there(), "modification": m}]);
    let rule = |kind: &str, more: Value| json!([with(json!({"type": "RULE", "kind": kind}), more)]);
    let life = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
    let seeds: Vec<Value> = [
        anthem("s", lit(1)),
        fixed_here(char(
            "7b",
            json!({"op": "SET_BASE_PT", "power": 3, "toughness": 3}),
        )),
        fixed_here(char(
            "4",
            json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"]}),
        )),
        fixed_here(char("5", json!({"op": "SET_COLORS", "colors": ["B"]}))),
        fixed_here(rule(
            "COST_INCREASE",
            json!({"cost": [{"cost": "PAY_MANA", "mana": "{0}"}]}),
        )),
        fixed_here(rule("COST_REDUCTION", json!({"genericAmount": lit(1)}))),
        fixed_here(rule(
            "ADDITIONAL_COST_REQUIRE",
            json!({"keyword": "EXTRA", "optional": false, "cost": life}),
        )),
        fixed_here(rule(
            "PROHIBITION",
            json!({"action": "CAST", "players": foes()}),
        )),
        fixed_here(rule(
            "LIFE_RULE",
            json!({"action": "CANT_GAIN_LIFE", "players": foes()}),
        )),
        fixed_here(rule(
            "DRAW_RULE",
            json!({"action": "CANT_DRAW", "players": foes()}),
        )),
        fixed_here(rule(
            "ATTACK_RESTRICTION",
            json!({"attackers": creatures_there()}),
        )),
        fixed_here(rule("SKIP", json!({"players": foes(), "step": "DRAW"}))),
        fixed_here(rule("ADDITIONAL_LAND_PLAY", json!({}))),
    ]
    .into_iter()
    .collect();
    // As a land: the smoke test of a spell card finds more than that of a land.
    sweep_quietly("Artifact", &seeds, 2, 60);
    sweep_quietly("Land", &seeds, 1, 60);
}
