// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Malformed `ADD_KEYWORD` names: a definition holding one is reported at registration and
//! refused as an override, and no registered definition or sandbox injection leaves a match
//! that cannot be saved (REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-API-002,
//! REQ-API-005, REQ-DSL-010; issue #429). Black-box: public engine API and DSL JSON only;
//! synthetic cards.

#[path = "spec_api_hand_support.rs"]
mod hand;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::api::artifact::CompiledDatabase;
use fineprint_core::api::{CardDatabaseArtifact, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::{PolicyAction, RULES_BASELINE};
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior, SupportStatus};
use hand::support::*;
use hand::{P1, card};
use serde_json::{Value, json};

const SUBJECT: &str = "test.subject";
/// Hyphenated, leading digit, lower case, empty, non-ASCII.
const BAD: [&str; 5] = ["double-strike", "1st", "flying", "", "v\u{f6}l"];
/// Well-formed controls: two known keywords and one no keyword has.
const GOOD: [&str; 3] = ["FLYING", "FIRST_STRIKE", "X_UNKNOWN"];

// ---------------------------------------------------------------------------------------------
// DSL. A "shape" places one layer 6 modification somewhere in an ability.

type Shape = fn(Value) -> Value;

fn add(name: &str) -> Value {
    json!({"op": "ADD_KEYWORD", "keyword": name})
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn node(affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": "6", "affected": affected, "modification": modification})
}
fn effect_on(affected: Value, modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [node(affected, modification)]})
}
fn effect(m: Value) -> Value {
    effect_on(json!({"ref": "SELF"}), m)
}
fn gain() -> Value {
    json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}})
}
fn spell_of(instruction: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": "probe_spell", "effect": [instruction]})
}
fn activated_of(instruction: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "probe_act",
        "cost": [{"cost": "PAY_MANA", "mana": "{0}"}], "effect": [instruction]})
}
fn triggered_of(instruction: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": "probe_trig", "effect": [instruction],
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}}})
}
fn static_of(modification: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "probe_static",
        "effects": [node(creatures(), modification)]})
}
fn spell(m: Value) -> Value {
    spell_of(effect(m))
}
fn activated(m: Value) -> Value {
    activated_of(effect(m))
}
fn triggered(m: Value) -> Value {
    triggered_of(effect(m))
}
fn replacement(m: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "probe_repl",
        "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
            "filters": {"to": "GRAVEYARD"}},
        "replaceWith": [{"op": "INSTEAD", "instructions": [effect(m)]}]})
}
fn may(m: Value) -> Value {
    spell_of(json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [effect(m)]}))
}
fn cond() -> Value {
    json!({"pred": "COMPARE", "cmp": "LT", "lhs": {"LITERAL": 0}, "rhs": {"LITERAL": 1}})
}
fn if_then(m: Value) -> Value {
    activated_of(json!({"op": "IF", "cond": cond(), "then": [effect(m)]}))
}
fn if_else(m: Value) -> Value {
    triggered_of(json!({"op": "IF", "cond": cond(), "then": [gain()], "else": [effect(m)]}))
}
fn modes(m: Value) -> Value {
    json!([{"id": "m1", "effect": [gain()]}, {"id": "m2", "effect": [effect(m)]}])
}
fn choose_mode(m: Value) -> Value {
    spell_of(
        json!({"op": "CHOOSE_MODE", "chooser": {"ref": "CONTROLLER"}, "min": 1, "max": 1,
        "modes": modes(m)}),
    )
}
fn modal(m: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": "probe_spell", "effect": [],
        "modes": {"min": 1, "max": 1, "modes": modes(m)}})
}
fn delayed(m: Value) -> Value {
    activated_of(json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}},
        "effect": [effect(m)]}))
}
fn reflexive(m: Value) -> Value {
    activated_of(json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain()],
        "effect": [effect(m)]}))
}
fn grant(modification: Value) -> Value {
    static_of(modification)
}
fn granted_activated(m: Value) -> Value {
    grant(json!({"op": "ADD_ABILITY", "ability": activated(m)}))
}
fn granted_triggered(m: Value) -> Value {
    grant(json!({"op": "ADD_ABILITY", "ability": triggered(m)}))
}
fn granted_several(m: Value) -> Value {
    grant(json!({"op": "ADD_ABILITIES", "abilities": [activated(m)]}))
}
fn keyword_param(m: Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "held", "keyword": "BACKUP",
        "params": {"n": 1, "ability": activated(m)}})
}

