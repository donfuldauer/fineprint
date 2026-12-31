// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Event subjects that no event can match (REQ-ING-010, REQ-DSL-006, CR 603.2).
//!
//! An ability with such a subject would never trigger and nobody would be told, so registration
//! refuses the definition. What the events of a kind have as their subject is in
//! [`subject_shape`].
use crate::triggers::{PlayerSubject, subject_shape};
use fineprint_dsl::ability::{EventMatcher, EventSubject, KeywordInstanceAST};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const NO_OBJECT: &str = "the event has no object";

/// Why no event of its kind can match `subject`, if so. `captured` tells whether the delayed
/// trigger with this subject captures a variable (CR 603.7c).
fn unmatched(
    shape: (PlayerSubject, bool),
    subject: &EventSubject,
    captured: impl Fn(&str) -> bool,
) -> Option<&'static str> {
    use ReferenceAST as R;
    let (player, object) = shape;
    let named = player == PlayerSubject::Named;
    let reference = match subject {
        EventSubject::Players(_) => {
            return (player == PlayerSubject::Never).then_some("the event has no player");
        }
        EventSubject::Object(ObjectSelectorAST::Filter(_)) => {
            return (!object).then_some(NO_OBJECT);
        }
        EventSubject::Object(ObjectSelectorAST::Ref(r)) => r,
    };
    match reference {
        R::SelfRef | R::SourceLki | R::Equipped | R::GrantSource { .. } => {
            (!object).then_some(NO_OBJECT)
        }
        R::Controller
        | R::Owner
        | R::ActivePlayer
        | R::LeftOpponent
        | R::DesignatedPlayer { .. }
        | R::DefendingPlayer
        | R::EachOpponent => (!named).then_some("a player is not its subject"),
        R::OwnerOf { of }
        | R::ControllerOf { of }
        | R::DefendingPlayerOf { of }
        | R::AttackTargetOf { of } => match of.as_ref() {
            R::Target { .. } => Some("it names nothing before the ability triggers"),
            R::Bound { var } if !captured(var) => Some("the variable is not captured"),
            _ if matches!(reference, R::AttackTargetOf { .. }) => None,
            _ => (!named).then_some("a player is not its subject"),
        },
        R::ThatPlayer => Some("no player is named before the event"),
        R::Affected => Some("no effect applies to it"),
        // Nothing is targeted for an ability that has yet to trigger.
        R::Target { .. } => Some("it names nothing before the ability triggers"),
        // The matcher knows the links of the source (CR 607.1), and CHOSEN is the first object of
        // a link. The engine links objects only. Whether the card ever fills the link isn't judged.
        R::Chosen { .. } | R::Linked { .. } => (!object).then_some(NO_OBJECT),
        R::Bound { var } => (!captured(var)).then_some("the variable is not captured"),
        // The host of an attachment, and what an object remembers, can be an object or a player.
        R::Enchanted | R::AttachedTo | R::Remembered { .. } => None,
    }
}

/// The name of `subject` in a fault.
fn name(subject: &EventSubject) -> String {
    match subject {
        EventSubject::Players(group) => group.as_str().to_owned(),
        EventSubject::Object(ObjectSelectorAST::Filter(_)) => "of an object filter".to_owned(),
        EventSubject::Object(ObjectSelectorAST::Ref(r)) => serde_json::to_value(r)
            .ok()
            .and_then(|v| Some(v.get("ref")?.as_str()?.to_owned()))
            .unwrap_or_default(),
    }
}

/// Judges `trigger`, the JSON form of a trigger, if it has an event matcher.
fn check_trigger(trigger: &Map<String, Value>, captured: &Map<String, Value>) -> Option<String> {
    if trigger.get("mode")?.as_str()? != "EVENT" {
        return None;
    }
    let matcher: EventMatcher = serde_json::from_value(trigger.get("event")?.clone()).ok()?;
    if let Some(why) = super::past_events::filter_fault(&matcher) {
        return Some(why);
    }
    let subject = matcher.subject.as_ref()?;
    let shape = subject_shape(matcher.kind);
    let why = unmatched((shape.player, shape.object), subject, |var| {
        captured.contains_key(var)
    })?;
    Some(format!(
        "a trigger on {} with the subject {} can never trigger: {why}",
        matcher.kind.as_str(),
        name(subject)
    ))
}

/// The abilities that the keyword instance `keyword` stands for, in their JSON form.
fn expansion(keyword: &Map<String, Value>) -> Option<Vec<Value>> {
    let instance: KeywordInstanceAST =
        serde_json::from_value(Value::Object(keyword.clone())).ok()?;
    let expansion = super::combat::ALL_KEYWORDS.expand(&instance).ok()?;
    let abilities = expansion.abilities.iter();
    abilities.map(|a| serde_json::to_value(a).ok()).collect()
}

