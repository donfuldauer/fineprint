// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the reference host `StateHost`: REQ-TEST-001 (the runner over the real engine
// components), with REQ-TURN-001 (the priority heartbeat: a pass moves priority, all passes
// end the step) and REQ-SBA-001 (the standard registry's life and toughness entries) for the
// seams it drives, and R3 (same scenario, same
// report text and state hash). Synthetic library cards only (R5).

use super::tests::{FLIER_2_2, edit, sample};
use super::*;
use std::collections::BTreeMap;

const WHITE_1_1_JSON: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_white_1_1.json");
const GREEN_2_2_JSON: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");
const FLIER_2_2_JSON: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/keywords/flier_2_2.json");
const AURA_JSON: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/auras/aura_plus_2_2.json");
const LAND_JSON: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/lands/mana_land_white.json");

const AURA_HASH: &str = "68bbdfe10056fc0de8b847fff18e546feab3f329d57255292718898a67b84a1c";
const LAND_HASH: &str = "508c2e9f09cac9f82e992f58c0e0225e1d01e0e240046f5449cc70c5b6dece50";

/// A host with the five library cards these tests use.
pub(super) fn host() -> StateHost {
    let mut h = StateHost::new();
    for bytes in [
        WHITE_1_1_JSON,
        GREEN_2_2_JSON,
        FLIER_2_2_JSON,
        AURA_JSON,
        LAND_JSON,
    ] {
        h.add_card_json(bytes).unwrap();
    }
    h
}

fn run_text(text: &str) -> ScenarioReport {
    let s = parse_scenario(text.as_bytes()).unwrap();
    run_scenario(&s, &mut host())
}

/// `text` with `id` -> `hash` added to the definition hashes.
fn with_hash(text: &str, id: &str, hash: &str) -> String {
    text.replacen(
        "\"test.flier_2_2\": ",
        &format!("\"{id}\": \"{hash}\",\n    \"test.flier_2_2\": "),
        1,
    )
}

/// `text` with one more battlefield object after `o5`.
fn with_permanent(text: &str, object: &str) -> String {
    text.replacen(
        "\"timestamp\": 1}\n  ],",
        &format!("\"timestamp\": 1}},\n    {object}\n  ],"),
        1,
    )
}

#[test]
fn req_test_001_sample_passes_on_the_reference_host() {
    let report = run_text(&sample());
    assert!(report.passed, "{}", report.to_text());
    assert_eq!(report.outcomes.len(), 16);
    assert!(report.script_error.is_none());
    assert_eq!(report.to_text(), "PASS test sample\n");
}

#[test]
fn req_test_001_r3_same_scenario_same_text_and_hash() {
    let s = parse_scenario(sample().as_bytes()).unwrap();
    let mut a = host();
    let mut b = host();
    let ra = run_scenario(&s, &mut a);
    let rb = run_scenario(&s, &mut b);
    assert_eq!(ra.to_text(), rb.to_text());
    assert_eq!(ra, rb);
    assert!(a.state_hash().is_some());
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.observe(), b.observe());
    // A different seed is a different state.
    let other = parse_scenario(edit("\"prngSeed\": 7", "\"prngSeed\": 8").as_bytes()).unwrap();
    let mut c = host();
    run_scenario(&other, &mut c);
    assert_ne!(a.state_hash(), c.state_hash());
}