/// Label, shape, and the ability ids a fault may name.
const SHAPES: [(&str, Shape, &[&str]); 17] = [
    ("static", static_of, &["probe_static"]),
    ("spell", spell, &["probe_spell"]),
    ("activated", activated, &["probe_act"]),
    ("triggered", triggered, &["probe_trig"]),
    ("replacement", replacement, &["probe_repl"]),
    ("may", may, &["probe_spell"]),
    ("if then", if_then, &["probe_act"]),
    ("if else", if_else, &["probe_trig"]),
    ("choose mode", choose_mode, &["probe_spell"]),
    ("modal spell", modal, &["probe_spell"]),
    ("delayed", delayed, &["probe_act"]),
    ("reflexive", reflexive, &["probe_act"]),
    (
        "granted activated",
        granted_activated,
        &["probe_static", "probe_act"],
    ),
    (
        "granted triggered",
        granted_triggered,
        &["probe_static", "probe_trig"],
    ),
    (
        "granted by ADD_ABILITIES",
        granted_several,
        &["probe_static", "probe_act"],
    ),
    ("keyword parameter", keyword_param, &["held", "probe_act"]),
    ("static SELF", self_static, &["probe_static"]),
];
fn self_static(m: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "probe_static",
        "effects": [node(json!({"ref": "SELF"}), m)]})
}
/// The four basic shapes.
const BASIC: [(&str, Shape, &str); 4] = [
    ("static", static_of, "probe_static"),
    ("spell", spell, "probe_spell"),
    ("activated", activated, "probe_act"),
    ("triggered", triggered, "probe_trig"),
];

/// A card holding one ability: a sorcery for a SPELL ability, else an artifact.
fn holder(ability: Value) -> CardDefinitionDSL {
    let kind = if ability["kind"] == "SPELL" {
        "Sorcery"
    } else {
        "Artifact"
    };
    card(SUBJECT, kind, &[], "{0}", json!([ability]))
}

// ---------------------------------------------------------------------------------------------
// Registration.

fn support_of(engine: &RulesEngine) -> (SupportStatus, Vec<String>) {
    let entry = engine
        .get_card_support_report()
        .into_iter()
        .find(|e| e.card_def_id == SUBJECT);
    match entry {
        Some(e) => (e.status, e.faults),
        None => (
            engine.card_definition(SUBJECT).unwrap().support_status,
            vec![],
        ),
    }
}

/// Registers `d` alone: `None` if registration panicked. It must not be rejected.
fn register(d: CardDefinitionDSL) -> Option<(SupportStatus, Vec<String>)> {
    catch_unwind(AssertUnwindSafe(|| {
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![d]);
        (report, support_of(&engine))
    }))
    .ok()
    .map(|(report, support)| {
        assert!(
            report.rejected.is_empty(),
            "a registration fault is not a rejection: {report:?}"
        );
        assert_eq!(report.accepted, vec![SUBJECT.to_string()]);
        support
    })
}

/// Why `d` is not UNSUPPORTED with a keyword fault naming one of `ids`, if it is not.
fn not_faulted(d: CardDefinitionDSL, ids: &[&str]) -> Option<String> {
    let Some((status, faults)) = register(d) else {
        return Some("panicked".into());
    };
    let named = faults
        .iter()
        .any(|f| ids.iter().any(|id| f.contains(id)) && f.to_lowercase().contains("keyword"));
    (status != SupportStatus::Unsupported || !named).then(|| format!("{status:?} {faults:?}"))
}