/// The first fault in `root` and everything nested in it. Granted abilities and inline tokens are
/// opaque JSON in a definition, so the whole check reads that form. It keeps its own stack, so
/// the depth of the input doesn't matter (R12).
fn first_fault(root: Value) -> Option<String> {
    let none = Map::new();
    let mut todo = vec![root];
    // Equal instances are expanded once, so nested keywords can't multiply the work.
    let mut expanded = BTreeSet::new();
    while let Some(value) = todo.pop() {
        let mut node = match value {
            Value::Object(node) => node,
            Value::Array(items) => {
                todo.extend(items.into_iter().rev());
                continue;
            }
            _ => continue,
        };
        let is = |key: &str, name: &str| node.get(key).is_some_and(|v| v == name);
        // The parameters of a native effect are data of that effect, not abilities.
        if is("op", "NATIVE_EFFECT") {
            continue;
        }
        let keyword = is("kind", "KEYWORD");
        let fault = if is("op", "CREATE_DELAYED_TRIGGER") {
            let trigger = node.remove("trigger");
            let others = node.remove("orTriggers");
            let captures = node.get("captures").and_then(Value::as_object);
            (trigger.iter())
                .chain(others.iter().filter_map(Value::as_array).flatten())
                .filter_map(Value::as_object)
                .find_map(|t| check_trigger(t, captures.unwrap_or(&none)))
        } else {
            check_trigger(&node, &none)
        };
        if fault.is_some() {
            return fault;
        }
        if keyword {
            // The id only names the instance: a macro gives each ability it generates another.
            let mut key = node.clone();
            key.remove("abilityId");
            if !expanded.insert(Value::Object(key).to_string()) {
                continue;
            }
            // The expansion holds every ability among the parameters that the engine uses.
            if let Some(abilities) = expansion(&node) {
                todo.extend(abilities.into_iter().rev());
                continue;
            }
        }
        todo.extend(node.into_iter().map(|(_, child)| child));
    }
    None
}