#[test]
fn req_test_001_observed_state_matches_the_setup() {
    let s = parse_scenario(sample().as_bytes()).unwrap();
    let mut h = host();
    h.build(&s.setup).unwrap();
    // REQ-TURN-001: the active player is asked first.
    let p = h.pending().unwrap();
    assert_eq!(p.chooser, "p1");
    assert_eq!(p.choice_type, "PRIORITY_ACTION");
    assert_eq!(p.options, vec!["PASS_PRIORITY".to_owned()]);
    let o = h.observe();
    assert_eq!(o.zones["p1/library"], ["p1.library.0", "o2"]);
    assert_eq!(o.zones["p1/hand"], ["o3"]);
    assert_eq!(o.zones["p1/graveyard"], ["p1.graveyard.0", "o4"]);
    assert_eq!(o.zones["battlefield"], ["o1", "o5"]);
    assert!(!o.zones.contains_key("p1/battlefield"));
    assert!(o.zones["stack"].is_empty());
    assert_eq!(o.life["p1"], 20);
    assert_eq!(o.counters["p2"]["poison"], 2);
    assert_eq!(o.counters["o1"]["+1/+1"], 1);
    assert_eq!(o.designations["p2"]["test.flag"], serde_json::json!(true));
    assert_eq!(o.designations["o5"]["test.mark"], serde_json::json!(3));
    let o5 = &o.characteristics["o5"];
    assert_eq!((o5.power, o5.toughness), (Some(2), Some(2)));
    assert_eq!(o5.controller.as_deref(), Some("p1"));
    assert_eq!(o5.colors, ["G"]);
    // Off the battlefield a card has no controller.
    assert_eq!(o.characteristics["o3"].controller, None);
    assert!(o.events.is_empty());
    assert_eq!(o.result.status, "IN_PROGRESS");
    // After one pass priority moved on; the live state shows the pass.
    h.answer("p1", &serde_json::json!({"type": "PASS_PRIORITY"}))
        .unwrap();
    assert_eq!(h.pending().unwrap().chooser, "p2");
    let o = h.observe();
    assert_eq!(o.events.len(), 1);
    assert_eq!(o.events[0].event_type, "PRIORITY_PASSED");
    // Observed round-trips through serde and defaults missing members.
    let text = serde_json::to_string(&o).unwrap();
    assert_eq!(serde_json::from_str::<Observed>(&text).unwrap(), o);
    let empty: Observed = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, Observed::default());
    assert_eq!(empty.result.status, "IN_PROGRESS");
}

#[test]
fn req_test_001_req_sba_001_zero_life_player_loses_at_the_first_settle() {
    // REQ-SBA-001 through the heartbeat's settle: p2 at 0 life loses before p1 gets priority;
    // one pass by the last player in the game ends the step (REQ-TURN-001).
    let text = edit(
        "{\"id\": \"p2\", \"life\": 20,",
        "{\"id\": \"p2\", \"life\": 0,",
    )
    .replacen(
        ",\n    {\"expect\": {\"chooser\": \"p2\"}, \"answer\": {\"type\": \"PASS_PRIORITY\"}}",
        "",
        1,
    );
    let s = parse_scenario(text.as_bytes()).unwrap();
    assert_eq!(s.script.len(), 1);
    let mut h = host();
    let report = run_scenario(&s, &mut h);
    assert!(report.script_error.is_none(), "{}", report.to_text());
    let o = h.observe();
    assert_eq!(o.result.status, "WON");
    assert_eq!(o.result.winners, ["p1"]);
    assert_eq!(o.result.losers, ["p2"]);
    assert_eq!(o.events[0].event_type, "PLAYER_LOST");
    assert_eq!(o.events[0].fields["player"], serde_json::json!("p2"));
    // The sample's life 20, exact events, absent PLAYER_LOST and IN_PROGRESS assertions now
    // fail; every assertion was still evaluated.
    assert_eq!(report.outcomes.len(), 16);
    let failed: Vec<&str> = report
        .outcomes
        .iter()
        .filter(|o| !o.passed)
        .map(|o| o.kind.as_str())
        .collect();
    assert_eq!(failed, ["life", "events", "absent", "result"]);
}

#[test]
fn req_test_001_req_sba_001_toughness_zero_creature_goes_to_the_graveyard() {
    // REQ-SBA-001: a creature with toughness 0 or less goes to its owner's graveyard; the event
    // stream shows the ZONE_CHANGE and the zones follow the card.
    let text = edit(
        "\"counters\": {\"+1/+1\": 1}",
        "\"counters\": {\"-1/-1\": 2}",
    );
    let s = parse_scenario(text.as_bytes()).unwrap();
    let mut h = host();
    run_scenario(&s, &mut h);
    let o = h.observe();
    assert_eq!(o.zones["battlefield"], ["o5"]);
    assert_eq!(o.zones["p1/graveyard"], ["p1.graveyard.0", "o4", "o1"]);
    let zc = o
        .events
        .iter()
        .find(|e| e.event_type == "ZONE_CHANGE")
        .unwrap();
    assert_eq!(zc.fields["object"], serde_json::json!("o1"));
    assert_eq!(zc.fields["from"], serde_json::json!("BATTLEFIELD"));
    assert_eq!(zc.fields["to"], serde_json::json!("GRAVEYARD"));
}