fn assert_none(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Control: every shape with a well-formed name is AUTO_PARSED without faults.
#[test]
fn req_ing_008_every_shape_with_a_well_formed_name_is_auto_parsed() {
    let mut failures = vec![];
    for (how, shape, _) in SHAPES {
        for name in GOOD {
            match register(holder(shape(add(name)))) {
                Some((SupportStatus::AutoParsed, f)) if f.is_empty() => {}
                other => failures.push(format!("{how} {name}: {other:?}")),
            }
        }
    }
    assert_none(&failures);
}

/// Item 1 for the named shapes.
fn assert_faulted(labels: &[&str]) {
    let mut failures = vec![];
    for label in labels {
        let (how, shape, ids) = SHAPES.iter().find(|s| s.0 == *label).unwrap();
        for name in BAD {
            if let Some(why) = not_faulted(holder(shape(add(name))), ids) {
                failures.push(format!("{how} {name:?}: {why}"));
            }
        }
    }
    assert_none(&failures);
}

/// REQ-ING-009, REQ-ING-010a: a STATIC ability.
#[test]
fn req_ing_009_010a_static_is_faulted() {
    assert_faulted(&["static", "static SELF"]);
}

/// REQ-ING-009, REQ-ING-010a: the resolved effect of SPELL, ACTIVATED and TRIGGERED abilities.
#[test]
fn req_ing_009_010a_resolved_effect_is_faulted() {
    assert_faulted(&["spell", "activated", "triggered"]);
}

/// REQ-ING-010a: REPLACEMENT instructions.
#[test]
fn req_ing_010a_replacement_is_faulted() {
    assert_faulted(&["replacement"]);
}

/// REQ-ING-010a: nested instructions and modes.
#[test]
fn req_ing_010a_nested_instruction_is_faulted() {
    assert_faulted(&[
        "may",
        "if then",
        "if else",
        "choose mode",
        "modal spell",
        "delayed",
        "reflexive",
    ]);
}

/// REQ-ING-010a: granted abilities.
#[test]
fn req_ing_010a_granted_ability_is_faulted() {
    assert_faulted(&[
        "granted activated",
        "granted triggered",
        "granted by ADD_ABILITIES",
    ]);
}

/// REQ-ING-010a: an ability held in keyword parameters.
#[test]
fn req_ing_010a_keyword_parameter_ability_is_faulted() {
    assert_faulted(&["keyword parameter"]);
}

/// The layouts with a second face: layout, kind of each face, card type and subtypes of the
/// second face, and card type of the first.
type Layout = (
    LayoutBehavior,
    FaceKind,
    FaceKind,
    &'static str,
    &'static str,
    &'static [&'static str],
);
fn layouts() -> [Layout; 9] {
    use FaceKind as F;
    use LayoutBehavior as L;
    [
        (L::DfcModal, F::Main, F::Back, "Artifact", "Artifact", &[]),
        (
            L::DfcNonmodal,
            F::Main,
            F::Back,
            "Artifact",
            "Artifact",
            &[],
        ),
        (
            L::Adventurer,
            F::Main,
            F::Adventure,
            "Creature",
            "Sorcery",
            &["Adventure"],
        ),
        (
            L::Split,
            F::LeftHalf,
            F::RightHalf,
            "Sorcery",
            "Sorcery",
            &[],
        ),
        (L::Flip, F::Main, F::Flipped, "Creature", "Creature", &[]),
        (L::Omen, F::Main, F::Omen, "Creature", "Sorcery", &["Omen"]),
        (
            L::Preparation,
            F::Main,
            F::PrepareSpell,
            "Creature",
            "Sorcery",
            &[],
        ),
        (
            L::Room,
            F::LeftHalf,
            F::RightHalf,
            "Enchantment",
            "Enchantment",
            &["Room"],
        ),
        (
            L::Prototype,
            F::Main,
            F::Prototype,
            "Creature",
            "Creature",
            &[],
        ),
    ]
}

/// A two-face card whose only ability is on the second face.
fn two_faced(l: &Layout, modification: Value) -> CardDefinitionDSL {
    let (layout, first, second, front_type, back_type, subtypes) = *l;
    let ability = if back_type == "Sorcery" {
        spell(modification)
    } else {
        static_of(modification)
    };
    let room: &[&str] = if layout == LayoutBehavior::Room {
        subtypes
    } else {
        &[]
    };
    let mut d = card(SUBJECT, front_type, room, "{0}", json!([]));
    let mut back = card(SUBJECT, back_type, subtypes, "{0}", json!([ability]))
        .faces
        .remove(0);
    d.layout = layout;
    d.faces[0].face_kind = first;
    back.face_kind = second;
    back.name = "test.subject_second".into();
    if matches!(layout, LayoutBehavior::DfcNonmodal | LayoutBehavior::Flip) {
        back.mana_cost = None;
    }
    d.faces.push(back);
    d.seal().unwrap()
}