/// REQ-ING-010, REQ-DSL-006, CR 603.2. Refuses a definition with an event trigger whose subject no
/// event of its kind can match, on any face, in a granted ability, a delayed trigger or an inline
/// token, or in what a keyword stands for.
pub(crate) fn check_event_subjects(d: &CardDefinitionDSL) -> Result<(), String> {
    for ability in d.faces.iter().flat_map(|face| &face.abilities) {
        let json = serde_json::to_value(ability).map_err(|e| e.to_string())?;
        if let Some(fault) = first_fault(json) {
            return Err(format!("{}: {fault}", ability.base().ability_id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::environment::context;
    use super::super::host_tests::{with_choices, world};
    use super::super::*;
    use super::*;
    use crate::api::test_support::{P1, P2, config, deck_of, defs, scripted};
    use crate::api::{IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
    use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget};
    use crate::designations::DesignationHost as _;
    use crate::format::TimeoutPolicy;
    use crate::interp::{ChosenValue, EvalContext, Referent};
    use crate::keywords::{ParamKind, ParamSpec, action_macro, expand_action};
    use crate::memory::ChoiceValue;
    use crate::permanent::{AttachTarget, AttackState, AttackTarget};
    use crate::state::DesignationValue;
    use crate::triggers::{EventField, TriggerEvent};
    use crate::view::Viewer;
    use fineprint_base::ids::{ObjectId, PlayerId};
    use fineprint_dsl::ability::{AbilityAST, AbilityBase, EventKind, Trigger};
    use fineprint_dsl::effect::Instruction;
    use fineprint_dsl::mana::ManaCostDSL;
    use fineprint_dsl::vocab::RulesVocabulary;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const P3: PlayerId = PlayerId::new(3);
    /// The references that nothing supplies to an ability that has yet to trigger.
    const UNSUPPLIED: [&str; 3] = ["THAT_PLAYER", "TARGET", "BOUND"];

    fn reference(word: &str) -> Value {
        match word {
            "TARGET" => json!({"ref": word, "slot": 0}),
            "CHOSEN" | "REMEMBERED" => json!({"ref": word, "key": "k"}),
            "LINKED" => json!({"ref": word, "linkId": "k"}),
            "BOUND" => json!({"ref": word, "var": "$v"}),
            _ => json!({"ref": word}),
        }
    }

    fn event(kind: &str, subject: Value) -> Value {
        json!({"mode": "EVENT", "event": {"kind": kind, "subject": subject}})
    }

    fn gain() -> Value {
        json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}})
    }

    fn triggered(trigger: Value, effect: Value) -> Value {
        json!({"kind": "TRIGGERED", "abilityId": "watch", "trigger": trigger, "effect": [effect]})
    }

    fn delayed(trigger: Value, captures: Option<Value>) -> Value {
        let mut out = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
            "trigger": trigger, "effect": [gain()]});
        if let Some(captures) = captures {
            out["captures"] = captures;
        }
        out
    }

    fn check(ability: Value) -> Result<(), String> {
        let mut d = defs().remove(0);
        d.faces[0].abilities = vec![serde_json::from_value(ability).expect("ability")];
        check_event_subjects(&d)
    }

    fn accepts(kind: &str, subject: Value) -> bool {
        check(triggered(event(kind, subject), gain())).is_ok()
    }

    /// REQ-ING-010, REQ-DSL-006; CR 603.2: what a subject can name, on each group of kinds.
    #[test]
    fn req_ing_010_subjects_by_event_kind() {
        let players = [
            "CONTROLLER",
            "OWNER",
            "ACTIVE_PLAYER",
            "DEFENDING_PLAYER",
            "EACH_OPPONENT",
        ];
        let either = ["ENCHANTED", "ATTACHED_TO", "REMEMBERED"];
        let objects = ["SELF", "SOURCE_LKI", "EQUIPPED", "LINKED", "CHOSEN"];
        for &kind in EventKind::ALL {
            let shape = subject_shape(kind);
            let named = shape.player == PlayerSubject::Named;
            let id = kind.as_str();
            let ok = |name: &str| accepts(id, reference(name));
            assert!(players.iter().all(|r| ok(r) == named), "{id}");
            assert!(either.iter().all(|r| ok(r)), "{id}");
            assert!(objects.iter().all(|r| ok(r) == shape.object), "{id}");
            assert!(!UNSUPPLIED.iter().any(|r| ok(r)), "{id}");
            let filter = json!({"pred": "IS_CREATURE"});
            assert_eq!(accepts(id, filter), shape.object, "{id}");
            for group in ["ALL_PLAYERS", "TEAMMATES"] {
                let possible = shape.player != PlayerSubject::Never;
                assert_eq!(accepts(id, json!({"players": group})), possible, "{id}");
            }
            let bare = json!({"mode": "EVENT", "event": {"kind": id}});
            assert_eq!(check(triggered(bare, gain())), Ok(()), "{id}");
        }
        for id in ["LIFE_GAINED", "SCRY", "SURVEIL", "VENTURE", "WATERBEND"] {
            assert!(!accepts(id, reference("SELF")), "{id}");
        }
        assert!(accepts("LIFE_LOST", reference("SELF")));
        for id in ["ENTERS", "ZONE_CHANGE", "DAMAGE_DEALT"] {
            assert!(!accepts(id, reference("CONTROLLER")), "{id}");
        }
        assert!(accepts("ENTERS", json!({"players": "ALL_PLAYERS"})));
        assert!(!accepts("DAMAGE_DEALT", json!({"players": "ALL_PLAYERS"})));
    }

    /// REQ-ING-010: the fault names the ability, the event kind and the subject.
    #[test]
    fn req_ing_010_fault_names_kind_and_subject() {
        for (kind, subject, name) in [
            ("ENTERS", reference("CONTROLLER"), "CONTROLLER"),
            ("LIFE_LOST", reference("TARGET"), "TARGET"),
            ("LIFE_GAINED", json!({"pred": "IS_CREATURE"}), "filter"),
            ("TAPPED", json!({"players": "ALL_PLAYERS"}), "ALL_PLAYERS"),
        ] {
            let fault = check(triggered(event(kind, subject), gain())).unwrap_err();
            for part in ["watch", kind, name] {
                assert!(fault.contains(part), "{fault}");
            }
        }
    }

    /// REQ-ING-010, REQ-DSL-006; CR 603.7c: a variable counts only for the delayed trigger that
    /// captures it.
    #[test]
    fn req_ing_010_captured_variables() {
        for kind in ["LIFE_LOST", "DIES"] {
            let bound = || event(kind, reference("BOUND"));
            let captures = json!({"$v": {"ref": "SELF"}});
            let phase =
                json!({"mode": "PHASE_STEP", "step": "UPKEEP", "whose": {"ref": "CONTROLLER"}});
            let with = |instruction| check(triggered(phase.clone(), instruction));
            assert_eq!(with(delayed(bound(), Some(captures.clone()))), Ok(()));
            assert!(with(delayed(bound(), Some(json!({"$w": {"ref": "SELF"}})))).is_err());
            let mut outer = delayed(phase.clone(), Some(captures));
            outer["effect"] = json!([delayed(bound(), None)]);
            assert!(with(outer).is_err());
            let mut own = bound();
            own["event"]["bind"] = json!({"player": "$v"});
            assert!(check(triggered(own, gain())).is_err());
        }
    }

    /// Every place of a definition that can hold an ability `a`, or an instruction that has it.
    fn places(a: &Value) -> Vec<Value> {
        let grant = json!([{"type": "CHAR", "layer": "6",
            "affected": {"ref": "SELF"}, "modification": {"op": "ADD_ABILITY", "ability": a}}]);
        let apply = json!({"op": "CREATE_CONTINUOUS_EFFECT", "effects": grant,
            "duration": {"kind": "UNTIL_END_OF_TURN"}});
        let token = json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
            "inline": {"cardTypes": ["Artifact"], "abilities": [a]}});
        let phase = json!({"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}});
        let mut later = delayed(phase.clone(), None);
        later["effect"] = json!([token]);
        let solved = json!({"kind": "KEYWORD", "abilityId": "case", "keyword": "SOLVED",
            "params": {"ability": a}});
        let keyword = json!([{"type": "CHAR", "layer": "6", "affected": {"ref": "SELF"},
            "modification": {"op": "ADD_KEYWORD", "keyword": "SOLVED", "params": {"ability": a}}}]);
        vec![
            a.clone(),
            json!({"kind": "STATIC", "abilityId": "s", "effects": grant}),
            json!({"kind": "STATIC", "abilityId": "s", "effects": keyword}),
            triggered(phase.clone(), apply.clone()),
            triggered(phase.clone(), token),
            triggered(phase.clone(), later),
            triggered(
                phase,
                json!({"op": "IF", "cond": {"pred": "TAPPED"}, "then": [gain()], "else": [apply]}),
            ),
            solved,
        ]
    }

    /// REQ-ING-010, REQ-DSL-006: the check reaches every place that holds a matcher, on any face.
    #[test]
    fn req_ing_010_nested_matchers() {
        let bad = triggered(event("ENTERS", reference("CONTROLLER")), gain());
        let good = triggered(event("LIFE_LOST", reference("CONTROLLER")), gain());
        for (n, (bad, good)) in places(&bad).into_iter().zip(places(&good)).enumerate() {
            let fault = check(bad.clone()).expect_err(&format!("place {n}"));
            assert!(fault.contains("ENTERS"), "{n}: {fault}");
            assert_eq!(check(good), Ok(()), "place {n}");
            // Inside another granted ability, too.
            for (m, outer) in places(&bad).into_iter().enumerate() {
                assert!(check(outer).is_err(), "place {n} in {m}");
            }
        }
        let trigger = event("ENTERS", reference("CONTROLLER"));
        let phase = json!({"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}});
        assert!(check(triggered(phase, delayed(trigger, None))).is_err());
        let mut d = defs().remove(0);
        d.faces.push(d.faces[0].clone());
        d.faces[1].abilities = vec![serde_json::from_value(bad).expect("ability")];
        assert!(check_event_subjects(&d).is_err());
    }

    /// REQ-ING-010: a parameter of a native effect is data, whatever it looks like.
    #[test]
    fn req_ing_010_native_parameters_are_no_matchers() {
        let native = json!({"op": "NATIVE_EFFECT", "id": "native.test.data", "version": 1,
            "params": {"shape": event("ENTERS", reference("CONTROLLER"))}});
        assert_eq!(first_fault(native), None);
    }

    /// REQ-ING-010 (R12): neither the depth of the input nor keywords nested in keywords matter.
    #[test]
    fn req_ing_010_deeply_nested_input() {
        let mut deep = event("ENTERS", reference("CONTROLLER"));
        for n in 0..200_000 {
            deep = if n % 2 == 0 {
                Value::Array(vec![deep])
            } else {
                Value::Object(Map::from_iter([("x".to_owned(), deep)]))
            };
        }
        assert!(first_fault(deep).is_some());
        let mut nested = triggered(event("ENTERS", reference("CONTROLLER")), gain());
        for n in 0..30 {
            nested = json!({"kind": "KEYWORD", "abilityId": format!("k{n}"), "keyword": "SOLVED",
                "params": {"ability": nested}});
        }
        assert!(first_fault(nested).is_some());
    }

    /// REQ-ING-010 (R12): bounded random JSON of words that the check knows never panics.
    #[test]
    fn req_ing_010_random_input() {
        let words = [
            "op",
            "kind",
            "mode",
            "event",
            "trigger",
            "subject",
            "ref",
            "captures",
            "keyword",
            "params",
            "abilityId",
            "KEYWORD",
            "SOLVED",
            "EVENT",
            "ENTERS",
            "LIFE_LOST",
            "CONTROLLER",
            "BOUND",
            "var",
            "$v",
            "CREATE_DELAYED_TRIGGER",
            "NATIVE_EFFECT",
            "players",
            "ALL_PLAYERS",
            "ability",
        ];
        let mut seed = 0x0407_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % n as u64).expect("small")
        };
        let mut pool = vec![Value::Null];
        for _ in 0..20_000 {
            let value = match next(4) {
                0 => Value::Array(
                    (0..next(3))
                        .map(|_| pool[next(pool.len())].clone())
                        .collect(),
                ),
                1 => Value::String(words[next(words.len())].into()),
                _ => (0..next(5))
                    .map(|_| (words[next(words.len())], pool[next(pool.len())].clone()))
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect::<Map<_, _>>()
                    .into(),
            };
            first_fault(value.clone());
            if value.to_string().len() < 2_000 {
                let at = next(64);
                if at < pool.len() {
                    pool[at] = value;
                } else {
                    pool.push(value);
                }
            }
        }
    }

    /// Values of the parameter `p` that a macro could accept.
    fn values(p: &ParamSpec) -> Vec<Value> {
        let cost = json!({"cost": "PAY_MANA", "mana": "{1}"});
        let refs = |names: &[&str]| names.iter().map(|n| reference(n)).collect::<Vec<_>>();
        match p.kind {
            ParamKind::Cost => vec![cost],
            ParamKind::CostList => vec![json!([cost])],
            ParamKind::Quality => vec![json!({"pred": "IS_CREATURE"}), json!("FOOD")],
            ParamKind::QualityList => {
                vec![json!([{"pred": "IS_CREATURE"}]), json!(["Island"])]
            }
            ParamKind::Selector => {
                let mut all = refs(&["SELF", "TARGET", "BOUND", "REMEMBERED"]);
                all.push(json!({"pred": "IS_CREATURE"}));
                all
            }
            ParamKind::Flag => vec![json!(true)],
            ParamKind::Count => vec![json!(1)],
            ParamKind::Value => vec![json!({"LITERAL":1})],
            ParamKind::ActivationPrice => vec![json!({"op":"REDUCE","amount":{"LITERAL":1}})],
            ParamKind::Player => {
                let mut all = refs(&["CONTROLLER", "TARGET", "THAT_PLAYER", "EACH_OPPONENT"]);
                all.push(json!({"players": "ALL_PLAYERS"}));
                all
            }
            ParamKind::Name => ["x", "LIFE", "POWER"].map(|v| json!(v)).to_vec(),
            ParamKind::Duration => vec![json!({"kind": "UNTIL_END_OF_TURN"})],
            ParamKind::Instructions => vec![
                json!([gain()]),
                json!({"kind": "ACTIVATED", "abilityId": "inner",
                    "cost": [{"cost": "TAP_SOURCE"}], "effect": [gain()]}),
            ],
        }
    }

    /// Instances of the macro `id`: the required parameters with each combination of values, alone
    /// and with each value of one optional parameter.
    fn instances(id: &str, params: &[ParamSpec]) -> Vec<KeywordInstanceAST> {
        let mut required: Vec<Map<String, Value>> = vec![Map::new()];
        for p in params.iter().filter(|p| p.required) {
            required = required
                .into_iter()
                .flat_map(|base| {
                    values(p).into_iter().map(move |v| {
                        let mut all = base.clone();
                        all.insert(p.name.to_owned(), v);
                        all
                    })
                })
                .collect();
        }
        let optional = params.iter().filter(|p| !p.required);
        let mut all = required.clone();
        for p in optional {
            for v in values(p) {
                all.extend(required.iter().map(|base| {
                    let mut more = base.clone();
                    more.insert(p.name.to_owned(), v.clone());
                    more
                }));
            }
        }
        all.into_iter()
            .map(|params| {
                serde_json::from_value(json!({"kind": "KEYWORD", "abilityId": "k",
                    "keyword": id, "params": params}))
                .expect("instance")
            })
            .collect()
    }

    /// REQ-ING-010, REQ-DSL-014: no keyword ability, keyword action or predefined token
    /// (CR 111.10) states a trigger that the check refuses.
    #[test]
    fn req_ing_010_macros_and_predefined_tokens_pass() {
        let mut untested: Vec<&str> = Vec::new();
        for m in super::super::combat::ALL_KEYWORDS.iter() {
            let mut expanded = 0;
            for k in instances(m.id, m.params) {
                expanded += usize::from(super::super::combat::ALL_KEYWORDS.expand(&k).is_ok());
                let json = serde_json::to_value(AbilityAST::Keyword(k)).expect("json");
                assert_eq!(first_fault(json.clone()), None, "{json}");
            }
            if expanded == 0 {
                untested.push(m.id);
            }
        }
        for id in crate::keywords::ACTION_MACRO_IDS {
            let m = action_macro(id).expect("macro");
            let mut expanded = 0;
            for k in instances(id, m.params) {
                if let Ok(effect) = expand_action(&k) {
                    expanded += 1;
                    let json = serde_json::to_value(&effect).expect("json");
                    assert_eq!(first_fault(json), None, "{k:?}");
                }
            }
            if expanded == 0 {
                untested.push(id);
            }
        }
        assert_eq!(untested, Vec::<&str>::new());
        let tokens: Value = serde_json::from_str(include_str!(
            "../../../../fineprint-dsl/data/token_abilities.json"
        ))
        .expect("token abilities");
        assert_eq!(
            tokens.as_object().map(Map::len),
            Some(
                RulesVocabulary::bundled()
                    .expect("words")
                    .predefined_tokens
                    .len()
            )
        );
        assert_eq!(first_fault(tokens), None);
    }

    /// Three players; `w`'s permanent, of P1, has one ability on LIFE_LOST with this subject.
    fn watching(subject: Value, batch: &str) -> (World, ObjectId) {
        let (mut w, id) = world(0, 0);
        w.game.add_player(20).expect("player");
        let mut trigger = event("LIFE_LOST", subject);
        trigger["event"]["batch"] = json!(batch);
        let card = w.zones.object(id).expect("source").card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0]
            .abilities = vec![serde_json::from_value(triggered(trigger, gain())).expect("ability")];
        (w, id)
    }

    fn loss(p: PlayerId) -> TriggerEvent {
        TriggerEvent::new(vec![EventKind::LifeLost]).with_player(p)
    }

    /// The players whose loss of life triggers the ability.
    fn heard(w: &World) -> Vec<u64> {
        [P1, P2, P3]
            .into_iter()
            .filter(|&p| {
                let mut w = w.clone();
                w.detect_events(&[loss(p)]).expect("detect");
                w.play.waiting.len() == 1
            })
            .map(PlayerId::get)
            .collect()
    }

    /// REQ-EVENT-002, REQ-DSL-006; CR 603.2, 109.5, 102.2, 303.4b: the live host reads each
    /// reference from the state.
    #[test]
    fn req_event_002_live_player_references() {
        for (word, want) in [
            ("CONTROLLER", vec![2]),
            ("OWNER", vec![1]),
            ("EACH_OPPONENT", vec![1, 3]),
            ("ACTIVE_PLAYER", vec![3]),
            ("DEFENDING_PLAYER", vec![1]),
            ("ENCHANTED", vec![3]),
            ("ATTACHED_TO", vec![3]),
            ("REMEMBERED", vec![2]),
            ("SELF", vec![]),
            ("THAT_PLAYER", vec![]),
            ("TARGET", vec![]),
            ("CHOSEN", vec![]),
            ("LINKED", vec![]),
            ("BOUND", vec![]),
        ] {
            let (mut w, id) = watching(reference(word), "EACH");
            if !matches!(word, "CONTROLLER" | "OWNER" | "EACH_OPPONENT") {
                assert_eq!(heard(&w), Vec::<u64>::new(), "{word} names nobody yet");
            }
            w.permanents.set_controller(id, P2, 1).expect("control");
            w.game.set_active_player(Some(P3)).expect("active");
            w.permanents
                .set_attack(id, AttackState::Attacking(Some(AttackTarget::Player(P1))))
                .expect("attack");
            w.permanents
                .attach(id, AttachTarget::Player(P3))
                .expect("attach");
            w.memories
                .get_mut_or_default(id)
                .set_choice("k", ChoiceValue::Player(P2));
            assert_eq!(heard(&w), want, "{word}");
        }
    }

    /// REQ-EVENT-002; CR 603.2c: once for each opponent who loses life at the same time, or once
    /// for one or more of them.
    #[test]
    fn req_event_002_each_opponent_triggers_per_opponent() {
        for (batch, want) in [("EACH", 2), ("ONE_OR_MORE", 1)] {
            let (mut w, _) = watching(reference("EACH_OPPONENT"), batch);
            w.detect_events(&[loss(P1), loss(P2), loss(P3)])
                .expect("detect");
            assert_eq!(w.play.waiting.len(), want, "{batch}");
        }
    }

    /// REQ-EVENT-002, REQ-DSL-006; CR 603.7c: a delayed trigger whose stored bindings hold a
    /// player matches that player.
    #[test]
    fn req_event_002_delayed_trigger_bound_to_a_player() {
        let (mut w, id) = watching(reference("SELF"), "EACH");
        let trigger: Trigger =
            serde_json::from_value(event("LIFE_LOST", reference("BOUND"))).expect("trigger");
        let ability = fineprint_dsl::ability::TriggeredAbilityAST {
            base: AbilityBase::new("later"),
            trigger,
            intervening_if: None,
            optional: None,
            limit: None,
            targets: None,
            modes: None,
            effect: vec![serde_json::from_value(gain()).expect("effect")],
        };
        let stored = BTreeMap::from([("$v".to_owned(), EventField::Player(P2))]);
        w.play
            .hooks
            .flow
            .delayed
            .register(id, P1, ability, stored, true);
        assert_eq!(heard(&w), [2]);
        assert_eq!(
            w.zones.object(id).expect("source").zone.kind(),
            ZoneKind::Battlefield
        );
    }

    /// A context of P1's source `id` that supplies `referent` to every reference.
    fn supplied(id: ObjectId, referent: Referent) -> EvalContext {
        let mut ctx = context(P1, id);
        ctx.targets = vec![Some(referent)];
        ctx.linked.insert("k".into(), vec![referent]);
        ctx.bindings.insert("$v".into(), vec![referent]);
        if let Referent::Object(o) = referent {
            ctx.chosen.insert("k".into(), ChosenValue::Object(o));
        }
        ctx
    }

    /// REQ-ING-010, REQ-EVENT-002; CR 603.2, 603.7c, 607.1: on every event kind, no ability in play
    /// and no delayed trigger hears an object through a reference that nothing supplies, although
    /// the source has linked that object and the creating effect targeted, chose and bound it. The
    /// link itself is heard on exactly the kinds that accept it.
    #[test]
    fn req_event_002_unsupplied_references_match_no_object() {
        let hears = |kind: EventKind, word: &str, later: bool| {
            let (mut w, id) = watching(reference("THAT_PLAYER"), "EACH");
            let trigger = event(kind.as_str(), reference(word));
            if !later {
                let card = w.zones.object(id).expect("source").card;
                let ability = serde_json::from_value(triggered(trigger.clone(), gain()));
                Arc::make_mut(&mut w.defs)
                    .get_mut(&card)
                    .expect("definition")
                    .faces[0]
                    .abilities = vec![ability.expect("ability")];
            }
            with_choices(w, move |w, c| {
                let ctx = supplied(id, Referent::Object(id));
                let link = json!({"op": "REMEMBER", "into": "LINKED", "key": "k",
                    "objects": {"ref": "SELF"}});
                w.instruction(c, &ctx, &decode(link)).expect("link");
                if later {
                    let create = decode(delayed(trigger.clone(), None));
                    w.instruction(c, &ctx, &create).expect("delayed");
                }
                let before = w.play.waiting.len();
                let mut happened = TriggerEvent::new(vec![kind]).with_player(P1);
                if subject_shape(kind).object {
                    happened = happened.with_object(Some(id), Some(id));
                }
                w.detect_events(&[happened]).expect("detect");
                w.play.waiting.len() > before
            })
        };
        for &kind in EventKind::ALL {
            for later in [false, true] {
                for word in ["SELF", "LINKED", "CHOSEN"] {
                    let accepted = accepts(kind.as_str(), reference(word));
                    assert_eq!(
                        hears(kind, word, later),
                        accepted,
                        "{kind:?} {word} {later}"
                    );
                }
                if subject_shape(kind).object {
                    assert!(hears(kind, "REMEMBERED", later), "{kind:?} {later}");
                }
                for word in UNSUPPLIED {
                    assert!(!hears(kind, word, later), "{kind:?} {word} {later}");
                }
            }
        }
    }

    fn decode(instruction: Value) -> Instruction {
        serde_json::from_value(instruction).expect("instruction")
    }

    /// REQ-EVENT-002, REQ-DSL-006; CR 603.7c, 102.2, 119.3, 120.3a: a delayed trigger keeps the
    /// players that a capture names, and each of them is the variable's.
    #[test]
    fn req_event_002_delayed_trigger_captures_players() {
        let bound = || event("LIFE_LOST", reference("BOUND"));
        for (word, target, want) in [
            ("CONTROLLER", P1, vec![1]),
            ("TARGET", P1, vec![1]),
            ("TARGET", P2, vec![2]),
            ("TARGET", P3, vec![3]),
            ("BOUND", P3, vec![3]),
            ("EACH_OPPONENT", P1, vec![2, 3]),
            ("SELF", P1, vec![]),
        ] {
            let (w, id) = watching(reference("THAT_PLAYER"), "EACH");
            let got = with_choices(w, move |w, c| {
                let ctx = supplied(id, Referent::Player(target));
                let create = delayed(bound(), Some(json!({"$v": reference(word)})));
                w.instruction(c, &ctx, &decode(create)).expect("delayed");
                // CR 603.7c. Who the variable names doesn't change with the controller.
                w.permanents.set_controller(id, P3, 1).expect("control");
                heard(w)
            });
            assert_eq!(got, want, "{word} {target:?}");
        }
    }

    /// A match in which P1's permanent, as it enters, captures `captured`, waits for an answer and
    /// then takes 2 life from the target player with `hit`. The delayed trigger gains 1 life.
    fn enter(captured: Value, hit: Value, target: PlayerId) -> (RulesEngine, MatchSessionId) {
        let mut d = defs().remove(0);
        d.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
        let later = delayed(
            event("LIFE_LOST", reference("BOUND")),
            Some(json!({"$v": captured})),
        );
        let mut ability = triggered(event("ENTERS", reference("SELF")), later.clone());
        ability["targets"] =
            json!([{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_PLAYER"}}]);
        ability["effect"] = json!([later,
            {"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [hit]}]);
        d.faces[0].abilities = vec![serde_json::from_value(ability).expect("ability")];
        let mut config = config(TimeoutPolicy::AutoPass);
        config.starting_player = Some(P1);
        config.decks[0] = deck_of(&d.card_def_id, 5);
        let mut e = RulesEngine::new();
        let report = e.register_card_definitions(vec![d.seal().expect("seal"), defs().remove(1)]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let m = e.create_match(config, 17).expect("match");
        let mut cast = false;
        for _ in 0..60 {
            let request = e.get_pending_choice(m).expect("session").expect("request");
            let response = match &request.payload {
                ChoicePayload::ChooseOptionalTrigger { .. } => return (e, m),
                ChoicePayload::ChooseTargets { .. } => Some(ChoiceResponse::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Player(target)]],
                }),
                ChoicePayload::PriorityAction { actions, .. } if !cast => actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                    .cloned(),
                _ => None,
            };
            cast |= matches!(response, Some(ChoiceResponse::InitiateCast { .. }));
            answer(&mut e, m, response);
        }
        panic!("no answer was asked for");
    }

    /// Gives `response`, or the scripted one, to the pending request.
    fn answer(e: &mut RulesEngine, m: MatchSessionId, response: Option<ChoiceResponse>) {
        let (chooser, scripted) = scripted(e, m).expect("request");
        let request = e.get_pending_choice(m).expect("session").expect("request");
        let action = response.map_or(scripted, |response| PlayerAction::Respond {
            request_id: request.request_id,
            response,
        });
        e.submit_action(m, chooser, action).expect("answer");
    }

    /// REQ-EVENT-002, REQ-DSL-006, REQ-API-002; CR 603.7c, 119.3, 120.3a: in a live match the
    /// delayed trigger hears its captured player lose life, by an effect or by damage, also after
    /// the match was saved and restored; and no view tells what was captured.
    #[test]
    fn req_event_002_captured_player_in_a_live_match() {
        let lose = json!({"op": "LOSE_LIFE", "player": reference("TARGET"),
            "amount": {"LITERAL": 2}});
        let damage = json!({"op": "DEAL_DAMAGE", "source": {"ref": "SELF"},
            "recipients": reference("TARGET"), "amount": {"LITERAL": 2}});
        for hit in [lose, damage] {
            for (word, target, want) in [
                ("CONTROLLER", P1, [19, 20]),
                ("CONTROLLER", P2, [20, 18]),
                ("TARGET", P1, [19, 20]),
                ("TARGET", P2, [21, 18]),
                ("EACH_OPPONENT", P2, [21, 18]),
                ("EACH_OPPONENT", P1, [18, 20]),
            ] {
                let (mut e, m) = enter(reference(word), hit.clone(), target);
                let saved = e.serialize_state(m).expect("save");
                let mut fresh = RulesEngine::new();
                let restored = fresh.deserialize_state(&saved).expect("restore");
                assert_eq!(fresh.serialize_state(restored).expect("save"), saved);
                for (e, m) in [(&mut e, m), (&mut fresh, restored)] {
                    for p in [P1, P2] {
                        let view = e.get_player_view(m, Viewer::Player(p)).expect("view");
                        let json = serde_json::to_string(&view).expect("json");
                        assert!(!json.contains("$v"), "{json}");
                    }
                    answer(e, m, Some(ChoiceResponse::Yes));
                    for _ in 0..6 {
                        answer(e, m, None);
                    }
                    let view = e.get_player_view(m, Viewer::Player(P1)).expect("view");
                    let life = [view.players[0].life, view.players[1].life];
                    assert_eq!(life, want, "{word} {target:?} {hit}");
                }
            }
        }
    }

    /// Gives the card `id` these abilities.
    fn set_abilities(w: &mut World, id: ObjectId, abilities: Value) {
        let card = w.zones.object(id).expect("object").card;
        let defs = Arc::make_mut(&mut w.defs);
        defs.get_mut(&card).expect("definition").faces[0].abilities =
            serde_json::from_value(abilities).expect("abilities");
    }

    /// Another permanent of P1, without abilities.
    fn permanent(w: &mut World) -> ObjectId {
        let card = w.game.issue_card_id().expect("card");
        let mut def = defs().remove(0);
        def.faces[0].abilities.clear();
        Arc::make_mut(&mut w.defs).insert(card, def);
        let to = crate::zones::MoveRequest::new(ZoneKind::Battlefield);
        let id = w
            .zones
            .create_object(&mut w.ids, card, P1, to)
            .expect("object");
        w.permanents.enter(id, P1, 1).expect("enters");
        id
    }

    /// REQ-EVENT-002, REQ-ING-010; CR 603.2, 607.1, 603.10a: a subject that names a link of the
    /// source hears what happens to the linked object, and to no other, also on a kind with a
    /// subject player.
    #[test]
    fn req_event_002_linked_objects_are_heard() {
        let target = || reference("TARGET");
        let events = [
            (
                "TAPPED",
                json!({"op": "TAP_OR_UNTAP", "objects": target(), "action": "TAP"}),
            ),
            ("DIES", json!({"op": "DESTROY", "objects": target()})),
            (
                "COUNTERS_PUT",
                json!({"op": "PUT_COUNTERS", "objects": target(), "kind": "charge",
                    "count": {"LITERAL": 1}}),
            ),
            (
                "LIFE_LOST",
                json!({"op": "DEAL_DAMAGE", "source": target(),
                    "recipients": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}),
            ),
        ];
        for (kind, instruction) in events {
            for word in ["LINKED", "CHOSEN", "REMEMBERED"] {
                let ability = triggered(event(kind, reference(word)), gain());
                assert_eq!(check(ability.clone()), Ok(()), "{kind} {word}");
                for (linked, want) in [(true, 1), (false, 0)] {
                    let (mut w, id) = world(0, 0);
                    set_abilities(&mut w, id, json!([ability]));
                    let (one, two) = (permanent(&mut w), permanent(&mut w));
                    let instruction = decode(instruction.clone());
                    let heard = with_choices(w, move |w, c| {
                        let link = json!({"op": "REMEMBER", "into": "LINKED", "key": "k",
                            "objects": reference("TARGET")});
                        w.instruction(c, &supplied(id, Referent::Object(one)), &decode(link))
                            .expect("link");
                        let object = if linked { one } else { two };
                        w.instruction(c, &supplied(id, Referent::Object(object)), &instruction)
                            .expect("event");
                        w.play.waiting.len()
                    });
                    assert_eq!(heard, want, "{kind} {word} {linked}");
                }
            }
        }
    }

    /// REQ-EVENT-002, REQ-ING-010; CR 603.2, 702.95b: a creature hears its partner through
    /// LINKED PAIRED, as long as they are paired.
    #[test]
    fn req_event_002_partner_of_a_pair_is_heard() {
        let partner = json!({"ref": "LINKED", "linkId": "PAIRED"});
        let ability = triggered(event("TAPPED", partner), gain());
        assert_eq!(check(ability.clone()), Ok(()));
        for (paired, want) in [(true, 1), (false, 0)] {
            let (mut w, _) = world(0, 0);
            let (one, two) = (permanent(&mut w), permanent(&mut w));
            set_abilities(&mut w, one, json!([ability]));
            if paired {
                for (id, other) in [(one, two), (two, one)] {
                    let link = format!("{}:{}", P1.get(), other.get());
                    w.set_object_designation(
                        id,
                        super::super::designation::PAIRED,
                        Some(DesignationValue::Text(link)),
                    );
                }
                assert_eq!(w.paired_with(one), Some(two));
            }
            let heard = with_choices(w, move |w, c| {
                let tap = json!({"op": "TAP_OR_UNTAP", "objects": reference("TARGET"),
                    "action": "TAP"});
                w.instruction(c, &supplied(one, Referent::Object(two)), &decode(tap))
                    .expect("tap");
                w.play.waiting.len()
            });
            assert_eq!(heard, want, "{paired}");
        }
    }

    /// REQ-EVENT-002, REQ-ING-010; CR 603.2, 119.9: REMEMBERED names a player whom an effect of
    /// the source stored, here a voter, also on a kind without an object.
    #[test]
    fn req_event_002_remembered_player_is_heard() {
        for kind in ["LIFE_GAINED", "LIFE_LOST"] {
            let voter = json!({"ref": "REMEMBERED", "key": "v.1.voter"});
            let ability = triggered(event(kind, voter), gain());
            assert_eq!(check(ability.clone()), Ok(()));
            let (mut w, id) = world(0, 0);
            set_abilities(&mut w, id, json!([ability]));
            let heard = with_choices(w, move |w, c| {
                let vote = json!({"op": "VOTE", "voters": {"players": "ALL_PLAYERS"},
                    "choice": {"chooser": {"ref": "CONTROLLER"}, "kind": "YES_NO"},
                    "store": "v"});
                let ctx = supplied(id, Referent::Object(id));
                w.instruction(&mut ChoiceContext::auto_default(), &ctx, &decode(vote))
                    .expect("vote");
                let op = if kind == "LIFE_LOST" {
                    "LOSE_LIFE"
                } else {
                    "GAIN_LIFE"
                };
                [P1, P2].map(|p| {
                    let before = w.play.waiting.len();
                    let change = json!({"op": op, "player": reference("TARGET"),
                        "amount": {"LITERAL": 1}});
                    w.instruction(c, &supplied(id, Referent::Player(p)), &decode(change))
                        .expect("life");
                    w.play.waiting.len() - before
                })
            });
            // P1 votes first, P2 second.
            assert_eq!(heard, [0, 1], "{kind}");
        }
    }

    /// REQ-TRG-001, REQ-EVENT-002, REQ-ING-010; CR 702.29c, 702.29d, 109.5, 102.2: P1 cycles a
    /// card. Its own ability hears that, and so does the ability of a permanent whose subject
    /// names P1: "you" if P1 controls it, "an opponent" if P2 does.
    #[test]
    fn req_trg_001_cycled_names_the_player_who_cycled() {
        let words = [
            "CONTROLLER",
            "EACH_OPPONENT",
            "OWNER",
            "ACTIVE_PLAYER",
            "SELF",
        ];
        let on = |word: &str| {
            let mut a = triggered(event("CYCLED", reference(word)), gain());
            a["abilityId"] = json!(word);
            a
        };
        for word in words {
            assert_eq!(check(on(word)), Ok(()), "{word}");
        }
        for (controller, want) in [
            (P1, ["ACTIVE_PLAYER", "CONTROLLER", "OWNER", "own"]),
            (P2, ["ACTIVE_PLAYER", "EACH_OPPONENT", "OWNER", "own"]),
        ] {
            let (mut w, watcher) = world(2, 1);
            let hand = w.zones.contents(ZoneId::Hand(P1))[0];
            set_abilities(&mut w, watcher, Value::Array(words.map(on).to_vec()));
            let mut own = on("SELF");
            own["abilityId"] = json!("own");
            let cycling = json!({"kind": "KEYWORD", "abilityId": "c", "keyword": "CYCLING",
                "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
            set_abilities(&mut w, hand, json!([cycling, own]));
            w.game
                .stamp_object(watcher, crate::layers::StampReason::EntersZone)
                .expect("stamp");
            w.permanents
                .set_controller(watcher, controller, 1)
                .expect("control");
            w.game.set_active_player(Some(P1)).expect("player");
            w.game.set_turn_number(1);
            w.begin_turn(P1).expect("turn");
            w.begin_phase(Phase::PrecombatMain).expect("phase");
            w.play.rules = w.live_rules().expect("rules");
            let cycle = ChoiceResponse::Activate {
                object: hand,
                ability_id: "c.k0".into(),
            };
            let mut c = ChoiceContext::auto_default();
            w.take_action(P1, &cycle, &mut c).expect("cycled");
            let mut heard: Vec<_> = w
                .play
                .waiting
                .iter()
                .map(|(t, _)| t.ability_id.as_str())
                .collect();
            heard.sort_unstable();
            assert_eq!(heard, want, "{controller:?}");
        }
    }
}