#[test]
fn req_test_001_build_refuses_missing_and_mismatched_definitions() {
    // R11: a scenario never runs on a missing or different definition.
    let s = parse_scenario(sample().as_bytes()).unwrap();
    let mut empty = StateHost::new();
    let report = run_scenario(&s, &mut empty);
    assert!(!report.passed);
    let f = report.script_error.unwrap();
    assert_eq!(f.step, 0);
    assert!(f.message.starts_with(BUILD_FAILURE_PREFIX), "{}", f.message);
    assert!(f.message.contains("not loaded"), "{}", f.message);
    assert!(report.outcomes.is_empty());
    let wrong = "0".repeat(64);
    let s = parse_scenario(edit(FLIER_2_2, &wrong).as_bytes()).unwrap();
    let report = run_scenario(&s, &mut host());
    let message = report.script_error.unwrap().message;
    assert!(message.contains("differs from the required"), "{message}");
    // Loading twice and loading a tampered definition are refused.
    let mut h = host();
    assert!(h.add_card_json(FLIER_2_2_JSON).is_err());
    let tampered = String::from_utf8(FLIER_2_2_JSON.to_vec())
        .unwrap()
        .replace("\"LITERAL\": 2", "\"LITERAL\": 3");
    assert!(StateHost::new().add_card_json(tampered.as_bytes()).is_err());
    assert_eq!(h.card_ids().len(), 5);
    assert!(format!("{h:?}").contains("StateHost"));
}