/// REQ-ING-009, REQ-ING-010a: the ability on a second face only. A layout whose control does
/// not register AUTO_PARSED is skipped (printed).
#[test]
fn req_ing_010a_second_face_is_faulted() {
    let (mut failures, mut covered) = (vec![], vec![]);
    for l in layouts() {
        let control = register(two_faced(&l, add("FLYING")));
        if !matches!(&control, Some((SupportStatus::AutoParsed, f)) if f.is_empty()) {
            println!("skipped {}: {control:?}", l.0);
            continue;
        }
        covered.push(l.0);
        for name in BAD {
            let ids = ["probe_spell", "probe_static"];
            if let Some(why) = not_faulted(two_faced(&l, add(name)), &ids) {
                failures.push(format!("{} {name:?}: {why}", l.0));
            }
        }
    }
    println!("covered: {covered:?}");
    assert!(covered.len() >= 2, "{covered:?}");
    assert_none(&failures);
}

/// REQ-ING-008: the `params` of ADD_KEYWORD itself must be an object with non-empty names.
#[test]
fn req_ing_008_bad_add_keyword_params_are_faulted() {
    let with = |params: Value| json!({"op": "ADD_KEYWORD", "keyword": "FLYING", "params": params});
    let mut failures = vec![];
    for (how, shape, id) in BASIC {
        let control = register(holder(shape(with(json!({})))));
        assert!(
            matches!(&control, Some((SupportStatus::AutoParsed, f)) if f.is_empty()),
            "control {how}: {control:?}"
        );
        for params in [json!(5), json!("x"), json!([]), json!({"": 1})] {
            if let Some(why) = not_faulted(holder(shape(with(params.clone()))), &[id]) {
                failures.push(format!("{how} params {params}: {why}"));
            }
        }
    }
    assert_none(&failures);
}

// ---------------------------------------------------------------------------------------------
// Override.

/// REQ-ING-007: a bad override, as a full definition and as one ability, is rejected with a
/// reason and changes nothing. A good override of the same shape is accepted.
fn override_refused(shape: Shape) {
    let old = holder(shape(add("FIRST_STRIKE")));
    let ability_id = shape(add("FLYING"))["abilityId"]
        .as_str()
        .unwrap()
        .to_owned();
    let changes = |name: &str| {
        let full = Change::Definition(Box::new(holder(shape(add(name)))));
        let one = Change::Ability(
            Selector::Id(ability_id.clone()),
            Box::new(serde_json::from_value(shape(add(name))).unwrap()),
        );
        [("definition", full), ("ability", one)]
    };
    let submit = |change: Change| {
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![old.clone()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let before = (
            engine.card_definition(SUBJECT).cloned().unwrap(),
            support_of(&engine),
        );
        let report = engine.register_card_overrides(vec![CardOverride {
            source_id: SUBJECT.into(),
            rules_text_hash: old.source.rules_text_hash.clone(),
            override_source: None,
            change,
            tests: vec![],
        }]);
        (engine, before, report)
    };
    for (how, change) in changes("FLYING") {
        let (_, _, report) = submit(change);
        assert!(report.rejected.is_empty(), "control {how}: {report:?}");
        assert_eq!(report.accepted.len(), 1, "control {how}: {report:?}");
    }
    let mut failures = vec![];
    for name in BAD {
        for (how, change) in changes(name) {
            let Ok((engine, before, report)) = catch_unwind(AssertUnwindSafe(|| submit(change)))
            else {
                failures.push(format!("{how} {name:?}: panicked"));
                continue;
            };
            let refused = report.accepted.is_empty()
                && report.rejected.len() == 1
                && report.rejected[0].card_def_id == SUBJECT
                && !report.rejected[0].reason.is_empty();
            if !refused {
                failures.push(format!("{how} {name:?}: {report:?}"));
            } else {
                assert_eq!(engine.card_definition(SUBJECT), Some(&before.0), "{how}");
                assert_eq!(support_of(&engine), before.1, "{how} {name:?}");
            }
        }
    }
    assert_none(&failures);
}

/// REQ-ING-007: overrides of a STATIC ability.
#[test]
fn req_ing_007_static_override_is_refused() {
    override_refused(static_of);
}

/// REQ-ING-007: overrides of a SPELL ability.
#[test]
fn req_ing_007_spell_override_is_refused() {
    override_refused(spell);
}

/// REQ-ING-007: overrides of an ACTIVATED ability.
#[test]
fn req_ing_007_activated_override_is_refused() {
    override_refused(activated);
}

/// REQ-ING-007: overrides of a TRIGGERED ability.
#[test]
fn req_ing_007_triggered_override_is_refused() {
    override_refused(triggered);
}

// ---------------------------------------------------------------------------------------------
// Database.

/// Compiles `d`, declared AUTO_PARSED, into a database and registers it on a fresh engine;
/// returns how many cards are usable and how many were set aside without abilities.
fn load_database(mut d: CardDefinitionDSL) -> (usize, usize) {
    d.source.rules_baseline = RULES_BASELINE.into();
    let d = d.seal().unwrap();
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    let bytes = CompiledDatabase::encode(
        &BTreeMap::from([(SUBJECT.to_string(), d)]),
        &Default::default(),
        &BTreeMap::new(),
        BTreeMap::new(),
        |_| Ok(Vec::new()),
    )
    .expect("the database is built");
    let database = CompiledDatabase::decode(&bytes).expect("the database decodes");
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::Compiled(Box::new(database)));
    assert!(report.rejected.is_empty(), "{report:?}");
    let card = engine.card_definition(SUBJECT).expect("kept by name");
    if card.support_status == SupportStatus::Unsupported {
        assert!(card.faces.iter().all(|f| f.abilities.is_empty()));
        (0, 1)
    } else {
        (1, 0)
    }
}

