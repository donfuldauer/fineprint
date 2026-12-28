// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn record(text: &str) -> NormalizedCardRecord {
    normalize_card(&json!({
        "oracle_id":"00000000-0000-0000-0000-000000000091", "name":"Synthetic Probe",
        "layout":"normal","type_line":"Sorcery","mana_cost":"{1}","oracle_text":text,
    }))
    .unwrap()
}

fn parse(text: &str) -> ParsedCard {
    Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&record(text))
}

/// REQ-ING-006. Pin whole typed ASTs, including slot order and duration, not only opcodes.
#[test]
fn synthetic_corpus_snapshots() {
    let corpus: Value = serde_json::from_str(include_str!("corpus.json")).unwrap();
    for case in corpus.as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let card = parse(text);
        let line = &card.abilities[0][0];
        assert!(
            card.fully_parsed(),
            "{text} -> {line:?}, {:?}",
            card.keywords
        );
        assert_eq!(line.confidence, 100);
        assert_eq!(
            serde_json::to_value(&line.ast).unwrap(),
            case["ast"],
            "{text}"
        );
    }
}

/// REQ-ING-000, REQ-NFR-005. Provenance and keyword integration across faces.
#[test]
fn stage_pipeline() {
    let mut input = record("Flying, haste\nWhen Synthetic Probe enters, draw a card. (Reminder)");
    let mut other = input.faces[0].clone();
    other.rules_text = Some("Target creature gets +2/−1 until end of turn.".into());
    input.faces.push(other);
    input.keywords = vec!["Haste".into(), "Flying".into()];
    let config = TokenizerConfig::default();
    let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let card = parser.parse(&input);
    assert_eq!(card, parser.parse(&input));
    assert!(card.fully_parsed(), "{card:?}");
    assert_eq!(card.source.rules_text_hash, input.rules_text_hash);
    assert_eq!(card.source.origin, Origin::Parser);
    assert_eq!(card.source.verified_by, None);
    assert!(
        card.source
            .parser_version
            .unwrap()
            .ends_with(&format!("grammar/{GRAMMAR_VERSION}"))
    );
    assert_eq!(card.abilities[0][0].ast.len(), 2);
    assert_eq!(card.abilities[0][0].ast[0].kind(), "KEYWORD");
    assert!(card.keywords.warnings.is_empty());
    assert_eq!(card.abilities[0][1].ast[0].kind(), "TRIGGERED");
    assert_eq!(card.abilities[1][0].ast[0].base().ability_id, "f1a0");
}

/// REQ-ING-006: never silently discard a modifier, an entire clause or a mode.
#[test]
fn partial_lines_are_not_effects() {
    for text in [
        "Draw three cards unless an unknown condition holds.",
        "Draw a card. Fold the synthetic sample.",
        "When this creature dies, draw a card, then fold.",
        "Create a 1/2 red Nontype creature token.",
        "Create an Invented token.",
        "Choose one —\n• Draw a card.\n• Destroy an unknown target.",
        "I — You gain 2 life.",
        "Destroy target creature if it is red.",
        "Draw 4294967296 cards.",
        "Draw a card. Draw a card..",
        "When another unknown object dies, you gain 3 life.",
        "Ward — Unknown cost",
        "Ward — Draw a card.",
        "Target creature gets +4294967295/+2 until end of turn.",
    ] {
        let card = parse(text);
        assert!(!card.fully_parsed(), "{text}");
        let line = &card.abilities[0][0];
        assert_eq!(line.residue, text);
        assert_eq!(line.confidence, 0);
        assert!(line.ast.is_empty());
    }
}