// REQ-TEST-001, REQ-LAYER-001. ENCHANTED selects only the attached permanent.
#[test]
fn req_test_001_static_aura_modifies_only_its_host() {
    let aura = with_permanent(
        &with_hash(&sample(), "test.aura_plus_2_2", AURA_HASH),
        "{\"id\": \"a1\", \"card\": \"test.aura_plus_2_2\", \"owner\": \"p1\", \"attachedTo\": \"o1\"}",
    )
    .replace(r#""power": 3, "toughness": 3"#, r#""power": 5, "toughness": 5"#)
    .replace(r#"["o5", "o1"]"#, r#"["o5", "o1", "a1"]"#);
    let scenario = parse_scenario(aura.as_bytes()).unwrap();
    let mut h = host();
    let report = run_scenario(&scenario, &mut h);
    assert!(report.passed, "{}", report.to_text());
    let observed = h.observe();
    let other = &observed.characteristics["o5"];
    assert_eq!((other.power, other.toughness), (Some(2), Some(2)));
}

#[test]
fn req_test_001_unsupported_items_fail_loudly() {
    let unsupported = |text: &str| {
        let s = parse_scenario(text.as_bytes()).unwrap();
        let report = run_scenario(&s, &mut host());
        assert!(!report.passed);
        let f = report.script_error.expect("a script failure");
        assert!(f.message.contains(UNSUPPORTED), "{}", f.message);
        f
    };
    // A face-down permanent.
    unsupported(&edit(
        "\"tapped\": true",
        "\"tapped\": true, \"faceDown\": true",
    ));
    // Priority held by a non-active player at setup.
    unsupported(&edit("\"priority\": \"p1\"", "\"priority\": \"p2\""));
    // An answer type the host does not take yet.
    let f = unsupported(&edit(
        "\"answer\": {\"type\": \"PASS_PRIORITY\"}},\n",
        "\"answer\": {\"type\": \"PLAY_LAND\", \"object\": \"o3\"}},\n",
    ));
    assert_eq!(f.step, 0);
    // Resolving a stack object.
    let stack = edit(
        "\"stack\": [],",
        "\"stack\": [{\"id\": \"s1\", \"card\": \"test.flier_2_2\", \"owner\": \"p2\"}],",
    );
    let f = unsupported(&stack);
    assert_eq!(f.step, 1);
}

#[test]
fn req_test_001_answers_are_checked() {
    let s = parse_scenario(sample().as_bytes()).unwrap();
    let mut h = host();
    let pass = serde_json::json!({"type": "PASS_PRIORITY"});
    assert!(h.answer("p1", &pass).is_err());
    assert_eq!(h.pending(), None);
    assert_eq!(h.observe(), Observed::default());
    assert_eq!(h.state_hash(), None);
    h.build(&s.setup).unwrap();
    // Wrong chooser, not an object, extra field, a field-less answer the request refuses.
    assert!(h.answer("p2", &pass).is_err());
    assert!(h.answer("p1", &serde_json::json!("PASS_PRIORITY")).is_err());
    assert!(
        h.answer("p1", &serde_json::json!({"type": "PASS_PRIORITY", "x": 1}))
            .is_err()
    );
    let before = h.observe();
    assert!(h.answer("p1", &serde_json::json!({"type": "YES"})).is_err());
    // A refused answer changes nothing.
    assert_eq!(h.observe(), before);
    h.answer("p1", &pass).unwrap();
    h.answer("p2", &pass).unwrap();
    // REQ-TURN-001: the step ended; no choice is pending.
    assert_eq!(h.pending(), None);
    assert!(h.answer("p1", &pass).is_err());
}

#[test]
fn req_test_001_static_state_without_priority() {
    // With no priority holder nothing is asked: the scenario only checks the built state.
    let text = edit("\"priority\": \"p1\"", "\"priority\": null");
    let s = parse_scenario(text.as_bytes()).unwrap();
    let mut h = host();
    let report = run_scenario(&s, &mut h);
    let f = report.script_error.unwrap();
    assert_eq!(f.step, 0);
    assert!(f.message.contains("no choice is pending"));
    assert_eq!(h.pending(), None);
    assert!(h.observe().events.is_empty());
    assert!(
        h.answer("p1", &serde_json::json!({"type": "PASS_PRIORITY"}))
            .is_err()
    );
}

#[test]
fn req_test_001_shared_exile_command_stack_and_attachments() {
    let text = with_hash(&sample(), "test.mana_land_white", LAND_HASH)
        .replacen(
            "\"hand\": [{\"id\": \"o3\", \"card\": \"test.vanilla_green_2_2\"}],",
            "\"hand\": [{\"id\": \"o3\", \"card\": \"test.vanilla_green_2_2\"}], \"exile\": [\"test.flier_2_2\"], \"command\": [{\"id\": \"c1\", \"card\": \"test.flier_2_2\"}],",
            1,
        )
        .replacen(
            "\"stack\": [],",
            "\"stack\": [{\"id\": \"s1\", \"card\": \"test.flier_2_2\", \"owner\": \"p2\"}, {\"id\": \"s2\", \"card\": \"test.vanilla_white_1_1\", \"owner\": \"p1\", \"controller\": \"p2\"}],\n  \"sharedExile\": [{\"id\": \"x1\", \"card\": \"test.flier_2_2\", \"owner\": \"p2\"}],",
            1,
        );
    let text = with_permanent(
        &text,
        "{\"id\": \"l1\", \"card\": \"test.mana_land_white\", \"owner\": \"p1\", \"attachedTo\": \"p2\", \"flipped\": false, \"phasedOut\": true, \"controlledSinceTurn\": 3}",
    );
    let s = parse_scenario(text.as_bytes()).unwrap();
    let mut h = host();
    h.build(&s.setup).unwrap();
    let o = h.observe();
    assert_eq!(o.zones["p1/exile"], ["p1.exile.0"]);
    assert_eq!(o.zones["p1/command"], ["c1"]);
    assert_eq!(o.zones["command"], ["c1"]);
    assert_eq!(o.zones["sharedExile"], ["x1"]);
    assert!(o.zones["p2/exile"].is_empty());
    // The stack is bottom first.
    assert_eq!(o.zones["stack"], ["s1", "s2"]);
    assert_eq!(o.characteristics["s2"].controller.as_deref(), Some("p2"));
    assert_eq!(o.characteristics["l1"].abilities, ["ACTIVATED"]);
    assert_eq!(o.characteristics["l1"].power, None);
}

/// The typed setup of `sample()`.
fn sample_setup() -> Setup {
    parse_scenario(sample().as_bytes()).unwrap().setup
}

/// The build error of `setup` on the library host.
fn build_err(setup: &Setup) -> String {
    host().build(setup).expect_err("the build must fail")
}

#[test]
fn req_test_001_r11_typed_setup_needs_a_hash_for_every_used_card() {
    // R11: `StateHost::build` takes a public typed `Setup`; a used card without a required
    // definitionHash is refused even though the card is loaded (Gate 06-turn F32).
    let mut setup = sample_setup();
    setup
        .card_database
        .definition_hashes
        .remove("test.vanilla_green_2_2");
    let e = build_err(&setup);
    assert!(e.contains("\"test.vanilla_green_2_2\""), "{e}");
    assert!(e.contains("definitionHashes"), "{e}");
    // The same setup with the hash builds.
    let mut ok = setup.clone();
    ok.card_database.definition_hashes.insert(
        "test.vanilla_green_2_2".to_owned(),
        sample_setup().card_database.definition_hashes["test.vanilla_green_2_2"].clone(),
    );
    host().build(&ok).unwrap();
    // A mismatching hash still fails.
    let mut wrong = ok;
    wrong
        .card_database
        .definition_hashes
        .insert("test.vanilla_green_2_2".to_owned(), "0".repeat(64));
    let e = build_err(&wrong);
    assert!(e.contains("differs from the required"), "{e}");
    // A card used only in a player zone (no battlefield object) is checked as well.
    let mut zone_only = sample_setup();
    zone_only
        .card_database
        .definition_hashes
        .remove("test.vanilla_white_1_1");
    let e = build_err(&zone_only);
    assert!(e.contains("\"test.vanilla_white_1_1\""), "{e}");
}

#[test]
fn req_test_001_r12_typed_setup_ids_are_declared_once() {
    // R12: every id (players and objects together) is declared once, also at the typed
    // boundary (Gate 06-turn F33).
    // A hand card and a battlefield permanent with one id.
    let mut setup = sample_setup();
    setup.battlefield[0].id = "o3".to_owned();
    let e = build_err(&setup);
    assert!(e.contains("\"o3\"") && e.contains("more than once"), "{e}");
    // A player id equal to an object id.
    let mut setup = sample_setup();
    setup.battlefield[1].id = "p2".to_owned();
    let e = build_err(&setup);
    assert!(e.contains("\"p2\"") && e.contains("more than once"), "{e}");
    // A declared id equal to a generated `<player>.<zone>.<index>` id.
    let mut setup = sample_setup();
    setup.battlefield[0].id = "p1.library.0".to_owned();
    let e = build_err(&setup);
    assert!(e.contains("\"p1.library.0\""), "{e}");
    // Two players with one id.
    let mut setup = sample_setup();
    setup.players[1].id = "p1".to_owned();
    let e = build_err(&setup);
    assert!(e.contains("\"p1\"") && e.contains("more than once"), "{e}");
    // Distinct ids build, with the observation keys as before.
    let mut h = host();
    h.build(&sample_setup()).unwrap();
    let o = h.observe();
    assert_eq!(o.zones["p1/library"], ["p1.library.0", "o2"]);
    assert_eq!(o.zones["p1/hand"], ["o3"]);
    assert_eq!(o.zones["battlefield"], ["o1", "o5"]);
    assert_eq!(o.counters["o1"]["+1/+1"], 1);
}

#[test]
fn req_test_001_shared_exile_permanent_fields_are_refused() {
    // REQ-TEST-001: a shared-exile object has no permanent status; such a field is refused,
    // never silently dropped (Gate 06-turn F34).
    let exiled = || ObjectSetup {
        id: "x1".to_owned(),
        card: "test.flier_2_2".to_owned(),
        owner: "p2".to_owned(),
        controller: None,
        tapped: false,
        flipped: false,
        face_down: false,
        phased_out: false,
        counters: BTreeMap::new(),
        designations: BTreeMap::new(),
        attached_to: None,
        timestamp: None,
        controlled_since_turn: None,
    };
    let with = |o: ObjectSetup| {
        let mut s = sample_setup();
        s.shared_exile.push(o);
        s
    };
    let refused = |o: ObjectSetup, field: &str| {
        let e = build_err(&with(o));
        assert!(e.starts_with(UNSUPPORTED), "{e}");
        assert!(e.contains(field) && e.contains("\"x1\""), "{e}");
    };
    let mut o = exiled();
    o.designations
        .insert("test.mark".to_owned(), DesignationSpec::Bool(true));
    refused(o, "designations");
    let mut o = exiled();
    o.tapped = true;
    refused(o, "tapped");
    let mut o = exiled();
    o.flipped = true;
    refused(o, "flipped");
    let mut o = exiled();
    o.phased_out = true;
    refused(o, "phasedOut");
    let mut o = exiled();
    o.controller = Some("p1".to_owned());
    refused(o, "controller");
    let mut o = exiled();
    o.attached_to = Some("o1".to_owned());
    refused(o, "attachedTo");
    let mut o = exiled();
    o.timestamp = Some(1);
    refused(o, "timestamp");
    let mut o = exiled();
    o.controlled_since_turn = Some(1);
    refused(o, "controlledSinceTurn");
    // A plain entry, one with counters, one whose controller is its owner and one with a
    // `false` designation (absent) build.
    let mut h = host();
    h.build(&with(exiled())).unwrap();
    assert_eq!(h.observe().zones["sharedExile"], ["x1"]);
    let mut o = exiled();
    o.counters.insert("test.charge".to_owned(), 2);
    o.controller = Some("p2".to_owned());
    o.designations
        .insert("x".to_owned(), DesignationSpec::Bool(false));
    let mut h = host();
    h.build(&with(o)).unwrap();
    let observed = h.observe();
    assert_eq!(observed.zones["sharedExile"], ["x1"]);
    assert_eq!(observed.counters["x1"]["test.charge"], 2);
}

// REQ-TEST-001, REQ-LAYER-002, REQ-LAYER-003: CR 613.6, 613.7m.
// Reverse declaration order so only APNAP can give the authored result.
#[test]
fn simultaneous_statics_follow_active_player_then_controller_choice() {
    let mut scenario = parse_scenario(include_bytes!(
        "../../../../tests/scenarios/layers/simultaneous_apnap_strip_then_animate.pzl"
    ))
    .unwrap();
    scenario
        .setup
        .battlefield
        .sort_by_key(|o| o.owner == scenario.setup.turn.active_player);
    let mut h = host();
    h.add_card_json(include_bytes!(
        "../../../../tests/fixtures/cards/layers/animate_other_enchantments.json"
    ))
    .unwrap();
    h.add_card_json(include_bytes!(
        "../../../../tests/fixtures/cards/layers/strip_and_set_one.json"
    ))
    .unwrap();
    let report = run_scenario(&scenario, &mut h);
    assert!(report.passed, "{}", report.to_text());
    let hash = h.state_hash();
    assert_eq!(report, run_scenario(&scenario, &mut h));
    assert_eq!(hash, h.state_hash());
}

// REQ-TEST-001, REQ-LAYER-001: CR 611.3, 704.5f. The effect exists
// while the source is on the battlefield and ends during the first settle.
#[test]
fn departed_static_source_stops_modifying_the_board() {
    use fineprint_dsl::card::CardDefinitionDSL;
    let mut card = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/layers/grant_land_types.json"
    ))
    .unwrap();
    let bonus = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/layers/creature_bonus.json"
    ))
    .unwrap();
    card.faces[0]
        .abilities
        .clone_from(&bonus.faces[0].abilities);
    let card = card.seal().unwrap();
    let mut s = sample_setup();
    s.battlefield[1].card.clone_from(&card.card_def_id);
    s.battlefield[1].counters.insert("-1/-1".into(), 3);
    s.card_database
        .definition_hashes
        .insert(card.card_def_id.clone(), card.definition_hash.clone());
    let mut h = host();
    h.add_card(card).unwrap();
    let priority = s.priority.take();
    h.build(&s).unwrap();
    assert_eq!(h.observe().characteristics["o1"].power, Some(4));
    s.priority = priority;
    h.build(&s).unwrap();
    let o = h.observe();
    assert_eq!(o.zones["battlefield"], ["o1"]);
    assert_eq!(o.characteristics["o1"].power, Some(3));
}