/// REQ-API-002, REQ-ING-008, REQ-ING-014: a compiled database that declares such a card AUTO_PARSED
/// isn't believed: the card is set aside, without a panic. A well-formed one is accepted.
#[test]
fn req_api_002_malformed_name_in_a_database_is_set_aside() {
    let mut failures = vec![];
    for (how, shape, _) in BASIC {
        assert_eq!(
            load_database(holder(shape(add("FLYING")))),
            (1, 0),
            "control {how}"
        );
        for name in BAD {
            let d = holder(shape(add(name)));
            match catch_unwind(AssertUnwindSafe(|| load_database(d))) {
                Ok((0, 1)) => {}
                other => failures.push(format!("{how} {name:?}: {:?}", other.ok())),
            }
        }
    }
    assert_none(&failures);
}

// ---------------------------------------------------------------------------------------------
// Play and saving.

/// A match in player 1's first main phase, with one synthetic creature of theirs in play.
fn table(cards: Vec<CardDefinitionDSL>) -> (RulesEngine, MatchSessionId) {
    let mut engine = RulesEngine::new();
    let mut all = library();
    all.extend(cards);
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.starting_player = Some(P1);
    // The sandbox admits an UNSUPPORTED card, with a warning, only under this policy.
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    let s = start(&mut engine, config, 7);
    for _ in 0..50 {
        let view = json!(engine.get_omniscient_state(s).unwrap());
        let q = pending(&engine, s).unwrap();
        if q.chooser == P1
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && view["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
        {
            break;
        }
        step(&mut engine, s);
    }
    spawn(&mut engine, s, ID_GREEN_2_2, ZoneId::Battlefield, false).expect("the creature");
    (engine, s)
}

fn spawn(
    engine: &mut RulesEngine,
    s: MatchSessionId,
    id: &str,
    zone: ZoneId,
    run: bool,
) -> Result<(), String> {
    engine
        .execute_sandbox_command(
            s,
            &SandboxRequest {
                command: SandboxCommand::SpawnCard {
                    card_def_id: id.into(),
                    zone,
                    position: Position::Top,
                    owner: P1,
                    controller: P1,
                    face_down: false,
                },
                run_sba_and_triggers_after: run,
            },
        )
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

/// Spawns the subject and uses it: a spell or a triggered permanent is cast from hand, a static
/// or activated permanent is put into play (and activated). Passes until the stack is empty or
/// something is refused.
fn use_subject(engine: &mut RulesEngine, s: MatchSessionId, how: &str) {
    let from_hand = matches!(how, "spell" | "triggered");
    let zone = if from_hand {
        ZoneId::Hand(P1)
    } else {
        ZoneId::Battlefield
    };
    if let Err(e) = spawn(engine, s, SUBJECT, zone, false) {
        println!("spawn refused: {e}");
        return;
    }
    if how == "static" {
        return;
    }
    let Ok(Some(q)) = engine.get_pending_choice(s) else {
        return;
    };
    let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
        return;
    };
    let action = actions.iter().find(|a| match a {
        ChoiceResponse::InitiateCast { .. } => from_hand,
        ChoiceResponse::Activate { ability_id, .. } => ability_id == "probe_act",
        _ => false,
    });
    let Some(action) = action.cloned() else {
        return;
    };
    if respond(engine, s, q.chooser, q.request_id, action).is_err() {
        return;
    }
    for _ in 0..40 {
        let view = json!(engine.get_omniscient_state(s).unwrap());
        let Ok(Some(q)) = engine.get_pending_choice(s) else {
            break;
        };
        if matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && view["zones"]["stack"] == json!([])
        {
            break;
        }
        let answer = scripted_answer(&q);
        if respond(engine, s, q.chooser, q.request_id, answer).is_err() {
            break;
        }
    }
}

/// Whether the synthetic creature currently shows the keyword `name`.
fn granted(engine: &RulesEngine, s: MatchSessionId, name: &str) -> bool {
    let view = json!(engine.get_omniscient_state(s).unwrap());
    let creature = view["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["cardDefId"] == ID_GREEN_2_2)
        .expect("the creature is in play");
    creature["evaluatedCharacteristics"]
        .to_string()
        .to_ascii_uppercase()
        .replace(' ', "_")
        .contains(name)
}

/// Saves and restores the match; the restored copy has the same state hash.
fn save_restore(engine: &mut RulesEngine, s: MatchSessionId) -> Result<MatchSessionId, String> {
    let saved = engine
        .serialize_state(s)
        .map_err(|e| format!("serialize_state: {e:?}"))?;
    let t = engine
        .deserialize_state(&saved)
        .map_err(|e| format!("deserialize_state: {e:?}"))?;
    let hash = |engine: &RulesEngine, s| {
        json!(engine.get_omniscient_state(s).unwrap())["stateHash"].clone()
    };
    assert!(!hash(engine, s).is_null(), "the view has a state hash");
    if hash(engine, s) != hash(engine, t) {
        return Err("the restored state hash differs".into());
    }
    Ok(t)
}

/// REQ-API-005, REQ-ING-008: controls. The keyword is really granted, then the match saves,
/// restores and checkpoints.
#[test]
fn req_api_005_well_formed_grant_saves_and_restores() {
    let mut failures = vec![];
    for name in GOOD {
        for (how, _, _) in BASIC {
            let instruction = effect_on(creatures(), add(name));
            let ability = match how {
                "static" => static_of(add(name)),
                "spell" => spell_of(instruction),
                "activated" => activated_of(instruction),
                _ => triggered_of(instruction),
            };
            let (mut engine, s) = table(vec![holder(ability)]);
            assert!(!granted(&engine, s, name), "{how} {name}: before");
            use_subject(&mut engine, s, how);
            if !granted(&engine, s, name) {
                failures.push(format!("{how} {name}: not granted"));
                continue;
            }
            match save_restore(&mut engine, s) {
                Ok(t) => {
                    let checkpoint = engine.replay_checkpoint(s);
                    let restored = engine.replay_checkpoint(t);
                    match (checkpoint, restored) {
                        (Ok(Some(a)), Ok(Some(b))) if a == b => {}
                        other => failures.push(format!("{how} {name}: checkpoint {other:?}")),
                    }
                }
                Err(e) => failures.push(format!("{how} {name}: {e}")),
            }
        }
    }
    assert_none(&failures);
}

/// REQ-API-005, REQ-DSL-010, REQ-ING-008: whatever a registered definition holds, using it in
/// the sandbox never panics and leaves a match that saves and restores.
fn saveable_after_use(how: &str) {
    let mut failures = vec![];
    for name in BAD {
        let instruction = effect_on(creatures(), add(name));
        let ability = match how {
            "static" => static_of(add(name)),
            "spell" => spell_of(instruction),
            "activated" => activated_of(instruction),
            _ => triggered_of(instruction),
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let (mut engine, s) = table(vec![holder(ability)]);
            use_subject(&mut engine, s, how);
            save_restore(&mut engine, s).map(|_| ())
        }));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) => failures.push(format!("{how} {name:?}: {e}")),
            Err(_) => failures.push(format!("{how} {name:?}: panicked")),
        }
    }
    assert_none(&failures);
}

