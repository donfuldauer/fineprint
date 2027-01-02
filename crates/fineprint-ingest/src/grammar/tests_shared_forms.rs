// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sentences with a player as their subject or object, and spells whose lines go on from each other.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000094", "name":"Synthetic Probe",
        "layout":"normal","type_line":type_line,"oracle_text":text,"mana_cost":"{X}{2}",
    });
    if type_line == "Creature" {
        raw["power"] = json!("2");
        raw["toughness"] = json!("2");
    }
    Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap())
}

/// The abilities of each line of a card that is read fully.
fn read(type_line: &str, text: &str) -> Vec<Value> {
    let card = parse(type_line, text);
    assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
    card.abilities[0]
        .iter()
        .map(|line| serde_json::to_value(&line.ast).unwrap())
        .collect()
}

fn refuses(type_line: &str, text: &str) {
    assert!(!parse(type_line, text).fully_parsed(), "{text}");
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

/// REQ-ING-005. CR 101.4, 608.2c. Both players do the same, the controller first.
#[test]
fn req_ing_005_a_player_and_another_each_do_the_same() {
    let lines = read("Sorcery", "You and target opponent each draw two cards.");
    let spell = &lines[0][0];
    assert_eq!(spell["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        spell["effect"],
        json!([{"op":"DRAW","player":me(),"count":{"LITERAL":2}},
            {"op":"DRAW","player":{"ref":"TARGET","slot":0},"count":{"LITERAL":2}}])
    );
    let lines = read(
        "Creature",
        "Whenever this creature deals combat damage to a player, you and that player each lose that much life.",
    );
    let effect = &lines[0][0]["effect"];
    assert_eq!(effect[0]["player"], me());
    assert_ne!(effect[1]["player"], me());
    assert_eq!(effect[0]["amount"], effect[1]["amount"]);
    refuses(
        "Sorcery",
        "You and target opponent each draw two cards unless you pay {1}.",
    );
}

/// REQ-ING-005, REQ-LAYER-003. CR 119.7, 119.8, 611.2a, 702.11c, 702.16b, 702.18a. What a player has
/// for a while or as long as a permanent stays.
#[test]
fn req_ing_005_a_player_gains_protection_and_a_fixed_life_total() {
    let lines = read(
        "Sorcery",
        "Until your next turn, your life total can't change and you gain protection from everything.",
    );
    let step = &lines[0][0]["effect"][0];
    assert_eq!(step["duration"], json!({"kind":"UNTIL_YOUR_NEXT_TURN"}));
    let kinds: Vec<_> = step["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "LIFE_RULE",
            "LIFE_RULE",
            "TARGETING_RULE",
            "SBA_RULE",
            "DAMAGE_RULE"
        ]
    );
    let lines = read(
        "Sorcery",
        "Until end of turn, your life total can't change, and artifacts you control gain hexproof and vigilance.",
    );
    let effect = lines[0][0]["effect"].as_array().unwrap();
    assert_eq!(effect.len(), 2);
    for step in effect {
        assert_eq!(step["duration"], json!({"kind":"UNTIL_END_OF_TURN"}));
    }
    let lines = read("Creature", "Your life total can't change.");
    assert_eq!(lines[0][0]["effects"].as_array().unwrap().len(), 2);
    // Without a duration it is never an effect of the spell.
    let lines = read("Sorcery", "Your life total can't change.");
    assert_eq!(lines[0][0]["kind"], "STATIC");
    refuses(
        "Sorcery",
        "Until your next turn, you gain protection from everything except lands.",
    );
}

/// REQ-ING-005. CR 704.5j. The rule stops for the stated permanents only.
#[test]
fn req_ing_005_the_legend_rule_does_not_apply_to_a_group() {
    let effect = |group: &str| {
        read(
            "Creature",
            &format!("The \"legend rule\" doesn't apply to {group}."),
        )[0][0]["effects"][0]
            .clone()
    };
    let all = effect("permanents you control");
    assert_eq!(all["rule"], "NO_LEGEND_RULE");
    let tokens = effect("creature tokens you control");
    assert_eq!(tokens["kind"], "SBA_RULE");
    assert_ne!(all["objects"], tokens["objects"]);
    refuses("Creature", "The \"legend rule\" doesn't apply.");
}

/// REQ-ING-005, REQ-EVENT-001. CR 119.3, 614.1a.
#[test]
fn req_ing_005_an_opponent_loses_another_amount_of_life() {
    let rule = |text: &str| read("Enchantment", text)[0][0].clone();
    for (text, set) in [
        (
            "they lose twice that much life instead",
            json!({"multiply":2}),
        ),
        (
            "they lose three times that much life instead",
            json!({"multiply":3}),
        ),
        ("they lose that much life plus 1 instead", json!({"add":1})),
    ] {
        let always = rule(&format!("If an opponent would lose life, {text}."));
        assert_eq!(always["match"]["event"], "LIFE_LOST");
        assert_eq!(always["match"]["affected"], json!({"ref":"EACH_OPPONENT"}));
        assert_eq!(always["replaceWith"][0]["set"], set, "{text}");
        assert!(always.get("condition").is_none());
        let mine = rule(&format!(
            "If an opponent would lose life during your turn, {text}."
        ));
        assert_eq!(
            mine["condition"]["lhs"],
            json!({"MEMORY":"turn.controllerActive"})
        );
    }
}

/// REQ-ING-005. CR 505.1a, 603.7. The next main phase is whichever comes first.
#[test]
fn req_ing_005_the_next_main_phase_is_not_only_the_first_one() {
    let lines = read(
        "Sorcery",
        "At the beginning of your next main phase, draw a card.",
    );
    assert_eq!(
        lines[0][0]["effect"][0]["trigger"],
        json!({"mode":"PHASE_STEP","step":"MAIN","whose":me()})
    );
}

/// REQ-ING-005. CR 701.23a. The player picks the zones; only a searched library is shuffled.
#[test]
fn req_ing_005_library_or_graveyard_or_both() {
    let lines = read(
        "Sorcery",
        "Search your library and/or graveyard for an artifact card with mana value X or less and put it onto the battlefield. If you search your library this way, shuffle.",
    );
    let text = lines[0].to_string();
    for zone in ["library", "graveyard", "both"] {
        assert!(
            text.contains(&format!("\"id\":\"{zone}\"")),
            "{zone}: {text}"
        );
    }
    assert_eq!(text.matches("\"SHUFFLE\"").count(), 2);
}

/// REQ-ING-005. CR 608.2c. "That creature" in a later line is what the line before names.
#[test]
fn req_ing_005_a_later_line_goes_on_from_the_line_before() {
    let lines = read(
        "Instant",
        "Target creature gets +2/+2 until end of turn.\nFerocious — That creature also gains flying until end of turn if you control a creature with power 5 or greater.",
    );
    assert_eq!(lines[0][0]["targets"].as_array().unwrap().len(), 1);
    let more = &lines[1][0];
    assert!(more.get("targets").is_none());
    assert_eq!(more["abilityWord"], "Ferocious");
    let start = |ability: &Value| ability["textSpan"][0].as_u64().unwrap();
    assert!(start(&lines[0][0]) < start(more));
    assert_eq!(more["effect"].as_array().unwrap().len(), 1);
    assert!(
        more.to_string()
            .contains("\"affected\":{\"ref\":\"TARGET\",\"slot\":0}")
    );
    // A permanent has no such lines, and a line without an earlier target has nothing to name.
    refuses(
        "Creature",
        "When this creature enters, target creature gets +2/+2 until end of turn.\nThat creature gains trample until end of turn.",
    );
    refuses(
        "Instant",
        "Draw a card.\nThat creature gains trample until end of turn.",
    );
}

/// REQ-ING-009. CR 115.3, 601.2c. A target that the controller of an earlier target has to control
/// is a relation between the two slots, which a match checks as they are chosen.
#[test]
fn req_ing_009_target_that_the_same_player_controls() {
    for (text, previous) in [
        (
            "Target artifact creature an opponent controls deals damage equal to its power to another target creature that player controls.",
            json!({"different":true,"sameController":true}),
        ),
        (
            "Target player discards a card. Tap up to three target creatures that player controls.",
            json!("SAME_CONTROLLER"),
        ),
    ] {
        let lines = read("Sorcery", text);
        let slot = &lines[0][0]["targets"][1];
        assert_eq!(slot["previous"], previous, "{text}");
        assert!(!slot["selector"].to_string().contains("TARGET"), "{slot}");
    }
}

/// REQ-ING-005. CR 608.2. A spell is not among the creatures that it names, so its "other" is
/// other than its target, than the target that deals the damage, or than its new tokens.
#[test]
fn req_ing_005_other_in_a_spell_is_other_than_what_it_named() {
    let not_target = json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"TARGET","slot":0}});
    for text in [
        "Choose target creature you control. It deals damage equal to its power to each other creature. You gain 2 life.",
        "Put a charge counter on target creature you control. Other creatures you control get +0/+3 until end of turn.",
        "Put a charge counter on target creature you control.\nOther creatures you control get +0/+3 until end of turn.",
    ] {
        let abilities = read("Instant", text);
        let last = abilities.last().unwrap();
        let found = last[0]["effect"].to_string();
        assert!(found.contains(&not_target.to_string()), "{text}: {found}");
        let own = json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}});
        assert!(!found.contains(&own.to_string()), "{text}: {found}");
    }
    let tokens = read(
        "Sorcery",
        "Create two 1/1 white Soldier creature tokens. Destroy all other creatures.",
    );
    let key = &tokens[0][0]["effect"][0]["modifiers"]["rememberAs"];
    assert!(key.is_string(), "{tokens:?}");
    assert!(
        tokens[0][0]["effect"][1]["objects"].to_string().contains(
            &json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"REMEMBERED","key":key}})
                .to_string()
        ),
        "{tokens:?}"
    );
    let second = read(
        "Instant",
        "Put a charge counter on target creature you control. It deals damage equal to its power to up to one other target creature.",
    );
    assert_eq!(
        second[0][0]["targets"][1]["previous"], "DIFFERENT",
        "{second:?}"
    );
    assert!(!second[0][0]["targets"][1].to_string().contains("SELF"));
    // A second target without its own exclusion is left as it was read.
    let pair = read(
        "Instant",
        "Target creature you control fights another target creature.",
    );
    assert_eq!(
        pair[0][0]["targets"][1]["previous"], "DIFFERENT",
        "{pair:?}"
    );
    // A permanent's own "other" stays other than itself.
    let own = read(
        "Creature",
        "When this creature enters, it deals 7 damage to each other creature.",
    );
    assert!(
        own[0][0]["effect"]
            .to_string()
            .contains(r#""ref":"SELF"}}"#),
        "{own:?}"
    );
    // With nothing named before it, "other" leaves out only the spell.
    read(
        "Instant",
        "Other creatures you control gain first strike until end of turn.",
    );
    // Nothing says what these are other than.
    let card = parse(
        "Sorcery",
        "Goblins you control get +3/+0 until end of turn. Other creatures you control get +0/+3 until end of turn.",
    );
    assert!(!card.fully_parsed(), "{:?}", card.abilities);
}

/// REQ-ING-005. CR 107.3i. Both instructions joined by "and" get the X that the line defines.
#[test]
fn req_ing_005_a_defined_x_reaches_both_joined_instructions() {
    let line = read(
        "Sorcery",
        "Create three 1/1 red Goblin creature tokens. Put X charge counters on each of them and you gain X life, where X is the number of colors of mana spent to cast this spell.",
    );
    let repeat = &line[0][0]["effect"][1];
    assert!(repeat["withX"].is_object(), "{line:?}");
    assert_eq!(repeat["body"][0]["op"], "PUT_COUNTERS");
    assert_eq!(repeat["body"][1]["op"], "GAIN_LIFE");
}