// REQ-TEST-001, REQ-LAYER-001: unknown STATIC operations and unexpected
// members of an otherwise supported modification must never be ignored.
#[test]
fn malformed_static_modifications_are_rejected() {
    use fineprint_dsl::card::CardDefinitionDSL;
    for change in [
        serde_json::json!({"op":"UNKNOWN"}),
        serde_json::json!({"op":"ADD_TYPES","subtypes":3}),
        serde_json::json!({"op":"SET_COLORS","colors":["?"]}),
        serde_json::json!({"op":"REMOVE_ALL_ABILITIES","other":1}),
        serde_json::json!({"op":"MODIFY_PT","power":{"MEMORY":"amount"},"toughness":1}),
    ] {
        let mut card: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../../tests/fixtures/cards/layers/creature_bonus.json"
        ))
        .unwrap();
        card["faces"][0]["abilities"][0]["effects"][0]["modification"] = change;
        let card = serde_json::from_value::<CardDefinitionDSL>(card)
            .unwrap()
            .seal()
            .unwrap();
        let mut scenario = parse_scenario(sample().as_bytes()).unwrap();
        let s = &mut scenario.setup;
        s.battlefield[1].card.clone_from(&card.card_def_id);
        s.card_database
            .definition_hashes
            .insert(card.card_def_id.clone(), card.definition_hash.clone());
        let mut h = host();
        h.add_card(card).unwrap();
        let error = h.build(s).unwrap_err();
        assert!(
            error.starts_with(UNSUPPORTED) && error.contains("STATIC"),
            "{error}"
        );
        assert!(h.state_hash().is_none());
        let report = run_scenario(&scenario, &mut h);
        assert!(!report.passed);
        let failure = report.script_error.expect("a script failure");
        assert_eq!(failure.step, 0);
        assert!(failure.message.contains(&error), "{}", failure.message);
    }
}