/// REQ-API-005: a STATIC ability.
#[test]
fn req_api_005_static_never_blocks_saving() {
    saveable_after_use("static");
}

/// REQ-API-005: a SPELL ability.
#[test]
fn req_api_005_spell_never_blocks_saving() {
    saveable_after_use("spell");
}

/// REQ-API-005: an ACTIVATED ability.
#[test]
fn req_api_005_activated_never_blocks_saving() {
    saveable_after_use("activated");
}

/// REQ-API-005: a TRIGGERED ability.
#[test]
fn req_api_005_triggered_never_blocks_saving() {
    saveable_after_use("triggered");
}

fn inject(engine: &mut RulesEngine, s: MatchSessionId, name: &str) -> Result<(), String> {
    engine
        .execute_sandbox_command(
            s,
            &SandboxRequest {
                command: SandboxCommand::InjectContinuousEffect {
                    node: node(creatures(), add(name)),
                    controller: P1,
                    source: None,
                },
                run_sba_and_triggers_after: false,
            },
        )
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

/// REQ-API-005: control. An injected well-formed grant applies and the match saves.
#[test]
fn req_api_005_injected_well_formed_grant_saves() {
    for name in GOOD {
        let (mut engine, s) = table(vec![]);
        inject(&mut engine, s, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(granted(&engine, s, name), "{name}");
        save_restore(&mut engine, s).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// REQ-API-005, REQ-DSL-010: an injected grant of a malformed name never panics and leaves a
/// match that saves and restores.
#[test]
fn req_api_005_injected_malformed_grant_never_blocks_saving() {
    let mut failures = vec![];
    for name in BAD {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let (mut engine, s) = table(vec![]);
            let injected = inject(&mut engine, s, name);
            println!("{name:?}: {injected:?}");
            save_restore(&mut engine, s).map(|_| ())
        }));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) => failures.push(format!("{name:?}: {e}")),
            Err(_) => failures.push(format!("{name:?}: panicked")),
        }
    }
    assert_none(&failures);
}

