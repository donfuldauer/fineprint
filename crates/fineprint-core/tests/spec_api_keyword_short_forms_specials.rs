// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The short forms of the costs of MORPH, DISGUISE, SUSPEND, PLOT and FORETELL behave in play
//! like the long ones, step by step (REQ-DSL-014; CR 116.2, 702.37, 702.62, 702.143, 702.168,
//! 702.170; issue #450). Black-box: public engine API and DSL JSON only; synthetic cards.

#[path = "spec_api_keyword_short_forms_support.rs"]
#[macro_use]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::leads::*;
use support::*;

fn costs(cost: Value) -> Value {
    json!({ "cost": cost })
}
/// The three forms of one mana cost: a string, one cost and a list of one cost.
fn forms(cost: &str) -> [Value; 3] {
    [costs(json!(cost)), costs(one(cost)), costs(list(cost))]
}
/// A 4/9 Elf for {5} with the keyword.
fn probe(word: &str, params: &Value) -> CardDefinitionDSL {
    let ability = keyword("k", word, params.clone());
    let elf = card(PROBE, "Creature", &["Elf"], "{5}", json!([ability]));
    with_power(elf, 4)
}
fn has(t: &Table, id: ObjectId, word: &str) -> bool {
    let o = object(t, id);
    let all = o["evaluatedCharacteristics"]["abilities"].as_array();
    all.is_some_and(|all| all.iter().any(|a| a["keyword"] == word))
}
/// Power, toughness, name, orientation and ward of a permanent.
fn looks(t: &Table, id: ObjectId) -> String {
    let o = object(t, id);
    let c = &o["evaluatedCharacteristics"];
    format!(
        "{}/{} {} {}, ward: {}",
        c["power"],
        c["toughness"],
        c["name"].as_str().unwrap_or("without a name"),
        if o["status"]["faceDown"] == true {
            "face down"
        } else {
            "face up"
        },
        has(t, id, "WARD")
    )
}
/// Where the probe is.
fn place(t: &Table) -> &'static str {
    ["hands", "stack", "battlefield", "exile", "graveyards"]
        .into_iter()
        .find(|zone| find(t, zone, PROBE).is_some())
        .unwrap_or("nowhere")
}
/// The special actions of `it` with these amounts of mana.
fn note_specials(t: &mut Table, log: &mut Vec<String>, it: ObjectId, amounts: [usize; 2]) {
    for n in amounts {
        pool(t, units(n, &[]));
        note!(log, "with {n} mana: {:?}", specials(t, it));
    }
}

// ---------------------------------------------------------------------------------------------
// MORPH and DISGUISE.