/// REQ-ING-006. Unknown external keywords, structured input and truncation block the card.
#[test]
fn no_silent_loss() {
    let mut input = record("Draw a card.");
    input.keywords.push("Unknown mechanic".into());
    let config = TokenizerConfig::default();
    let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    assert!(!parser.parse(&input).fully_parsed());
    assert!(!parse("LEVEL 3+\nDraw a card.").fully_parsed());
    let huge = format!(
        "Draw a card.{}Unknown",
        " ".repeat(crate::tokenize::MAX_TEXT_BYTES)
    );
    let card = parse(&huge);
    assert!(!card.fully_parsed());
    assert!(card.abilities[0][0].ast.is_empty());
    assert!(parse("").fully_parsed());
    assert_eq!(
        parse("When ~ dies, you gain 3 life.").abilities,
        parse("When this creature dies, you gain 3 life.").abilities
    );
    let marked = parse("Flying, haste\nWhen ~ dies, draw a card.");
    assert_eq!(marked.abilities[0][0].ast[1].base().text_span, Some((0, 0)));
    assert_eq!(marked.abilities[0][1].ast[0].base().text_span, Some((1, 3)));
}

/// REQ-ING-006, R12: bounded byte corpus, including malformed UTF-8 and valid prefixes.
#[test]
fn random_inputs_round_trip_or_retain_residue() {
    let mut seed = 0x7280_923a_1234_1ded_u64;
    let config = TokenizerConfig::default();
    let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let mut input = record("");
    for n in 0..512 {
        let bytes: Vec<u8> = (0..n % 128)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect();
        input.faces[0].rules_text =
            Some(format!("Draw a card.{}", String::from_utf8_lossy(&bytes)));
        for a in parser.parse(&input).abilities.into_iter().flatten() {
            assert_eq!(a.ast.is_empty(), !a.residue.is_empty());
            for node in a.ast {
                assert_eq!(
                    serde_json::from_value::<AbilityAST>(serde_json::to_value(&node).unwrap())
                        .unwrap(),
                    node
                );
            }
        }
    }
}

fn snapshot(text: &str) -> Value {
    let card = parse(text);
    assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
    serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap()
}

fn reject(lines: &[&str]) {
    for text in lines {
        let card = parse(text);
        assert!(!card.fully_parsed(), "{text}");
        assert!(!card.abilities[0][0].residue.is_empty());
    }
}

/// REQ-ING-006: exact targeting cardinality, type, controller and set semantics.
#[test]
fn selection_snapshots() {
    let bounded = snapshot("Exile up to two target nonland permanents an opponent controls.");
    assert_eq!(
        bounded["targets"],
        json!([{"slot":0,"min":0,"max":2,"selector":{
        "zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
        {"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}},
        {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}}])
    );
    let other = snapshot("Destroy another target tapped creature you control.");
    assert_eq!(
        other["targets"][0]["selector"]["conditions"],
        json!([
        {"pred":"IS_CREATURE"},{"pred":"TAPPED"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}])
    );
    for text in ["Destroy each artifact.", "Destroy all artifacts."] {
        let mass = snapshot(text);
        assert!(mass.get("targets").is_none());
        assert_eq!(
            mass["effect"][0]["objects"],
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}})
        );
    }
    assert_eq!(
        snapshot("Each opponent loses 1 life.")["effect"][0]["player"],
        json!({"ref":"EACH_OPPONENT"})
    );
    assert_eq!(
        snapshot("Each player draws a card.")["effect"][0]["player"],
        json!({"players":"ALL_PLAYERS"})
    );
    reject(&[
        "Destroy each.",
        "Destroy up to zero target creature.",
        "Exile another creature.",
        "Destroy up to 0 target lands.",
        "Destroy target creature you own.",
    ]);
}