// REQ-TEST-001, REQ-LAYER-001, REQ-LAYER-002, REQ-LAYER-003: CR 613.1, 613.6,
// 613.7, 613.8a. Exercise real selectors under both build configurations and
// compare the serialized board hash when card registration order is reversed.
#[test]
fn static_layer_snapshots_are_independent_of_library_order() {
    macro_rules! cards {
        ($($name:literal),+) => {
            [$(include_bytes!(concat!("../../../../tests/fixtures/cards/", $name, ".json")).as_slice()),+]
        }
    }
    let library = cards!(
        "layers/add_swamp_to_lands",
        "layers/basic_forest_control",
        "layers/grant_land_types",
        "layers/set_nonbasic_mountain",
        "layers/defines_elf",
        "layers/set_creature_subtype",
        "layers/boost_by_color_word",
        "layers/rewrite_color_word",
        "layers/creature_bonus",
        "layers/land_base_grave_count",
        "layers/land_base_three",
        "lands/mana_land_colorless",
        "spells/draw_two",
        "creatures/vanilla_red_3_1"
    );
    let (mut a, mut b) = (host(), host());
    for (fwd, rev) in library.iter().zip(library.iter().rev()) {
        a.add_card_json(fwd).unwrap();
        b.add_card_json(rev).unwrap();
    }
    for bytes in [
        include_bytes!("../../../../tests/scenarios/layers/land_types_swamp_five_set.pzl")
            .as_slice(),
        include_bytes!("../../../../tests/scenarios/layers/cda_last.pzl"),
        include_bytes!("../../../../tests/scenarios/layers/color_word_rewrite_first.pzl"),
        include_bytes!("../../../../tests/scenarios/layers/land_animation_count.pzl"),
    ] {
        let scenario = parse_scenario(bytes).unwrap();
        let report = run_scenario(&scenario, &mut a);
        assert!(report.passed, "{}", report.to_text());
        assert_eq!(report, run_scenario(&scenario, &mut b));
        assert_eq!(a.state_hash(), b.state_hash());
        assert_eq!(a.observe(), b.observe());
    }
}