/// "Pay 1 life: Destroy target creature."
fn zapper() -> CardDefinitionDSL {
    let mut zap = activated(
        "zap",
        json!([{"cost": "PAY_LIFE", "amount": lit(1)}]),
        json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]),
    );
    zap["targets"] = json!([target(
        0,
        within("BATTLEFIELD", json!({"pred": "IS_CREATURE"}))
    )]);
    card(ZAPPER, "Artifact", &[], "{0}", json!([zap]))
}
/// CR 702.37c, 702.168b: casts the probe face down for {3}.
fn face_down(word: &str, params: &Value, log: &mut Vec<String>) -> (Table, Option<ObjectId>) {
    let mut t = open_game(vec![probe(word, params), zapper()]);
    let it = in_hand(&mut t, PROBE);
    for n in [2, 3] {
        pool(&mut t, units(n, &[]));
        note!(log, "with {n} mana: {:?}", modes(&t, it));
    }
    if !modes(&t, it).iter().any(|m| m == word) {
        return (t, None);
    }
    cast(&mut t, it, word);
    complete(&mut t);
    let it = find(&t, "battlefield", PROBE);
    (t, it)
}
/// CR 702.37e, 702.168d: cast face down, then turned face up for {2}.
fn turned(word: &str, params: &Value, hook: Hook) -> Vec<String> {
    let mut log = vec![];
    let (mut t, it) = face_down(word, params, &mut log);
    let Some(it) = it else {
        return log;
    };
    note!(log, "mana {}: {}", mana_left(&t), looks(&t, it));
    // CR 708.2: nothing about the card is public (REQ-CORE-004).
    assert_hidden(&t, PROBE);
    hook(&mut t);
    // Any time they have priority, so in the turn of the other player too.
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    note_specials(&mut t, &mut log, it, [1, 2]);
    hook(&mut t);
    if specials(&t, it).is_empty() {
        return log;
    }
    special(&mut t, "TURN_FACE_UP", it);
    note!(
        log,
        "stack {}, mana {}: {}",
        stack(&t),
        mana_left(&t),
        looks(&t, it)
    );
    note!(log, "again: {:?}", specials(&t, it));
    hook(&mut t);
    log
}
fn turned_steps(word: &str, ward: bool) -> [String; 7] {
    [
        "with 2 mana: []".into(),
        format!("with 3 mana: [{word:?}]"),
        format!("mana 0: 2/2 without a name face down, ward: {ward}"),
        "with 1 mana: []".into(),
        "with 2 mana: [\"TURN_FACE_UP\"]".into(),
        "stack 0, mana 0: 4/9 test.probe face up, ward: false".into(),
        "again: []".into(),
    ]
}
/// Starts a match with the probe on the battlefield, if that is possible, and notes the steps.
type Setup<'a> = &'a dyn Fn(&mut Vec<String>) -> (Table, Option<ObjectId>);
/// CR 702.21a, 702.168a: the opponent, with these amounts of mana, targets the creature that
/// `make` puts onto the battlefield.
fn zapped(make: Setup, hook: Hook) -> Vec<String> {
    let mut log = vec![];
    for n in [0, 1, 2] {
        let mut steps = vec![];
        let (mut t, it) = make(&mut steps);
        let Some(it) = it else {
            return steps;
        };
        let zapper = theirs(&mut t, ZAPPER);
        submit(&mut t, R::PassPriority);
        assert_eq!(t.request().chooser, P2);
        pool_of(&mut t, P2, n);
        activate(&mut t, zapper, "zap");
        choose_targets(&mut t, &[it]);
        finish(&mut t);
        let on_stack = stack(&t);
        hook(&mut t);
        settle(&mut t);
        let pool = t.view()["players"][1]["manaPool"].clone();
        let units = pool.as_array().unwrap().iter();
        let left: i64 = units.map(|u| u["amount"].as_i64().unwrap()).sum();
        note!(
            log,
            "opponent with {n} mana: stack {on_stack}, {}, mana {left}",
            place(&t)
        );
        hook(&mut t);
    }
    log
}
fn zapped_face_down(word: &str, params: &Value, hook: Hook) -> Vec<String> {
    zapped(&|log| face_down(word, params, log), hook)
}
/// The ability and the ward trigger are on the stack. Paying {2} saves the opponent's ability.
const WARDED: [&str; 3] = [
    "opponent with 0 mana: stack 2, battlefield, mana 0",
    "opponent with 1 mana: stack 2, battlefield, mana 1",
    "opponent with 2 mana: stack 2, graveyards, mana 0",
];
const UNPROTECTED: [&str; 3] = [
    "opponent with 0 mana: stack 1, graveyards, mana 0",
    "opponent with 1 mana: stack 1, graveyards, mana 1",
    "opponent with 2 mana: stack 1, graveyards, mana 2",
];
fn face_down_forms(word: &str, ward: bool, long: &Value, others: &[Value]) {
    let steps = turned_steps(word, ward);
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    assert_forms(&|p, h| turned(word, p, h), long, others, &steps);
}

/// REQ-DSL-014, REQ-CORE-004, CR 702.37a, 702.37c, 702.37e, 708.2, 708.8, 116.2b: morph with a
/// string cost. The creature is cast face down for {3}, is a 2/2 without ward, and is turned face
/// up for its morph cost without using the stack.
#[test]
fn req_dsl_014_morph_string_cost() {
    let [string, long, _] = forms("{2}");
    face_down_forms("MORPH", false, &long, std::slice::from_ref(&string));
    let zapped = |p: &Value, h: Hook| zapped_face_down("MORPH", p, h);
    assert_forms(&zapped, &long, &[string], &UNPROTECTED);
}
/// REQ-DSL-014, CR 702.37a, 702.37e: the same for a list of one cost.
#[test]
fn req_dsl_014_morph_list_cost() {
    let [_, long, list] = forms("{2}");
    face_down_forms("MORPH", false, &long, std::slice::from_ref(&list));
    let zapped = |p: &Value, h: Hook| zapped_face_down("MORPH", p, h);
    assert_forms(&zapped, &long, &[list], &UNPROTECTED);
}
/// REQ-DSL-014, CR 702.168a, 702.168b, 702.168d, 708.2, 116.2b: disguise with a string cost: the
/// same, and the face-down creature has ward.
#[test]
fn req_dsl_014_disguise_string_cost() {
    let [string, _, long] = forms("{2}");
    face_down_forms("DISGUISE", true, &long, &[string]);
}
/// REQ-DSL-014, CR 702.168a, 702.168d: the same for one cost that is not in a list.
#[test]
fn req_dsl_014_disguise_object_cost() {
    let [_, object, long] = forms("{2}");
    face_down_forms("DISGUISE", true, &long, &[object]);
}