/// REQ-ING-006: intervening conditions, event grouping and one-shot scheduling.
#[test]
fn trigger_snapshots() {
    let grouped = snapshot("Whenever one or more other creatures you control die, draw a card.");
    assert_eq!(
        grouped["trigger"],
        json!({"mode":"EVENT","event":{"kind":"DIES","batch":"ONE_OR_MORE",
        "subject":{"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]}}})
    );
    let beginning =
        snapshot("At the beginning of your upkeep, if you control an artifact, you gain 2 life.");
    assert_eq!(
        beginning["trigger"],
        json!({"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER"}})
    );
    assert_eq!(
        beginning["interveningIf"],
        json!({"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}})
    );
    assert_eq!(
        snapshot("Whenever another creature enters, draw a card.")["trigger"]["event"]["kind"],
        "ENTERS"
    );
    let delayed = snapshot("Draw a card. At the beginning of the next end step, you lose 2 life.");
    assert_eq!(
        delayed["effect"][1],
        json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
        "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
        "effect":[{"op":"LOSE_LIFE","amount":{"LITERAL":2},"player":{"ref":"CONTROLLER"}}]})
    );
    reject(&[
        "Whenever a creature dies, if unknown, draw two cards.",
        "At the beginning of the next end step, exile target creature.",
        "When this creature attacks unless it is red, draw two cards.",
    ]);
}

/// REQ-ING-006: typed costs, timing, predicates, bounded activations, loyalty and mana.
#[test]
fn activated_snapshots() {
    let a = snapshot(
        "{1}{U}, {T}, Pay 2 life, Sacrifice another artifact: Draw two cards. Activate only as a sorcery. Activate only once each turn.",
    );
    assert_eq!(
        a["cost"],
        json!([{"cost":"PAY_MANA","mana":"{1}{U}"},{"cost":"TAP_SOURCE"},
        {"cost":"PAY_LIFE","amount":{"LITERAL":2}},
        {"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]},"count":{"LITERAL":1}}])
    );
    assert_eq!(a["limits"], json!([{"perTurn":1}]));
    assert_eq!(a["timing"], "SORCERY");
    let conditional = snapshot(
        "Discard a card, Sacrifice this creature: You gain 3 life. Activate only if you control a land.",
    );
    assert_eq!(conditional["activateOnlyIf"]["pred"], "CONTROLS");
    let loyalty = snapshot("−2: Exile target creature.");
    assert_eq!(
        loyalty["cost"],
        json!([{"cost":"LOYALTY","delta":{"LITERAL":-2}}])
    );
    assert_eq!(loyalty["isLoyalty"], true);
    let mana = parse("{T}: Add {G}.");
    assert!(mana.fully_parsed());
    let parsed = &mana.abilities[0][0];
    assert!(parsed.residue.is_empty());
    assert_eq!(parsed.required_native, ["native.mana.add"]);
    let node = serde_json::to_value(&parsed.ast[0]).unwrap();
    assert_eq!(node["isManaAbility"], true);
    assert_eq!(node["effect"][0]["params"]["mana"], "{G}");
    reject(&[
        "{invalid}: Draw a card.",
        "{T}: Add {unknown}.",
        "{T}: Draw a card. Activate twice.",
        "{T}: Draw a card. Activate only as a sorcery. Activate only during combat.",
    ]);
}

/// REQ-ING-006: static permissions, prohibitions, costs, grants and gating.
#[test]
fn static_snapshots() {
    let rule = snapshot("This creature can’t attack.");
    assert_eq!(
        rule["effects"][0],
        json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":{"ref":"SELF"},"rule":"CANT_ATTACK"})
    );
    assert_eq!(
        snapshot("Creatures your opponents control can't block.")["effects"][0]["kind"],
        "BLOCK_RESTRICTION"
    );
    assert_eq!(
        snapshot("You may cast creature spells as though they had flash.")["effects"][0],
        json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","timing":"INSTANT",
        "objects":{"zones":["STACK"],"pred":"IS_CREATURE"},"player":{"ref":"CONTROLLER"}})
    );
    let cost = snapshot("Artifact spells you cast cost {2} less to cast.");
    assert_eq!(cost["effects"][0]["kind"], "COST_REDUCTION");
    assert_eq!(cost["effects"][0]["genericAmount"], json!({"LITERAL":2}));
    assert_eq!(
        snapshot("Spells cost {1} more to cast.")["effects"][0]["kind"],
        "COST_INCREASE"
    );
    let bonus = snapshot("As long as you control a land, other creatures you control get +1/+2.");
    assert_eq!(bonus["condition"]["pred"], "CONTROLS");
    assert_eq!(
        bonus["effects"][0]["modification"],
        json!({"op":"MODIFY_PT","power":1,"toughness":2})
    );
    let grant = snapshot("Creatures you control have first strike.");
    assert_eq!(
        grant["effects"][0]["modification"],
        json!({"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","abilityId":"f0a0.grant","keyword":"FIRST_STRIKE"}})
    );
    reject(&[
        "Creatures you control have unknown.",
        "This creature can't block unless it is tapped.",
        "Spells cost {X} more to cast.",
    ]);
}

/// REQ-ING-006: modifications keep event matching distinct from new instructions.
#[test]
fn replacement_snapshots() {
    let redirect = snapshot("If a creature would die, exile it instead.");
    assert_eq!(
        redirect["match"],
        json!({"event":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"},"affected":{"pred":"IS_CREATURE"}})
    );
    assert_eq!(
        redirect["replaceWith"],
        json!([{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}])
    );
    let draw = snapshot("If you would draw a card, you gain 2 life instead.");
    assert_eq!(
        draw["replaceWith"],
        json!([{"op":"INSTEAD","instructions":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}])
    );
    let choice = snapshot("As this creature enters, choose a creature type.");
    assert_eq!(
        choice["replaceWith"],
        json!([{"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE"},"store":"chosenType"}])
    );
    assert_eq!(
        snapshot("This creature enters with two +1/+1 counters on it.")["replaceWith"],
        json!([{"op":"MODIFY_EVENT","set":{"counterCount":2,"counterKind":"+1/+1"}}])
    );
    assert_eq!(
        snapshot("Prevent all damage that would be dealt to you.")["replaceWith"],
        json!([{"op":"PREVENT"}])
    );
    let shield = snapshot(
        "Prevent the next 3 combat damage that would be dealt to target creature this turn.",
    );
    assert_eq!(
        shield["effect"][0],
        json!({"op":"PREVENT","recipients":{"ref":"TARGET","slot":0},"combatOnly":true,
        "amount":{"LITERAL":3},"duration":{"kind":"UNTIL_END_OF_TURN"}})
    );
    reject(&[
        "If you would draw a card, exile target creature instead.",
        "Prevent all damage that would be dealt to you next turn.",
        "This creature enters with three counters on it.",
    ]);
}

/// REQ-ING-006: mode-local slots, additional payments, choices, X and durations.
#[test]
fn modal_snapshots() {
    let modal = snapshot("Choose one —\n• Draw a card.\n• Destroy target land.");
    assert_eq!(modal["modes"]["min"], 1);
    assert_eq!(modal["modes"]["max"], 1);
    assert_eq!(modal["modes"]["modes"][1]["targets"][0]["slot"], 0);
    let two = snapshot(
        "Choose two —\n• Destroy target creature.\n• Exile target land.\n• You gain 3 life.",
    );
    assert_eq!(two["modes"]["max"], 2);
    assert_eq!(
        two["modes"]["modes"][1]["effect"][0]["objects"],
        json!({"ref":"TARGET","slot":1})
    );
    let spree = parse("Spree\n• + {U} — Draw a card.\n• + {2}{W} — Exile target creature.");
    let line = &spree.abilities[0][0];
    assert!(line.residue.is_empty(), "{line:?}");
    assert_eq!(line.ast.len(), 2);
    assert_eq!(
        serde_json::to_value(&line.mode_costs["f0a0.m1"]).unwrap(),
        json!({"cost":"PAY_MANA","mana":"{2}{W}"})
    );
    assert!(!spree.fully_parsed());
    let x = snapshot("{X}{U}: Draw X cards.");
    assert_eq!(x["cost"][0]["mana"], "{X}{U}");
    assert_eq!(x["effect"][0]["count"], "X");
    let conditional = snapshot("You may draw a card. If you do, you gain 1 life.");
    assert_eq!(conditional["effect"][0]["op"], "MAY");
    assert_eq!(conditional["effect"][0]["body"][1]["op"], "GAIN_LIFE");
    let duration = snapshot("Target creature gets +1/+1 for as long as you control a land.");
    assert_eq!(duration["effect"][0]["duration"]["kind"], "FOR_AS_LONG_AS");
    assert_eq!(
        snapshot("Target creature gets +1/+0 until your next turn.")["effect"][0]["duration"]["kind"],
        "UNTIL_YOUR_NEXT_TURN"
    );
    for (text, kind) in [
        ("Choose a color.", "COLOR"),
        ("Choose a creature type.", "CREATURE_TYPE"),
        ("Name a card.", "CARD_NAME"),
    ] {
        let card = parse(text);
        let node = &card.abilities[0][0];
        assert!(node.residue.is_empty());
        assert_eq!(node.required_native, ["native.choice.store"]);
        assert_eq!(
            serde_json::to_value(&node.ast[0]).unwrap()["effect"][0]["params"]["choice"]["kind"],
            kind
        );
        assert!(!card.fully_parsed());
    }
    reject(&[
        "Spree\n• + {U} — Draw a card.\n• Destroy target creature.",
        "Choose two —\n• Draw a card.",
        "You may draw a card. If you do, exile target land.",
        "Target creature gets +1/+1 until it folds.",
        "Choose a dubious type.",
    ]);
}

/// REQ-ING-006. A replacement changes the entry event, not the permanent afterwards.
#[test]
fn entry_and_attachment_effects() {
    for text in [
        "This land enters tapped.",
        "This artifact enters the battlefield tapped.",
    ] {
        let node = snapshot(text);
        assert_eq!(
            node["match"],
            json!({"event":"ENTERS","affected":{"ref":"SELF"}})
        );
        assert_eq!(
            node["replaceWith"],
            json!([{"op":"MODIFY_EVENT","set":{"tapped":true}}])
        );
    }
    let aura = snapshot("Enchanted creature gets -2/-3.");
    assert_eq!(aura["effects"][0]["affected"]["ref"], "ENCHANTED");
    assert_eq!(aura["effects"][0]["modification"]["toughness"], -3);
    let equipment = snapshot("Equipped creature gets +1/+3 and has flying.");
    for index in 0..2 {
        assert_eq!(equipment["effects"][index]["affected"]["ref"], "EQUIPPED");
    }
    assert_eq!(
        equipment["effects"][1]["modification"]["ability"]["keyword"],
        "FLYING"
    );
    reject(&[
        "This land enters tapped unless you control a creature.",
        "Equipped creature gets +1/+1 and has unknown.",
    ]);
}

/// REQ-ING-006. Effects shared by triggers, activations and optional spell instructions.
#[test]
fn ordered_effects_preserve_choices_and_target_slots() {
    let ability = snapshot("When this creature enters, draw three cards, then discard two cards.");
    assert_eq!(ability["kind"], "TRIGGERED");
    assert_eq!(
        ability["effect"],
        json!([
            {"op":"DRAW","count":{"LITERAL":3},"player":{"ref":"CONTROLLER"}},
            {"op":"DISCARD","count":{"LITERAL":2},"player":{"ref":"CONTROLLER"}}
        ])
    );
    let optional =
        snapshot("At the beginning of your upkeep, you may tap target artifact or enchantment.");
    assert_eq!(optional["effect"][0]["op"], "MAY");
    assert_eq!(
        optional["effect"][0]["body"][0],
        json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}})
    );
    assert_eq!(optional["targets"][0]["selector"]["op"], "OR");
    let untap = snapshot("{2}, {T}: Untap target creature with flying.");
    assert_eq!(untap["effect"][0]["action"], "UNTAP");
    assert_eq!(
        untap["targets"][0]["selector"]["conditions"][1],
        json!({"pred":"HAS_KEYWORD","keyword":"FLYING"})
    );
    let mill = snapshot("Target opponent mills six cards.");
    assert_eq!(mill["effect"][0]["op"], "MILL");
    assert_eq!(
        mill["targets"][0]["selector"]["conditions"][1],
        json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})
    );
    let scry = snapshot("When this creature enters, scry 3, then draw a card.");
    assert_eq!(scry["effect"][0]["op"], "REMEMBER");
    assert_eq!(scry["effect"][3]["op"], "DRAW");
    assert_eq!(
        snapshot("Surveil 2. Draw a card.")["effect"][4]["op"],
        "DRAW"
    );
    let modal = snapshot("Choose one or both —\n• You may discard a card.\n• Tap target creature.");
    assert_eq!(modal["modes"]["max"], 2);
    assert_eq!(modal["modes"]["min"], 1);
    assert_eq!(modal["modes"]["modes"][0]["effect"][0]["op"], "MAY");
    reject(&[
        "Draw a card, then fold a card.",
        "Draw a card, then discard two cards at random.",
        "You may sacrifice a creature. If you do, draw two cards.",
        "Tap or untap target creature.",
        "Tap target creature without an ability.",
        "Choose one or both —\n• Draw a card.\n• Draw two cards.\n• Draw three cards.",
    ]);
}