#[test]
fn req_test_001_setup_event_only_before_priority() {
    use serde_json::json;
    let mut input: serde_json::Value = serde_json::from_str(&sample()).unwrap();
    input["script"] = json!([{"answer":{"type":"SETUP","events":[{"attach":{"attachment":"o1","target":"o5"}},{"leave":"o5"}]}}]);
    input["priority"] = json!(null);
    input["assertions"] = json!([{"kind":"events","events":[{"type":"UNATTACHED","fields":{"attachment":"o1","host":"o5"}}]}]);
    let correct = run_text(&input.to_string());
    assert!(correct.passed, "{}", correct.to_text());
    input["assertions"][0]["events"][0]["fields"]["host"] = json!("o1");
    let wrong = run_text(&input.to_string());
    assert!(wrong.script_error.is_none() && !wrong.outcomes[0].passed);
    input["script"][0]["answer"]["damage"] = json!({"missing":1});
    assert!(run_text(&input.to_string()).script_error.is_some());
}

#[test]
fn req_test_001_live_answers_validate_aliases_and_advance() {
    use serde_json::json;
    let mut input: serde_json::Value = serde_json::from_str(&sample()).unwrap();
    input["format"] = json!("LIVE");
    input["turn"]["phase"] = json!("COMBAT");
    input["turn"]["step"] = json!("DECLARE_ATTACKERS");
    input["script"] = json!([{"expect":{"chooser":"p1","choiceType":"DECLARE_ATTACKERS"},"answer":{"type":"SUBMIT_ATTACKERS","attacks":[["o5",{"player":"p2"}]]}}]);
    input["assertions"] =
        json!([{"kind":"pendingChoice","chooser":"p1","choiceType":"PRIORITY_ACTION"}]);
    let correct = run_text(&input.to_string());
    assert!(correct.passed, "{}", correct.to_text());
    input["script"][0]["answer"]["attacks"][0][0] = json!("missing");
    assert!(run_text(&input.to_string()).script_error.is_some());
}