/// REQ-DSL-014, CR 702.21a, 702.168a, 702.168b, 708.2: the ward {2} of a disguised creature works,
/// whatever the form of its disguise cost: an opponent who targets the creature pays {2} or their
/// ability is countered. The control is a creature with a printed ward {2}.
#[test]
fn req_dsl_014_disguise_ward_works() {
    let printed = |_: &mut Vec<String>| {
        let ward = keyword("w", "WARD", costs(list("{2}")));
        let warded = card(PROBE, "Creature", &["Elf"], "{5}", json!([ward]));
        let mut t = open_game(vec![warded, zapper()]);
        let it = field(&mut t, PROBE);
        (t, Some(it))
    };
    assert_eq!(
        zapped(&printed, &mut |_| {}),
        WARDED,
        "control, printed ward"
    );
    let [string, object, list] = forms("{2}");
    let zapped = |p: &Value, h: Hook| zapped_face_down("DISGUISE", p, h);
    let failures: Vec<String> = [list, object, string]
        .iter()
        .map(|form| (form, trace(&zapped, form)))
        .filter(|(_, got)| *got != WARDED)
        .map(|(form, got)| format!("{form}: {got:?}"))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
/// REQ-DSL-014, CR 701.58a, 702.21a, 708.2: the ward {2} of a cloaked creature works too.
#[test]
fn req_dsl_014_cloak_ward_works() {
    let cloaked = |_: &mut Vec<String>| {
        let hands = within("HAND", has_type("Creature"));
        let cloak = json!([{"op": "CLOAK", "objects": hands}]);
        let mut t = open_game(vec![
            creature(PROBE, 4),
            zapper(),
            console(&[("cloak", cloak)]),
        ]);
        in_hand(&mut t, PROBE);
        let c = field(&mut t, CONSOLE);
        activate(&mut t, c, "cloak");
        complete(&mut t);
        let it = found(&t, "battlefield", PROBE);
        assert_eq!(looks(&t, it), "2/2 without a name face down, ward: true");
        (t, Some(it))
    };
    assert_eq!(zapped(&cloaked, &mut |_| {}), WARDED);
}

// ---------------------------------------------------------------------------------------------
// SUSPEND.

fn suspended(cost: Value) -> Value {
    json!({"n": 2, "cost": cost})
}
/// CR 702.62a: exiled for {2} with two time counters, one of which goes in each upkeep.
fn suspend(params: &Value, hook: Hook) -> Vec<String> {
    let mut t = open_game(vec![probe("SUSPEND", params)]);
    let mut log = vec![];
    let it = in_hand(&mut t, PROBE);
    note_specials(&mut t, &mut log, it, [1, 2]);
    hook(&mut t);
    if specials(&t, it).is_empty() {
        return log;
    }
    special(&mut t, "SUSPEND", it);
    let mut note_state = |t: &Table| {
        let o = find(t, place(t), PROBE)
            .map(|o| object(t, o))
            .unwrap_or_default();
        note!(
            log,
            "stack {}, mana {}: {} {}",
            stack(t),
            mana_left(t),
            place(t),
            o["counters"]
        );
    };
    note_state(&t);
    hook(&mut t);
    for (turn, player) in [(2, P2), (3, P1), (4, P2), (5, P1)] {
        until(&mut t, turn, "PRECOMBAT_MAIN", None, player);
        note_state(&t);
        hook(&mut t);
    }
    if let Some(it) = find(&t, "battlefield", PROBE) {
        note!(log, "{}, haste: {}", looks(&t, it), has(&t, it, "HASTE"));
    }
    log
}
const SUSPENDED: [&str; 8] = [
    "with 1 mana: []",
    "with 2 mana: [\"SUSPEND\"]",
    "stack 0, mana 0: exile {\"time\":2}",
    "stack 0, mana 0: exile {\"time\":2}",
    "stack 0, mana 0: exile {\"time\":1}",
    "stack 0, mana 0: exile {\"time\":1}",
    "stack 0, mana 0: battlefield {}",
    "4/9 test.probe face up, ward: false, haste: true",
];

/// REQ-DSL-014, CR 702.62a, 702.62b, 702.62d, 116.2f: suspend with a string cost: the card is
/// exiled with its time counters, loses one in each of its owner's upkeeps, and is cast without
/// paying when the last one is removed. The creature has haste.
#[test]
fn req_dsl_014_suspend_string_cost() {
    let string = suspended(json!("{2}"));
    assert_forms(&suspend, &suspended(one("{2}")), &[string], &SUSPENDED);
}
/// REQ-DSL-014, CR 702.62a, 116.2f: the same for a list of one cost.
#[test]
fn req_dsl_014_suspend_list_cost() {
    let list = suspended(list("{2}"));
    assert_forms(&suspend, &suspended(one("{2}")), &[list], &SUSPENDED);
}

// ---------------------------------------------------------------------------------------------
// PLOT and FORETELL.

/// CR 702.143a, 702.170a, 702.170d: exiled for {2}, then cast from exile in a later turn with
/// `later` mana.
fn set_aside(word: &str, later: [usize; 2], params: &Value, hook: Hook) -> Vec<String> {
    let mut t = open_game(vec![probe(word, params)]);
    let mut log = vec![];
    let it = in_hand(&mut t, PROBE);
    note_specials(&mut t, &mut log, it, [1, 2]);
    hook(&mut t);
    if specials(&t, it).is_empty() {
        return log;
    }
    special(&mut t, word, it);
    note!(
        log,
        "stack {}, mana {}: {}",
        stack(&t),
        mana_left(&t),
        place(&t)
    );
    let Some(it) = find(&t, "exile", PROBE) else {
        return log;
    };
    let down = object(&t, it)["status"]["faceDown"] == true;
    note!(log, "face down: {down}");
    if down {
        // CR 116.2h: a card that was foretold is hidden from the opponent (REQ-CORE-004).
        assert_hidden(&t, PROBE);
    }
    hook(&mut t);
    pool(&mut t, units(9, &[]));
    note!(log, "the same turn: {:?}", modes(&t, it));
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    pool(&mut t, units(9, &[]));
    note!(log, "the other turn: {:?}", modes(&t, it));
    main_phase(&mut t, 3);
    for n in later {
        pool(&mut t, units(n, &[]));
        note!(log, "later with {n} mana: {:?}", modes(&t, it));
    }
    hook(&mut t);
    if !modes(&t, it).iter().any(|m| m == word) {
        return log;
    }
    cast(&mut t, it, word);
    finish(&mut t);
    note!(log, "stack {}, mana {}", stack(&t), mana_left(&t));
    hook(&mut t);
    settle(&mut t);
    if let Some(it) = find(&t, "battlefield", PROBE) {
        note!(log, "{}", looks(&t, it));
    }
    hook(&mut t);
    log
}
fn plot(params: &Value, hook: Hook) -> Vec<String> {
    set_aside("PLOT", [0, 1], params, hook)
}
const PLOTTED: [&str; 10] = [
    "with 1 mana: []",
    "with 2 mana: [\"PLOT\"]",
    "stack 0, mana 0: exile",
    "face down: false",
    "the same turn: []",
    "the other turn: []",
    "later with 0 mana: [\"PLOT\"]",
    "later with 1 mana: [\"PLOT\"]",
    "stack 1, mana 1",
    "4/9 test.probe face up, ward: false",
];
fn foretell(params: &Value, hook: Hook) -> Vec<String> {
    set_aside("FORETELL", [2, 3], params, hook)
}
const FORETOLD: [&str; 10] = [
    "with 1 mana: []",
    "with 2 mana: [\"FORETELL\"]",
    "stack 0, mana 0: exile",
    "face down: true",
    "the same turn: []",
    "the other turn: []",
    "later with 2 mana: []",
    "later with 3 mana: [\"FORETELL\"]",
    "stack 1, mana 0",
    "4/9 test.probe face up, ward: false",
];

/// REQ-DSL-014, CR 702.170a, 702.170b, 702.170d, 116.2k: plot with a string cost: exiled for that
/// cost and cast without paying in a later turn of its owner, not before.
#[test]
fn req_dsl_014_plot_string_cost() {
    let [string, _, long] = forms("{2}");
    assert_forms(&plot, &long, &[string], &PLOTTED);
}
/// REQ-DSL-014, CR 702.170a, 702.170d: the same for one cost that is not in a list.
#[test]
fn req_dsl_014_plot_object_cost() {
    let [_, object, long] = forms("{2}");
    assert_forms(&plot, &long, &[object], &PLOTTED);
}
/// REQ-DSL-014, REQ-CORE-004, CR 702.143a, 116.2h: foretell with a string cost: exiled face down
/// for {2} and cast for its foretell cost in a later turn, not before.
#[test]
fn req_dsl_014_foretell_string_cost() {
    let [string, _, long] = forms("{3}");
    assert_forms(&foretell, &long, &[string], &FORETOLD);
}

// ---------------------------------------------------------------------------------------------
// Grants.

/// REQ-DSL-014, CR 113.1a: a grant of one of these keywords to a card in hand, in exile or on the
/// battlefield looks the same in both forms: the keyword is listed once, and the same actions are
/// offered. (What the engine offers for a granted one is not asserted here.)
#[test]
fn req_dsl_014_granted_special_action_keywords_look_the_same() {
    for word in ["MORPH", "DISGUISE", "SUSPEND", "PLOT", "FORETELL"] {
        let mut seen = vec![];
        let [string, single, list] = forms("{2}");
        let all = if matches!(word, "MORPH" | "SUSPEND") {
            [single, string, list]
        } else {
            [list, string, single]
        };
        for mut params in all {
            if word == "SUSPEND" {
                params["n"] = json!(2);
            }
            let mut lines = vec![];
            for zone in ["HAND", "EXILE", "BATTLEFIELD"] {
                let everyone = within(zone, has_type("Creature"));
                let grant = for_good(everyone, add_keyword(word, &params));
                let mut t = open_game(vec![creature(PROBE, 4), console(&[("grant", grant)])]);
                let it = match zone {
                    "HAND" => in_hand(&mut t, PROBE),
                    "EXILE" => put(&mut t, PROBE, fineprint_core::zones::ZoneId::Exile, P1),
                    _ => field(&mut t, PROBE),
                };
                let c = field(&mut t, CONSOLE);
                activate(&mut t, c, "grant");
                complete(&mut t);
                pool(&mut t, units(9, &[]));
                assert!(has(&t, it, word), "{word} {zone} {params}: not granted");
                let abilities = object_abilities(&t, it);
                note!(lines, "{zone} {abilities} {:?}", actions(&t));
                if zone == "EXILE" {
                    // The next upkeep of its owner is over.
                    main_phase(&mut t, 3);
                    note!(lines, "{zone} {} {:?}", place(&t), actions(&t));
                }
            }
            seen.push(lines);
        }
        assert_eq!(seen[1], seen[0], "{word}: the string cost");
        assert_eq!(seen[2], seen[0], "{word}: the other form");
    }
}
fn object_abilities(t: &Table, id: ObjectId) -> Value {
    object(t, id)["evaluatedCharacteristics"]["abilities"].clone()
}

// ---------------------------------------------------------------------------------------------
// Determinism.

/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.37a, 702.37e: a match with a string cost of
/// morph is the same in a second run, after a restore between all steps and in a replay.
#[test]
fn req_dsl_014_morph_is_deterministic() {
    turned_is_deterministic("MORPH", false);
}
/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.168a, 702.168d: the same for disguise.
#[test]
fn req_dsl_014_disguise_is_deterministic() {
    turned_is_deterministic("DISGUISE", true);
}
fn turned_is_deterministic(word: &str, ward: bool) {
    let [string, object, list] = forms("{2}");
    let long = if ward { &list } else { &object };
    let steps = turned_steps(word, ward);
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    assert_deterministic(&|p, h| turned(word, p, h), [long, &string], &steps);
}
/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.62a: the same for suspend.
#[test]
fn req_dsl_014_suspend_is_deterministic() {
    let [long, string] = [suspended(one("{2}")), suspended(json!("{2}"))];
    assert_deterministic(&suspend, [&long, &string], &SUSPENDED);
}
/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.143a, 702.170a: the same for plot and foretell.
#[test]
fn req_dsl_014_plot_and_foretell_are_deterministic() {
    let [string, _, long] = forms("{2}");
    assert_deterministic(&plot, [&long, &string], &PLOTTED);
    let [string, _, long] = forms("{3}");
    assert_deterministic(&foretell, [&long, &string], &FORETOLD);
}