/// REQ-ING-006. Explicit zone, owner, restrictions and optional counters.
#[test]
fn movement_and_countering_snapshots() {
    let counter = snapshot("Counter target spell unless its controller pays {3}.");
    assert_eq!(
        counter["effect"][0],
        json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"unless":[{"cost":"PAY_MANA","mana":"{3}"}]})
    );
    assert_eq!(
        counter["targets"][0]["selector"],
        json!({"zones":["STACK"],"pred":"IS_CARD_OR_TOKEN"})
    );
    assert_eq!(
        snapshot("Counter target instant or sorcery spell.")["targets"][0]["selector"]["op"],
        "OR"
    );
    assert_eq!(
        snapshot("Counter target noncreature spell.")["targets"][0]["selector"]["op"],
        "NOT"
    );
    let bounce = snapshot("Return target tapped creature to its owner's hand.");
    assert_eq!(
        bounce["targets"][0]["selector"]["zones"],
        json!(["BATTLEFIELD"])
    );
    assert_eq!(bounce["effect"][0]["toZone"], "HAND");
    let recover = snapshot("Return target creature card from your graveyard to your hand.");
    assert_eq!(
        recover["targets"][0]["selector"],
        json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},{"pred":"IS_CREATURE"}]})
    );
    let wipe = snapshot("Destroy all artifacts. They can't be regenerated.");
    assert_eq!(wipe["effect"][0]["noRegeneration"], true);
    assert_eq!(
        snapshot("{2}: Regenerate this creature.")["effect"][0],
        json!({"op":"REGENERATE","objects":{"ref":"SELF"}})
    );
    let sacrifice = snapshot("Each player sacrifices an artifact.");
    assert_eq!(sacrifice["effect"][0]["op"], "SACRIFICE");
    assert_eq!(sacrifice["effect"][0]["player"]["players"], "ALL_PLAYERS");
    assert_eq!(
        snapshot("Sacrifice this creature.")["effect"][0]["selector"]["ref"],
        "SELF"
    );
    let mana = snapshot("Add {R}{G}{G}.");
    assert_eq!(mana["effect"][0]["params"]["mana"], "{R}{G}{G}");
    assert_eq!(mana["kind"], "SPELL");
    assert_eq!(snapshot("{T}: Add {C}{C}.")["isManaAbility"], true);
    reject(&[
        "Counter target land spell.",
        "Counter target spell unless its controller pays {QW}.",
        "Return target card from an opponent's graveyard to your hand.",
        "Add {W}{S}.",
        "Add {U}. Spend this mana only on instants.",
    ]);
}