#[test]
fn req_layer_001_static_charge_threshold_uses_candidate_counters() {
    use fineprint_dsl::card::CardDefinitionDSL;
    let mut def: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../../tests/fixtures/cards/layers/creature_bonus.json"
    ))
    .unwrap();
    def["faces"][0]["abilities"][0]["effects"][0]["affected"] = serde_json::json!({
        "zones":["BATTLEFIELD"],"pred":"HAS_COUNTER","kind":"charge","cmp":"GE","value":{"LITERAL":3}
    });
    let card = serde_json::from_value::<CardDefinitionDSL>(def)
        .unwrap()
        .seal()
        .unwrap();
    let mut s = sample_setup();
    s.battlefield[1].card.clone_from(&card.card_def_id);
    s.card_database
        .definition_hashes
        .insert(card.card_def_id.clone(), card.definition_hash.clone());
    let mut h = host();
    h.add_card(card).unwrap();
    for (amount, expected) in [(2, 3), (3, 4), (4, 4)] {
        s.battlefield[0].counters.insert("charge".into(), amount);
        h.build(&s).unwrap();
        assert_eq!(h.observe().characteristics["o1"].power, Some(expected));
    }
}

/// REQ-TURN-002, REQ-SBA-001. A named live preset installs its team rules before priority.
#[test]
fn req_test_001_live_paired_setup() {
    let mut s = sample_setup();
    s.format = "LIVE:paired-teams".into();
    assert!(build_err(&s).contains("seat count"));
    s.battlefield.clear();
    s.players = (1..=4)
        .map(|n| PlayerSetup {
            id: format!("p{n}"),
            life: 30,
            counters: BTreeMap::new(),
            designations: BTreeMap::new(),
            zones: PlayerZones::default(),
        })
        .collect();
    s.players[0].counters.insert("poison".into(), 15);
    assert!(build_err(&s).contains("equal life and poison"));
    s.players[1].counters.insert("poison".into(), 15);
    let mut h = host();
    h.build(&s).unwrap();
    let result = h.observe().result;
    assert_eq!(result.winners, ["p3", "p4"]);
    assert_eq!(result.losers, ["p1", "p2"]);
    assert!(h.pending().is_none());
    s.format = "LIVE:unknown".into();
    assert!(build_err(&s).contains("unknown live"));
}

/// REQ-ING-008, REQ-ING-010, REQ-TEST-001. A live scenario fails if a definition can't be carried out,
/// although a match would go on. The same script passes with a definition that can.
#[test]
fn req_ing_010_live_scenario_fails_for_a_definition_error() {
    use fineprint_dsl::card::CardDefinitionDSL;
    use serde_json::json;
    let odd = json!({"ATTR":{"ref":"BOUND","var":"$Z","attr":"POWER"}});
    for (amount, fine) in [(json!({"LITERAL":3}), true), (odd, false)] {
        let mut def: serde_json::Value = serde_json::from_slice(GREEN_2_2_JSON).unwrap();
        def["cardDefId"] = json!("test.gainer");
        def["faces"][0]["abilities"] = json!([{"kind":"ACTIVATED","abilityId":"gain",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount}]}]);
        let card = serde_json::from_value::<CardDefinitionDSL>(def).unwrap();
        let card = card.seal().unwrap();
        let mut input: serde_json::Value = serde_json::from_str(&sample()).unwrap();
        input["format"] = json!("LIVE");
        input["cardDatabase"]["definitionHashes"]["test.gainer"] = json!(card.definition_hash);
        input["battlefield"].as_array_mut().unwrap().push(json!(
            {"id":"gainer","card":"test.gainer","owner":"p1"}));
        let ask = |chooser: &str, answer: serde_json::Value| json!({"expect":{"chooser":chooser,"choiceType":"PRIORITY_ACTION"},"answer":answer});
        let pass = json!({"type":"PASS_PRIORITY"});
        let activate = json!({"type":"ACTIVATE","object":"gainer","ability_id":"gain"});
        input["script"] = json!([
            ask("p1", activate),
            ask("p1", pass.clone()),
            ask("p2", pass)
        ]);
        input["assertions"] = json!([{"kind":"life","player":"p1","equals":22}]);
        let mut h = host();
        h.add_card(card).unwrap();
        let scenario = parse_scenario(input.to_string().as_bytes()).unwrap();
        let report = run_scenario(&scenario, &mut h);
        assert_eq!(report.passed, fine, "{}", report.to_text());
        if !fine {
            // The ability was activated; its resolution is what fails.
            let failure = report.script_error.expect("a script failure");
            assert_eq!(failure.step, 2);
            assert!(
                failure.message.contains("instruction=GAIN_LIFE"),
                "{failure:?}"
            );
        }
    }
}