// ---------------------------------------------------------------------------------------------
// Generated names.

/// `[A-Z][A-Z0-9_]*`.
fn well_formed(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// REQ-ING-007: generated names never panic registration, and a definition is AUTO_PARSED
/// exactly when the name is well formed.
#[test]
fn req_ing_007_generated_names_are_accepted_exactly_when_well_formed() {
    // No combination of these pieces spells a keyword.
    const PIECES: [&str; 18] = [
        "Q", "X", "ZZ", "q", "x", "7", "0", "_", "-", " ", ".", "'", "{", "\u{e9}", "\u{c9}",
        "\u{ff21}", "\u{0}", "\n",
    ];
    let mut rng = Rng::new(0x0429_0429);
    let (mut good, mut bad, mut failures) = (0u32, 0u32, vec![]);
    for case in 0..600u32 {
        // Every other case starts well formed and uses only well-formed pieces.
        let (first, pool): (&str, &[&str]) = if case % 2 == 0 {
            ("Q", &["Q", "X", "ZZ", "7", "0", "_"])
        } else {
            ("", &PIECES)
        };
        let mut name = first.to_string();
        for _ in 0..rng.below(5) {
            name.push_str(pool[rng.below(pool.len() as u64) as usize]);
        }
        let expected = well_formed(&name);
        good += u32::from(expected);
        bad += u32::from(!expected);
        match register(holder(static_of(add(&name)))) {
            None => failures.push(format!("{name:?}: panicked")),
            Some((status, faults)) => {
                let auto = status == SupportStatus::AutoParsed && faults.is_empty();
                let unsupported = status == SupportStatus::Unsupported && !faults.is_empty();
                if (expected && !auto) || (!expected && !unsupported) {
                    failures.push(format!("{name:?}: {status:?} {faults:?}"));
                }
            }
        }
    }
    assert!(good > 100 && bad > 100, "{good} {bad}");
    assert_none(&failures);
}