/// REQ-ING-006. Compound buffs use one target and retain duration and grant layers.
#[test]
fn layered_temporaries_and_event_subjects() {
    let ability =
        snapshot("Target creature gets +3/+2 and gains haste and trample until end of turn.");
    assert_eq!(ability["targets"].as_array().unwrap().len(), 1);
    let changes = ability["effect"][0]["effects"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert!(
        changes
            .iter()
            .all(|change| change["affected"] == json!({"ref":"TARGET","slot":0}))
    );
    assert_eq!(changes[1]["modification"]["ability"]["keyword"], "HASTE");
    assert_ne!(
        changes[1]["modification"]["ability"]["abilityId"],
        changes[2]["modification"]["ability"]["abilityId"]
    );
    let group = snapshot("Other creatures you control gain first strike until end of turn.");
    assert_eq!(
        group["effect"][0]["effects"][0]["affected"]["conditions"][2]["op"],
        "NOT"
    );
    let event = |text: &str| snapshot(text)["trigger"]["event"].clone();
    assert_eq!(
        event("Whenever you gain life, draw two cards."),
        json!({"kind":"LIFE_GAINED","subject":{"ref":"CONTROLLER"}})
    );
    assert_eq!(
        event("Whenever an opponent casts a noncreature spell, you gain 2 life.")["subject"]["conditions"]
            [1],
        json!({"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}})
    );
    assert_eq!(
        event("Whenever this creature deals combat damage to a player, draw two cards.")["filters"],
        json!({"combat":true,"recipient":{"pred":"IS_PLAYER"}})
    );
    assert_eq!(
        event("Whenever a land enters under your control, you gain 3 life.")["subject"]["conditions"]
            [1]["player"]["ref"],
        "CONTROLLER"
    );
    assert_eq!(
        snapshot("When you cast this spell, draw a card.")["functionsIn"],
        json!(["STACK"])
    );
    assert_eq!(
        snapshot("At the beginning of combat on your turn, you may draw two cards.")["trigger"]["step"],
        "BEGINNING_OF_COMBAT"
    );
    reject(&[
        "Target creature gains haste and something else until end of turn.",
        "Whenever an opponent casts this spell, draw a card.",
    ]);
}

/// REQ-ING-006. Every permitted output uses the same tap cost, excluding the others.
#[test]
fn tap_for_a_choice_of_mana() {
    for (line, expected) in [
        ("{T}: Add {U} or {R}.", vec!["{U}", "{R}"]),
        ("{T}: Add {C}, {G}, or {R}.", vec!["{C}", "{G}", "{R}"]),
        (
            "{T}: Add one mana of any color.",
            vec!["{W}", "{U}", "{B}", "{R}", "{G}"],
        ),
    ] {
        let p = parse(line);
        assert!(p.fully_parsed());
        let abilities = json!(p.abilities[0][0].ast);
        let list = abilities.as_array().unwrap();
        assert_eq!(list.len(), expected.len());
        for (node, mana) in list.iter().zip(expected) {
            assert_eq!(node["cost"], json!([{"cost":"TAP_SOURCE"}]));
            let params = &node["effect"][0]["params"];
            if line.contains("any color") {
                assert_eq!(params["chosenColor"], &mana[1..2]);
                assert!(params.get("mana").is_none());
            } else {
                assert_eq!(params["mana"], mana);
            }
        }
    }
    reject(&[
        "{T}: Add {R} or {R}.",
        "{T}: Add {U} or {G}. Activate only once each turn.",
        "{T}: Add {G} or {Z}.",
    ]);
}

/// REQ-ING-006, REQ-ING-010. The fixture builder and the exported scenario agree.
#[test]
fn compiled_effects_pass_the_registered_and_standalone_trials() {
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let mut errors = vec![];
    for text in [
        "Return Synthetic Probe to its owner's hand.",
        "Choose one or both —\n• Return target creature card from your graveyard to your hand.\n• Return target artifact card from your graveyard to your hand.",
        "Counter target spell.",
        "Counter target instant or sorcery spell.",
        "Counter target noncreature spell unless its controller pays {4}.",
        "Return target creature card from your graveyard to your hand.",
        "Return target card from your graveyard to your hand.",
        "Tap target creature with flying.",
        "Untap target tapped artifact.",
        "Destroy target artifact or enchantment.",
        "Target opponent mills four cards.",
        "Target opponent discards three cards.",
        "Surveil 2. Draw a card.",
        "Scry 2, then draw a card.",
        "Draw two cards, then discard a card.",
        "Target creature gets +2/+3 and gains flying until end of turn.",
        "You may tap target creature.",
        "Add {B}{R}{R}.",
    ] {
        let built = crate::status::build(
            &[record(text)],
            &grammar,
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        let card = built.definitions.values().next().unwrap();
        if card.support_status != fineprint_dsl::card::SupportStatus::AutoParsed {
            errors.push(format!("{text}: {:?}, {:?}", built.issues, card.known_gaps));
        } else if let Err(message) = crate::tests::run_smoke(card) {
            errors.push(format!("{text}: {message}"));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// REQ-ING-006. Keep pronouns local to an unambiguous self trigger and preserve the search destination.
#[test]
fn trigger_anaphora_and_library_movements() {
    let entry = snapshot("When this creature enters, it deals 6 damage to any target.");
    assert_eq!(entry["effect"][0]["source"], json!({"ref":"SELF"}));
    let attack = snapshot("Whenever this creature attacks, it gets +4/+3 until end of turn.");
    assert_eq!(
        attack["effect"][0]["effects"][0]["affected"],
        json!({"ref":"SELF"})
    );
    let search = snapshot("Search your library for a card, put it into your hand, then shuffle.");
    assert_eq!(
        search["effect"][0]["selector"],
        json!({"zones":["LIBRARY"]})
    );
    assert_eq!(search["effect"][0]["toZone"], "HAND");
    assert_eq!(search["effect"][1]["op"], "SHUFFLE");
    let fetch = snapshot(
        "Search your library for an artifact card, put it onto the battlefield, then shuffle.",
    );
    assert_eq!(fetch["effect"][0]["selector"]["value"]["name"], "Artifact");
    assert_eq!(fetch["effect"][0]["toZone"], "BATTLEFIELD");
    let revive = snapshot("Return target artifact card from your graveyard to the battlefield.");
    assert_eq!(revive["effect"][0]["toZone"], "BATTLEFIELD");
    assert_eq!(
        revive["targets"][0]["selector"]["zones"],
        json!(["GRAVEYARD"])
    );
    reject(&[
        "When another creature enters, it deals 6 damage to any target.",
        "When this creature attacks, if you control an artifact, it gets +1/+0 until end of turn.",
        "Search your library for an artifact card, put it onto the battlefield tapped, then shuffle.",
        "Return target instant card from your graveyard to the battlefield.",
    ]);
}

/// REQ-ING-006. Standalone actions also execute when the spell resolves.
#[test]
fn standalone_library_actions() {
    for line in ["Scry 2.", "Surveil 1."] {
        let ast = snapshot(line);
        assert_eq!(ast["kind"], "SPELL");
        assert_eq!(ast["effect"][0]["op"], "REMEMBER");
    }
}

/// REQ-ING-010. The Aura and the target must remain on the battlefield for
/// the exported attachment check, even with a negative toughness modifier.
#[test]
fn trial_creature_survives_aura() {
    let input = normalize_card(&json!({
        "oracle_id":"00000000-0000-0000-0000-000000000092", "name":"Synthetic Negative",
        "layout":"normal","type_line":"Enchantment — Aura","mana_cost":"{1}",
        "oracle_text":"Enchant creature\nEnchanted creature gets -3/-3.",
        "keywords":["Enchant"]
    }))
    .unwrap();
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let built =
        crate::status::build(&[input], &grammar, &Default::default(), &Default::default()).unwrap();
    let card = built.definitions.values().next().unwrap();
    assert_eq!(
        card.support_status,
        fineprint_dsl::card::SupportStatus::AutoParsed
    );
    crate::tests::run_smoke(card).unwrap();
}
