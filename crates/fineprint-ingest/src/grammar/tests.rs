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
        "Destroy target creature if it is an unknown quality.",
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

pub(super) fn snapshot(text: &str) -> Value {
    let card = parse(text);
    assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
    serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap()
}

pub(super) fn reject(lines: &[&str]) {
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
        "Destroy up to 0 target lands.",
        "Destroy target creature you own and someone.",
    ]);
    // CR 108.3, 110.2. Ownership follows the card across changes of control.
    let own = snapshot("Destroy target creature you own.");
    assert_eq!(
        own["targets"][0]["selector"]["conditions"],
        json!([
        {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}])
    );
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
        "At the beginning of the next invented phase, exile target creature.",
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
        "This creature can't block unless it is tapped during an unknown interval.",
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
    assert!(spree.fully_parsed());
    let ability = serde_json::to_value(&line.ast[1]).unwrap();
    assert_eq!(ability["modes"]["modes"][1]["cost"][0]["mana"], "{2}{W}");
    let mut broken = spree.clone();
    broken.abilities[0][0]
        .mode_costs
        .insert("unattached".into(), line.mode_costs["f0a0.m1"].clone());
    assert!(!broken.fully_parsed());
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
        "You may draw a card. If you do, exile target unknown.",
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
    let unless = snapshot("This land enters tapped unless you control a creature.");
    assert_eq!(unless["condition"]["op"], "NOT");
    assert_eq!(
        unless["condition"]["condition"]["lhs"]["COUNT"]["zones"][0],
        "BATTLEFIELD"
    );
    reject(&[
        "This land enters tapped unless you control a creature in any hand.",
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
        "Draw a card, then discard two cards at random from their graveyard.",
        "You may sacrifice a creature. If you do, draw two cards unless unknown.",
        "Tap or untap target creature twice.",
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
    // A condition is not a limit that the outputs would share: one ability for each.
    let gated = parse("{T}: Add {W} or {U}. Activate only if you control a basic land.");
    assert!(gated.fully_parsed());
    let nodes = json!(gated.abilities[0][0].ast);
    assert_eq!(nodes.as_array().unwrap().len(), 2);
    for node in nodes.as_array().unwrap() {
        assert!(node["activateOnlyIf"].is_object(), "{node}");
        assert_eq!(node["effect"][0]["op"], "NATIVE_EFFECT");
    }
    let limited = parse("{T}: Add {U} or {G}. Activate only once each turn.");
    assert!(limited.fully_parsed());
    let nodes = json!(limited.abilities[0][0].ast);
    assert_eq!(nodes.as_array().unwrap().len(), 1);
    assert_eq!(nodes[0]["cost"], json!([{"cost":"TAP_SOURCE"}]));
    assert_eq!(nodes[0]["limits"][0]["perTurn"], 1);
    assert_eq!(nodes[0]["effect"][0]["op"], "CHOOSE_MODE");
    assert_eq!(nodes[0]["effect"][0]["modes"].as_array().unwrap().len(), 2);
    reject(&[
        "{T}: Add {R} or {R}.",
        "{T}: Add {U} or {G}. Activate only once each unknown.",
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
        "Destroy two target enchantments.",
        "Exile target creature, then return it to the battlefield under its owner's control.",
        "Exile target artifact. Return that card to the battlefield at the beginning of the next end step.",
        "Tap any number of target creatures.",
        "Put a +1/+1 counter on each of up to two target creatures.",
        "Prevent all combat damage that would be dealt this turn.",
        "Take an extra turn after this one.",
        "Destroy target artifact. Its controller creates a 3/3 green Beast creature token.",
        "Exile target creature. Its controller draws a card.",
        "Destroy target land. Its owner gains 3 life.",
        "Exile the top card of your library. You may play that card this turn.",
        "Look at the top three cards of your library. Put one of them into your hand and the rest into your graveyard.",
        "Look at the top four cards of your library. You may reveal an artifact card from among them and put it into your hand. Put the rest on the bottom of your library in a random order.",
        "Exile three target artifacts.",
        "Return three target creature cards from your graveyard to your hand.",
        "Return two target cards from your graveyard to your hand. Exile Synthetic Probe.",
        "Return up to two target cards from your graveyard to your hand. Exile Synthetic Probe.",
        "Target creature you control fights target creature an opponent controls.",
        "Target creature you control deals damage equal to its power to target creature you don't control.",
        "Destroy target artifact, enchantment, or creature with power 5 or greater.",
        "Exchange control of target artifact you control and target creature you don't control.",
        "Attach target Aura you control to target creature.",
        "Turn target face-down creature an opponent controls face up.",
        "Counter target historic spell.",
        "Search your library for up to two basic land cards, put them onto the battlefield tapped, then shuffle.",
        "Spree\n• + {2} — Draw a card.\n• + {3} — Exile target creature.",
        "Investigate.",
        "Learn.",
        "Proliferate.",
        "Draw a card at the beginning of the next turn's upkeep.",
        "Target opponent loses 3 life and you gain 3 life.",
        "Target creature can't block this turn.",
        "Target creature can't be blocked this turn.",
        "All creatures get -1/-1 until end of turn.",
        "Return target instant or sorcery card from your graveyard to your hand.",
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
        "When one or more creatures enter, it deals 6 damage to any target.",
        "When this creature attacks, if you control an artifact, it gets +1/+0 until end of turn.",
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

#[test]
fn combat_and_stack_restrictions() {
    let counter = snapshot("This spell can't be countered.");
    assert_eq!(counter["functionsIn"], json!(["STACK"]));
    assert_eq!(counter["effects"][0]["objects"], json!({"ref":"SELF"}));
    assert_eq!(counter["effects"][0]["action"], "COUNTER");
    assert_eq!(
        snapshot("This creature attacks each combat if able.")["effects"][0]["kind"],
        "ATTACK_REQUIREMENT"
    );
    assert_eq!(
        snapshot("This creature can't be blocked.")["effects"][0]["attackers"],
        json!({"ref":"SELF"})
    );
    assert_eq!(
        snapshot("This creature can't attack alone.")["effects"][0]["notAlone"],
        true
    );
    assert_eq!(
        snapshot("This creature can't block alone.")["effects"][0]["blockers"],
        json!({"ref":"SELF"})
    );
    // REQ-ING-005. The condition of a prohibition can follow it.
    assert_eq!(
        snapshot("This spell can't be countered if you control a land.")["condition"]["pred"],
        "CONTROLS"
    );
    reject(&[
        "This spell can't be countered if you once controlled a land.",
        "This creature can't be blocked by creatures with flying unless they are blue.",
    ]);
}

#[test]
fn mana_filter_pays_for_every_choice() {
    let card = parse("{1}, {T}: Add one mana of any color.");
    assert!(card.fully_parsed());
    let choices = json!(card.abilities[0][0].ast);
    assert_eq!(choices.as_array().unwrap().len(), 5);
    for choice in choices.as_array().unwrap() {
        assert_eq!(
            choice["cost"],
            json!([{"cost":"PAY_MANA","mana":"{1}"},{"cost":"TAP_SOURCE"}])
        );
    }
    let limited = parse("{1}, {T}: Add one mana of any color. Activate only once each turn.");
    assert!(limited.fully_parsed());
    let nodes = json!(limited.abilities[0][0].ast);
    assert_eq!(nodes.as_array().unwrap().len(), 1);
    assert_eq!(nodes[0]["cost"], choices[0]["cost"]);
    assert_eq!(nodes[0]["limits"][0]["perTurn"], 1);
    assert_eq!(nodes[0]["effect"][0]["op"], "CHOOSE_MODE");
    assert_eq!(nodes[0]["effect"][0]["modes"].as_array().unwrap().len(), 5);
    reject(&[
        "{X}, {T}: Add one mana of any color.",
        "{1}, {T}: Add one mana of any color. Activate only once each turn. Unknown.",
    ]);
}

#[test]
fn block_filters_keep_the_correct_side_of_combat() {
    let rule = |line: &str| snapshot(line)["effects"][0].clone();
    let r = rule("This creature can block only creatures with flying.");
    assert_eq!(r["blockers"], json!({"ref":"SELF"}));
    assert_eq!(r["attackers"]["op"], "NOT");
    assert_eq!(r["attackers"]["condition"]["keyword"], "FLYING");
    let r = rule("This creature can't be blocked by creatures with flying.");
    assert_eq!(r["attackers"], json!({"ref":"SELF"}));
    assert_eq!(r["blockers"]["keyword"], "FLYING");
    for (word, cmp) in [("less", "LE"), ("greater", "GE")] {
        let r = rule(&format!(
            "This creature can't be blocked by creatures with power 2 or {word}."
        ));
        assert_eq!(r["blockers"]["cmp"], cmp);
        assert_eq!(r["blockers"]["value"]["LITERAL"], 2);
    }
}

#[test]
fn rules_and_attachments_keep_player_and_object_scope() {
    let hand = snapshot("You have no maximum hand size.");
    assert_eq!(
        hand["effects"][0],
        json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":{"ref":"CONTROLLER"},"unlimited":true})
    );
    let lands = snapshot("You may play two additional lands on each of your turns.");
    assert_eq!(
        lands["effects"][0],
        json!({"type":"RULE","kind":"ADDITIONAL_LAND_PLAY","players":{"ref":"CONTROLLER"},"count":2})
    );
    let mut record = record("When this Aura enters, tap enchanted creature.");
    record.faces[0].card_types = vec!["Enchantment".into()];
    record.faces[0].subtypes = vec!["Aura".into()];
    let parsed = Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&record);
    assert!(parsed.fully_parsed(), "{:?}", parsed.abilities);
    let aura = json!(parsed.abilities[0][0].ast[0]);
    assert_eq!(aura["effect"][0]["objects"]["ref"], "ENCHANTED");
    assert!(aura.get("targets").is_none());
    reject(&["You may play an additional land on each of your turns if you control a creature."]);
}

/// REQ-ING-006. The noun, count, controller and attributes constrain the
/// same set of objects. No controller defaults to a particular seat.
#[test]
fn compositional_object_selectors() {
    let list = snapshot(
        "Destroy two target tapped nonblack creatures an opponent controls with power 4 or greater.",
    );
    let slot = &list["targets"][0];
    assert_eq!(
        (slot["min"].as_u64(), slot["max"].as_u64()),
        (Some(2), Some(2))
    );
    assert_eq!(
        slot["selector"]["conditions"],
        json!([
            {"pred":"IS_CREATURE"},{"pred":"TAPPED"},
            {"op":"NOT","condition":{"pred":"HAS_COLOR","value":{"name":"black"}}},
            {"pred":"POWER","cmp":"GE","value":{"LITERAL":4}},
            {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}
        ])
    );
    let mixed = snapshot("Destroy target artifact, creature, or enchantment.");
    assert_eq!(
        mixed["targets"][0]["selector"]["conditions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let tribal = snapshot("Other Elves you control gain haste until end of turn.");
    assert_eq!(
        tribal["effect"][0]["effects"][0]["affected"]["conditions"][0]["value"]["name"],
        "Elf"
    );
    let stack = snapshot("Counter target noncreature spell with mana value 3 or less.");
    assert_eq!(
        stack["targets"][0]["selector"]["conditions"][1]["cmp"],
        "LE"
    );
    let land = snapshot("Untap target basic Forest.");
    assert_eq!(
        land["targets"][0]["selector"]["conditions"][1]["value"]["name"],
        "Basic"
    );
    let target = snapshot("Deal 1 damage to target player or luminary.");
    assert_eq!(
        target["targets"][0]["selector"]["conditions"][1]["conditions"][0]["pred"],
        "IS_PERMANENT"
    );
    reject(&[
        "Destroy target imaginary creature.",
        "Destroy target creature with power 3 or unknown.",
        "Exile that spell.",
        "That player draws a card.",
        "Destroy target creature or nonexistent.",
    ]);
}

/// REQ-ING-006. Both disjoint events compile atomically and preserve the
/// same source span without colliding on ability identities.
#[test]
fn paired_trigger_events() {
    let group = parse("Whenever this creature enters or attacks, you gain 1 life.");
    assert!(group.fully_parsed(), "{group:?}");
    let ast = serde_json::to_value(&group.abilities[0][0].ast).unwrap();
    assert_eq!(ast[0]["trigger"]["event"]["kind"], "ENTERS");
    assert_eq!(ast[1]["trigger"]["event"]["kind"], "ATTACKS");
    assert_eq!(ast[0]["textSpan"], ast[1]["textSpan"]);
    assert_ne!(ast[0]["abilityId"], ast[1]["abilityId"]);
    reject(&[
        "Whenever this creature enters or folds, you gain 1 life.",
        "Whenever this creature enters or attacks, draw a card. This ability triggers only once each turn.",
    ]);
}

/// REQ-ING-006, REQ-DSL-010. A token's tapped state and ability belong to
/// the created permanent, while the creating ability retains the targets.
#[test]
fn token_compositions() {
    let op = |s| snapshot(s)["effect"][0].clone();
    let spirit = op(
        "Create two tapped 2/2 blue and white Bird Soldier creature tokens with flying and vigilance.",
    );
    assert_eq!(spirit["count"]["LITERAL"], 2);
    assert_eq!(spirit["modifiers"]["tapped"], true);
    assert_eq!(spirit["inline"]["colors"], json!(["blue", "white"]));
    assert_eq!(spirit["inline"]["subtypes"], json!(["Bird", "Soldier"]));
    assert_eq!(
        spirit["inline"]["abilities"],
        json!(["flying", "vigilance"])
    );
    let attacking =
        op("Create a 1/1 colorless Construct artifact creature token that's tapped and attacking.");
    assert_eq!(
        attacking["inline"]["cardTypes"],
        json!(["Artifact", "Creature"])
    );
    assert_eq!(
        attacking["modifiers"],
        json!({"tapped":true,"attacking":true})
    );
    let predefined = op("Create a tapped Treasure token.");
    assert_eq!(predefined["op"], "CREATE_TOKEN");
    assert_eq!(predefined["modifiers"]["tapped"], true);
    assert!(
        !predefined["inline"]["abilities"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let copy = snapshot("Create a token that's a copy of target creature you control.");
    assert_eq!(copy["effect"][0]["of"], json!({"ref":"TARGET","slot":0}));
    assert_eq!(
        copy["targets"][0]["selector"]["conditions"][1]["player"]["ref"],
        "CONTROLLER"
    );
    let token = op(
        r#"Create a 1/2 green Elf creature token with "When this creature dies, you gain 2 life.""#,
    );
    assert_eq!(token["inline"]["compiledAbilities"][0]["kind"], "TRIGGERED");
    assert_eq!(
        token["inline"]["compiledAbilities"][0]["effect"][0]["op"],
        "GAIN_LIFE"
    );
    let token = op(
        r#"Create a 0/1 colorless Construct artifact creature token. It has "Sacrifice this creature: Add {C}.""#,
    );
    assert_eq!(
        token["inline"]["compiledAbilities"][0]["isManaAbility"],
        true
    );
    reject(&[
        "Create a 1/1 red and colorless Elf creature token.",
        "Create a 1/1 green Elf creature token with invalid.",
        "Create a 1/1 green Elf creature token with flying and invalid.",
        r#"Create a 1/1 green Elf creature token with "Fold this creature.""#,
        "Create two tokens that are copies of target creature, except they're something unexpected.",
    ]);
}

#[test]
fn nested_ability_source() {
    let grant =
        r#"Create a 2/1 red Bird creature token with "When this creature dies, draw a card.""#;
    let named = grant.replace("this creature", "Synthetic Probe");
    assert!(parse(grant).fully_parsed());
    reject(&[
        &named,
        &grant.replace("this creature", "~"),
        &format!("Choose one —\n• {named}\n• Draw two cards."),
    ]);
}

/// REQ-ING-006. A search is one choice, a transfer with entry modifiers, and a shuffle.
#[test]
fn search_quantity_qualification_and_visibility() {
    let direct = snapshot(
        "Search your library for an artifact card, put it onto the battlefield tapped, then shuffle.",
    );
    assert_eq!(direct["effect"][0]["tapped"], true);
    assert!(direct["effect"][0].get("reveal").is_none());
    let multiple = snapshot(
        "Search your library for up to two basic land cards, reveal those cards, put them into your hand, then shuffle.",
    );
    let op = &multiple["effect"][0];
    assert_eq!(op["count"]["LITERAL"], 2);
    assert_eq!(op["selector"]["op"], "AND");
    assert_eq!(op["reveal"], true);
    assert_eq!(op["toZone"], "HAND");
    assert_eq!(multiple["effect"][1]["op"], "SHUFFLE");
    let limited = snapshot(
        "Search your library for a creature card with mana value X or less, put it onto the battlefield, then shuffle.",
    );
    let constraint = &limited["effect"][0]["selector"]["conditions"][1];
    assert_eq!(constraint["pred"], "MANA_VALUE");
    assert_eq!(constraint["value"], "X");
    assert_eq!(constraint["cmp"], "LE");
    let optional = snapshot("Search your library for up to two cards, exile them, then shuffle.");
    assert_eq!(
        optional["effect"][0]["selector"]["pred"],
        "IS_CARD_OR_TOKEN"
    );
    assert_eq!(optional["effect"][0]["toZone"], "EXILE");
    reject(&[
        "Search your library for an unknown card, reveal it, put it into your hand, then shuffle.",
        "Search your library for a card, put it into your hand tapped, then shuffle.",
    ]);
}

/// REQ-ING-006. Resolution choices and the subsequent target announcement use different scopes.
#[test]
fn payment_effect_and_created_trigger_scopes() {
    let delayed = snapshot("At the beginning of the next end step, exile target creature.");
    assert!(delayed.get("targets").is_none());
    assert_eq!(delayed["effect"][0]["targets"].as_array().unwrap().len(), 1);
    let ordinary = snapshot("You may draw a card. If you do, exile target land.");
    assert_eq!(ordinary["targets"].as_array().unwrap().len(), 1);
    assert_eq!(ordinary["effect"][0]["op"], "MAY");
    let payment = snapshot("You may sacrifice a creature. If you do, draw two cards.");
    assert_eq!(payment["effect"][0]["op"], "UNLESS");
    assert_eq!(payment["effect"][0]["cost"][0]["cost"], "SACRIFICE");
    assert_eq!(payment["effect"][0]["ifPaid"][0]["count"]["LITERAL"], 2);
    assert_eq!(payment["effect"][0]["body"], json!([]));
    let reflexive = snapshot("You may discard a card. When you do, exile target creature.");
    assert!(reflexive.get("targets").is_none());
    assert_eq!(reflexive["effect"][0]["op"], "REFLEXIVE_TRIGGER");
    assert_eq!(
        reflexive["effect"][0]["targets"].as_array().unwrap().len(),
        1
    );
    assert_eq!(reflexive["effect"][0]["payment"][0]["cost"], "DISCARD");
}

/// REQ-ING-006. A singular event, a previously selected target and the
/// source each have distinct identities, including in numeric expressions.
#[test]
fn damage_and_following_subjects() {
    let via_other = snapshot("When another creature enters, it deals 6 damage to any target.");
    assert_eq!(via_other["effect"][0]["source"]["var"], "$triggerSubject");
    assert_eq!(
        via_other["trigger"]["event"]["bind"]["object"],
        "$triggerSubject"
    );
    let bite = snapshot(
        "Target creature you control deals damage equal to its power to target creature you don't control.",
    );
    assert_eq!(bite["effect"][0]["op"], "BITE");
    assert_eq!(bite["effect"][0]["source"]["slot"], 0);
    assert_eq!(bite["effect"][0]["target"]["slot"], 1);
    let fight = snapshot(
        "Put a +1/+1 counter on target creature you control. It fights up to one target creature you don't control.",
    );
    assert_eq!(fight["effect"][1]["op"], "FIGHT");
    assert_eq!(fight["effect"][1]["first"]["slot"], 0);
    assert_eq!(fight["effect"][1]["second"]["slot"], 1);
    assert_eq!(fight["targets"][1]["min"], 0);
    let attr = snapshot("Exile target creature. You gain life equal to its toughness.");
    assert_eq!(
        attr["effect"][1]["amount"]["ATTR"],
        json!({"ref":"TARGET","slot":0,"attr":"TOUGHNESS"})
    );
    let draw = snapshot("Target player draws two cards. That player discards a card.");
    assert_eq!(draw["effect"][1]["player"], draw["effect"][0]["player"]);
    let group = snapshot("Deal 2 damage to each creature and each player.");
    assert_eq!(
        group["effect"][0]["recipients"]["conditions"][0]["pred"],
        "IS_PLAYER"
    );
    let multiple = snapshot("This creature deals damage equal to its power to each opponent.");
    assert_eq!(multiple["effect"][0]["op"], "DEAL_DAMAGE");
    assert_eq!(multiple["effect"][0]["amount"]["ATTR"]["attr"], "POWER");
    let amount = snapshot("Whenever this creature deals damage, you gain that much life.");
    assert_eq!(amount["effect"][0]["amount"]["MEMORY"], "event.amount");
    reject(&[
        "Draw that many cards.",
        "When this creature enters, you gain that much life.",
        "It fights target creature you don't control.",
        "Destroy two target creatures. You gain life equal to its power.",
    ]);
}

/// REQ-ING-006. Evaluated values count only the specified objects.
#[test]
fn amounts_from_collections() {
    let draw = snapshot("Draw a card for each creature you control.");
    assert!(draw["effect"][0]["count"].get("COUNT").is_some());
    let gain = snapshot("You gain 2 life for each artifact you control.");
    assert_eq!(gain["effect"][0]["amount"]["MATH"]["op"], "MUL");
    let yard = snapshot("You lose life equal to the number of cards in your graveyard.");
    assert_eq!(
        yard["effect"][0]["amount"]["COUNT"]["zones"],
        json!(["GRAVEYARD"])
    );
    let from_power = snapshot("Draw a number of cards equal to this creature's power.");
    assert_eq!(from_power["effect"][0]["count"]["ATTR"]["ref"], "SELF");
}

/// REQ-ING-006. Chapter and modal branches retain their own trigger,
/// activation cost and target scopes, even on a shared source line.
#[test]
fn chapters_triggered_and_activated_modes() {
    let mut input = record("I, II — Draw a card.\nIII — Exile target creature.");
    input.faces[0].subtypes = vec!["Saga".into()];
    let config = TokenizerConfig::default();
    let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let saga = parser.parse(&input);
    assert!(saga.fully_parsed(), "{saga:?}");
    let chapters = &saga.abilities[0][0].ast;
    assert_eq!(chapters.len(), 2);
    assert_ne!(chapters[0].base().ability_id, chapters[1].base().ability_id);
    for (i, node) in chapters
        .iter()
        .chain(saga.abilities[0][1].ast.iter())
        .enumerate()
    {
        let value = serde_json::to_value(node).unwrap();
        assert_eq!(value["trigger"]["event"]["filters"]["chapter"], i + 1);
        assert_eq!(value["kind"], "TRIGGERED");
    }
    let trigger =
        snapshot("When this creature enters, choose one —\n• Draw a card.\n• Tap target land.");
    assert_eq!(trigger["kind"], "TRIGGERED");
    assert_eq!(trigger["trigger"]["event"]["kind"], "ENTERS");
    assert_eq!(trigger["modes"]["modes"][1]["targets"][0]["slot"], 0);
    let activated = snapshot(
        "{2}, {T}: Choose one or more —\n• Draw a card.\n• Exile target artifact.\n• You gain 3 life.",
    );
    assert_eq!(activated["kind"], "ACTIVATED");
    assert_eq!(activated["cost"][1]["cost"], "TAP_SOURCE");
    assert_eq!(activated["modes"]["max"], 3);
    reject(&[
        "Choose one —\n• Tap target artifact.\n• Untap it.",
        "Choose four —\n• Tap target artifact.\n• Draw a card.",
    ]);
}

/// REQ-ING-006. Selecting a subset does not admit cards below the original group.
#[test]
fn library_groups() {
    let a = snapshot(
        "Look at the top four cards of your library. You may reveal a creature card with power 2 or less from among them and put it into your hand. Put the rest on the bottom of your library in a random order.",
    );
    let e = &a["effect"];
    assert_eq!(e[0]["objects"]["count"]["LITERAL"], 4);
    assert_eq!(e[0]["objects"]["ordering"]["direction"], "ASC");
    assert_eq!(e[1]["op"], "LOOK_AT");
    assert_eq!(e[2]["objects"]["conditions"][0]["key"], e[0]["key"]);
    assert_eq!(e[2]["choice"]["revealTo"]["players"], "ALL_PLAYERS");
    assert_eq!(e[2]["choice"]["upTo"], true);
    assert_eq!(e[3]["objects"]["key"], e[0]["key"]);
    assert_eq!(e[3]["choice"]["random"], true);
    let b = snapshot(
        "Exile the top two cards of your library. Until the end of your next turn, you may play those cards.",
    );
    assert_eq!(
        b["effect"][2]["duration"]["kind"],
        "UNTIL_END_OF_YOUR_NEXT_TURN"
    );
    for text in [
        "Look at the top four cards of your library. Put two of them into your hand and the rest into your graveyard.",
        "Look at the top two cards of your library, then put them back in any order.",
        "Reveal the top five cards of your library. Put all land cards revealed this way into your hand and the rest on the bottom of your library in any order.",
        "Exile the top card of your library. You may play it this turn.",
        "Exile the top card of your library face down.",
        "Exile the top card of your library. You may play that card until the end of your next turn.",
        "Look at the top card of target player's library.",
        "When Synthetic Probe enters, look at the top three cards of your library. Put one of them into your hand and the rest into your graveyard.",
    ] {
        snapshot(text);
    }
    reject(&[
        "Look at the top four cards of your library. Put it into your hand.",
        "Exile the top two cards of your library. You may play them next game.",
        "Look at the top three cards of your library. Put all creature cards revealed this way into your hand.",
    ]);
}

/// REQ-ING-006, REQ-EVENT-002. CR 123.3. The owner chooses an
/// available sticker during resolution. No target slots are announced.
#[test]
fn req_ing_006_sticker_placement_keeps_scope_and_price() {
    for text in [
        "You get {TK}{TK}, then you may put a sticker on a nonland permanent you own.",
        "When Synthetic Probe enters, you may put a name sticker on it.",
        "You may put a sticker on a creature card in your graveyard.",
        "Put a power and toughness sticker on a creature you own.",
        "Put an art sticker on a nonland permanent you own.",
        "Put an ability sticker on a creature you own.",
    ] {
        let a = snapshot(text);
        assert!(a.to_string().contains("PUT_STICKER"), "{text}");
        assert!(a.get("targets").is_none_or(|v| v == &json!([])));
    }
    let trigger = snapshot("Whenever you put a sticker on a creature, you gain 1 life.");
    assert!(trigger.to_string().contains("STICKER_PLACED"));
    reject(&[
        "Put a sticker on target creature an opponent owns.",
        "Put an ability sticker on a creature you own without paying its ticket cost.",
        "Put two stickers on a nonland permanent you own.",
    ]);
}

/// REQ-ING-006, REQ-SUB-002. Energy, tickets and player counters do not
/// allocate permanent slots. Keep retaking a designation as an action.
#[test]
fn player_resources() {
    for (text, kind, n) in [
        ("You get {E}{E}{E}.", "energy", 3),
        ("You get {TK}{TK}.", "ticket", 2),
        ("You get an experience counter.", "experience", 1),
        ("Target opponent gets two poison counters.", "poison", 2),
        ("Each opponent gets three rad counters.", "rad", 3),
    ] {
        let a = snapshot(text);
        let op = &a["effect"][0];
        assert_eq!(op["op"], "PUT_COUNTERS");
        assert_eq!(op["kind"], kind);
        assert_eq!(op["count"]["LITERAL"], n);
    }
    let a = snapshot("Each player gets a poison counter.");
    assert_eq!(a["effect"][0]["op"], "FOR_EACH");
    assert_eq!(a["effect"][0]["body"][0]["objects"]["var"], "$recipient");
    for (text, kind) in [
        ("You become the monarch.", "monarch"),
        ("You take the initiative.", "initiative"),
    ] {
        let a = snapshot(text);
        assert_eq!(a["effect"][0]["kind"], kind);
        assert_eq!(a["effect"][0]["value"], true);
    }
    snapshot("When Synthetic Probe enters, you get {E}{E}.");
    reject(&[
        "You get that many {E}.",
        "You get {E}{TK}.",
        "You get a random counter.",
    ]);
}

/// REQ-ING-006. A follow-up can read the controller of the prior target
/// without allocating a second slot or substituting the caster.
#[test]
fn related_player_actions() {
    let a = snapshot(
        "Destroy target creature. Its controller creates a 1/1 blue Bird creature token with flying.",
    );
    let create = &a["effect"][1];
    assert_eq!(
        create["controller"],
        json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
    );
    assert_eq!(create["modifiers"]["createdByController"], true);
    let other = snapshot("Exile target artifact. Its owner draws a card.");
    assert_eq!(other["effect"][1]["player"]["ref"], "OWNER_OF");
    assert_eq!(other["targets"].as_array().unwrap().len(), 1);
    snapshot("When Synthetic Probe enters, target opponent creates a Treasure token.");
    reject(&[
        "Its owner gains 5 life.",
        "Exile two target creatures. Its controller draws a card.",
    ]);
}

/// REQ-ING-006. Entry, damage and turn modifiers preserve their distinct scopes.
#[test]
fn entry_turn_and_combat_actions() {
    let e = snapshot("Synthetic Probe enters with X +1/+1 counters on it.");
    assert_eq!(e["replaceWith"][0]["set"]["counterCountFrom"], "X");
    let redirect = snapshot(
        "If Synthetic Probe would be put into a graveyard from anywhere, exile it instead.",
    );
    assert!(
        redirect["functionsIn"]
            .as_array()
            .unwrap()
            .contains(&json!("LIBRARY"))
    );
    let shield = snapshot("Prevent all combat damage that would be dealt this turn.");
    assert!(shield["effect"][0].get("recipients").is_none());
    assert_eq!(shield["effect"][0]["combatOnly"], true);
    for (text, id) in [
        (
            "Take an extra turn after this one.",
            "native.turn.extra_turn",
        ),
        ("End the turn.", "native.turn.end_turn"),
        ("End the combat phase.", "native.turn.end_combat"),
    ] {
        assert_eq!(snapshot(text)["effect"][0]["id"], id);
    }
    snapshot("Equipped creature gets +2/+0 until end of turn.");
    snapshot("Enchanted creature gains flying until end of turn.");
    snapshot("Synthetic Probe can't be blocked this turn.");
    let up = snapshot("Put a +1/+1 counter on each of up to three target creatures.");
    assert_eq!(up["targets"][0]["max"], 3);
    assert_eq!(up["targets"][0]["min"], 0);
    // CR 615.7: the shield covers every recipient, and its amount is shared.
    let shield = snapshot("Prevent the next 3 damage that would be dealt this turn.");
    assert_eq!(
        shield["effect"][0]["effects"][0]["pool"],
        json!({"LITERAL":3})
    );
    reject(&["Defending player loses 1 life."]);
}

/// REQ-ING-006. A life choice and a board condition are both made as
/// part of entry. Neither lowers to an after-entry tap trigger.
#[test]
fn entry_conditions() {
    let pay =
        snapshot("As Synthetic Probe enters, you may pay 2 life. If you don't, it enters tapped.");
    assert_eq!(pay["replaceWith"][0]["set"]["tapUnlessPayLife"], 2);
    let gate =
        snapshot("Synthetic Probe enters tapped unless you control two or more other lands.");
    assert_eq!(gate["condition"]["op"], "NOT");
    for text in [
        "Synthetic Probe enters tapped unless you control two or fewer other lands.",
        "Synthetic Probe enters tapped unless you control two or more basic lands.",
        "Synthetic Probe enters tapped unless you control a Plains or an Island.",
        "Synthetic Probe enters tapped unless you control a legendary creature.",
        "Synthetic Probe enters tapped unless your opponents control eight or more lands.",
        "Synthetic Probe enters tapped with three charge counters on it.",
        "Synthetic Probe enters with a +1/+1 counter on it for each color of mana spent to cast it.",
        "Synthetic Probe enters with a +1/+1 counter on it if you attacked this turn.",
        "If Synthetic Probe was kicked, it enters with three +1/+1 counters on it.",
    ] {
        snapshot(text);
    }
    reject(&[
        "As Synthetic Probe enters, you may pay X life. If you don't, it enters tapped.",
        "Synthetic Probe enters tapped unless you control a made-up type.",
        "It enters with two charge counters on it.",
    ]);
}

/// REQ-ING-006. A scalable target group is one optional slot.
#[test]
fn unbounded_targets() {
    for text in [
        "Tap any number of target creatures.",
        "Exile any number of target artifacts.",
        "Return any number of target creature cards from your graveyard to your hand.",
        "Destroy any number of target enchantments.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["targets"][0]["min"], 0);
        assert_eq!(a["targets"][0]["max"], u32::MAX);
    }
}

/// REQ-ING-006. Reentry tracks the object after the first move, never a
/// second target or an object that moved out of exile before the delayed effect.
#[test]
fn reentry_uses_new_identity() {
    let a = snapshot(
        "Exile target creature you control, then return it to the battlefield tapped under its owner's control.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    let steps = &a["effect"];
    assert_eq!(steps[0]["objects"]["ref"], "TARGET");
    assert_eq!(steps[0]["key"], steps[1]["objects"]["key"]);
    assert_eq!(steps[0]["key"], steps[2]["objects"]["key"]);
    assert_eq!(steps[2]["tapped"], true);
    let b = snapshot(
        "Exile Synthetic Probe, then return it to the battlefield transformed under your control.",
    );
    assert_eq!(b["effect"][2]["transformed"], true);
    assert_eq!(b["effect"][2]["underControlOf"]["ref"], "CONTROLLER");
    for text in [
        "Exile target artifact. At the beginning of the next end step, return that card to the battlefield under its owner's control.",
        "Exile target creature. Return it to the battlefield under its owner's control at the beginning of the next end step.",
    ] {
        let a = snapshot(text);
        assert_eq!(
            a["effect"][2]["captures"]["$returning"]["zones"][0],
            "EXILE"
        );
        assert_eq!(a["effect"][2]["effect"][0]["objects"]["var"], "$returning");
    }
    reject(&[
        "Exile target creature. Return it to the battlefield at the beginning of the second end step.",
        "Exile target creature, then return them to the battlefield.",
        "Exile all creatures, then return it to the battlefield.",
    ]);
}

/// REQ-ING-006. The restriction reuses the permanent or group that was
/// tapped. Free-standing pronouns must not silently bind a different slot.
#[test]
fn next_untap_preserves_scope() {
    for text in [
        "Tap target creature. It doesn't untap during its controller's next untap step.",
        "Tap up to two target artifacts. Those artifacts don't untap during their controller's next untap step.",
        "Tap three target creatures. They don't untap during their controllers' next untap steps.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let skip = &a["effect"][1]["effects"][0];
        assert_eq!(skip["objects"], a["effect"][0]["objects"]);
        assert_eq!(skip["nextUntap"], "OBJECT_CONTROLLER");
    }
    let a = snapshot("Synthetic Probe doesn't untap during your next untap step.");
    assert_eq!(a["effect"][0]["effects"][0]["nextUntap"], "CONTROLLER");
    reject(&[
        "They don't untap during their controllers' next untap steps.",
        "Tap target creature. Those creatures don't untap during their controller's next untap step.",
        "Tap up to two target creatures. It doesn't untap during its controller's next untap step.",
    ]);
}

/// REQ-ING-009, REQ-DSL-010. CR 506.4, 608.2c. An optional pair shares
/// both its yes/no choice and the original event participant.
#[test]
fn req_ing_009_withdraw_pairs_share_the_antecedent() {
    let a = snapshot(
        "Whenever a creature you control becomes blocked, you may tap that creature and remove it from combat.",
    );
    assert_eq!(a["effect"].as_array().unwrap().len(), 1);
    let action = &a["effect"][0];
    assert_eq!(action["op"], "MAY");
    assert_eq!(action["body"][0]["action"], "TAP");
    assert_eq!(action["body"][0]["objects"]["var"], "$triggerSubject");
    assert_eq!(action["body"][1]["op"], "REMOVE_FROM_COMBAT");
    assert_eq!(action["body"][1]["objects"], action["body"][0]["objects"]);
    let b = snapshot("{3}: Untap target attacking creature and remove it from combat.");
    assert_eq!(b["targets"].as_array().unwrap().len(), 1);
    assert_eq!(b["effect"][1]["objects"]["slot"], 0);
    let c = snapshot("Remove target blocking creature from combat.");
    assert_eq!(c["effect"][0]["op"], "REMOVE_FROM_COMBAT");
    reject(&[
        "Remove it from combat.",
        "Tap up to three target creatures and remove it from combat.",
    ]);
}

/// REQ-ING-009, REQ-DSL-010. CR 115.3, 701.12a–b.
#[test]
fn req_ing_009_exchange_pairs_respect_target_occurrences() {
    for kind in ["artifacts", "creatures", "enchantments"] {
        let a = snapshot(&format!("Exchange control of two target {kind}."));
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["targets"][0]["min"], 2);
        assert_eq!(a["targets"][0]["max"], 2);
        assert_eq!(a["effect"][0]["first"], a["effect"][0]["second"]);
    }
    let b = snapshot(
        "{3}: Exchange control of Synthetic Probe and target permanent you neither own nor control.",
    );
    assert_eq!(b["effect"][0]["first"]["ref"], "SELF");
    assert!(b["targets"][0]["selector"].to_string().contains("OWNED_BY"));
    assert!(
        b["targets"][0]["selector"]
            .to_string()
            .contains("CONTROLLED_BY")
    );
    let c = snapshot("Exchange control of target creature and target artifact.");
    assert_eq!(c["targets"].as_array().unwrap().len(), 2);
    reject(&[
        "Exchange control of target creature.",
        "Exchange control of three target lands.",
        "Exchange control of two target lands and target artifact.",
    ]);
}

/// REQ-DSL-010, REQ-EVENT-001. CR 119.7, 701.12c, 115.3.
#[test]
fn req_ing_009_life_exchange_target_cardinality() {
    let active = snapshot(
        "{5}, {T}: Exchange life totals with target opponent. Activate only during your upkeep.",
    );
    assert_eq!(active["targets"][0]["max"], 1);
    assert_eq!(active["effect"][0]["first"]["ref"], "CONTROLLER");
    assert_eq!(active["effect"][0]["second"]["slot"], 0);
    let spell = snapshot("Two target players exchange life totals.");
    assert_eq!(spell["targets"].as_array().unwrap().len(), 1);
    assert_eq!(spell["targets"][0]["min"], 2);
    assert_eq!(spell["effect"][0]["first"], spell["effect"][0]["second"]);
    let trigger = snapshot(
        "When Synthetic Probe enters, you may have two target players exchange life totals.",
    );
    assert_eq!(trigger["effect"][0]["body"][0]["op"], "EXCHANGE_LIFE");
    reject(&[
        "Exchange life totals with that opponent.",
        "Three target players exchange life totals.",
        "Exchange life totals with each player.",
    ]);
}

/// REQ-ING-009. CR 614.9. A redirect changes recipients and keeps
/// the finite amount distinct from preventing damage.
#[test]
fn req_ing_009_redirect_uses_one_or_two_announced_recipients() {
    let a = snapshot(
        "{3}: The next 4 damage that would be dealt to Synthetic Probe this turn is dealt to target creature you control instead.",
    );
    let action = &a["effect"][0];
    assert_eq!(action["op"], "REDIRECT_DAMAGE");
    assert_eq!(action["from"]["ref"], "SELF");
    assert_eq!(action["to"]["slot"], 0);
    assert_eq!(action["amount"]["LITERAL"], 4);
    let b = snapshot(
        "All damage that would be dealt to target creature this turn is dealt to you instead.",
    );
    assert!(b["effect"][0].get("amount").is_none());
    assert_eq!(b["effect"][0]["to"]["ref"], "CONTROLLER");
    reject(&[
        "All damage that would be dealt to each creature this turn is dealt to you instead.",
        "The next 5 damage that would be dealt to you this turn is dealt to target creature instead unless it is tapped.",
    ]);
}

/// REQ-ING-009. CR 608.2c. Only the joined predicate inherits the subject.
#[test]
fn req_ing_009_implicit_source_shares_the_first_subject() {
    let a =
        snapshot("{5}: Synthetic Probe gets +3/+4 until end of turn and deals 2 damage to you.");
    assert_eq!(a["effect"][1]["source"]["ref"], "SELF");
    let b = snapshot(
        "Target creature gains flying until end of turn and deals 4 damage to target player.",
    );
    assert_eq!(b["targets"].as_array().unwrap().len(), 2);
    assert_eq!(b["effect"][1]["source"]["slot"], 0);
    reject(&[
        "Synthetic Probe gets +3/+4 until end of turn. Deals 2 damage to you.",
        "Up to two target creatures gain flying until end of turn and deals 2 damage to you.",
        "{2}: Draw three cards activate only as a sorcery.",
    ]);
}

/// REQ-ING-009. CR 608.2d, 609.3. The selected player chooses and
/// cannot take cards from another hand or another graveyard.
#[test]
fn req_ing_009_exiling_player_selects_their_own_cards() {
    for (text, zone, relation) in [
        (
            "Target player exiles two cards from their hand.",
            "HAND",
            "OWNED_BY",
        ),
        (
            "{T}: Target player exiles two artifact cards from their graveyard.",
            "GRAVEYARD",
            "OWNED_BY",
        ),
        (
            "Target opponent exiles two creatures they control.",
            "BATTLEFIELD",
            "CONTROLLED_BY",
        ),
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let step = &a["effect"][0];
        assert_eq!(step["toZone"], "EXILE");
        assert_eq!(step["objects"]["zones"][0], zone);
        let guard = &step["objects"]["conditions"][0];
        assert_eq!(guard["pred"], relation);
        let choice = &step["choice"];
        assert_eq!(guard["player"], choice["chooser"]);
        assert_eq!(choice["chooser"]["slot"], 0);
        assert_eq!(choice["min"]["LITERAL"], 2);
        assert_eq!(choice["max"], choice["min"]);
        assert_eq!(choice["hidden"] == true, zone == "HAND");
    }
    let a = snapshot("Target opponent exiles up to three cards from their hand face down.");
    assert_eq!(a["effect"][0]["choice"]["upTo"], true);
    assert_eq!(a["effect"][0]["faceDown"], true);
}

/// REQ-ING-009. CR 400.3, 401.4, 608.2d. The chooser can be the
/// owner of the targeted object or the resolving spell's controller.
#[test]
fn req_ing_009_library_choice_preserves_owner_and_zone() {
    for text in [
        "Target artifact or creature's owner puts it on their choice of the top or bottom of their library.",
        "The owner of up to one other target creature puts it on their choice of the top or bottom of their library.",
        "The owner of target instant spell puts it on their choice of the top or bottom of their library.",
    ] {
        let a = snapshot(text);
        let op = &a["effect"][0];
        assert_eq!(op["op"], "PUT_ON_TOP_OR_BOTTOM");
        assert_eq!(op["player"]["ref"], "OWNER_OF");
        assert_eq!(op["player"]["of"], op["objects"]);
        assert_eq!(op["objects"]["slot"], 0);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    }
    let mixed = snapshot(
        "The owner of target spell or artifact puts it on their choice of the top or bottom of their library.",
    );
    assert_eq!(
        mixed["targets"][0]["selector"]["zones"],
        json!(["STACK", "BATTLEFIELD"])
    );
    let grave = snapshot(
        "Put target artifact card from a graveyard on your choice of the top or bottom of its owner's library.",
    );
    assert_eq!(grave["effect"][0]["player"]["ref"], "CONTROLLER");
    assert_eq!(
        grave["targets"][0]["selector"]["zones"],
        json!(["GRAVEYARD"])
    );
    reject(&[
        "Target creature's owner puts it on their choice of the top or bottom of your library.",
        "The owner of two target creatures puts it on their choice of the top or bottom of their library.",
    ]);
}

/// REQ-ING-009, REQ-ING-006. CR 701.19c. Single-destruction,
/// temporary and static prohibitions have different lifetimes.
#[test]
fn req_ing_009_prevent_regeneration() {
    let one = snapshot("Destroy enchanted creature. That creature can't be regenerated.");
    assert_eq!(one["effect"][0]["objects"]["ref"], "ENCHANTED");
    assert_eq!(one["effect"][0]["noRegeneration"], true);
    let activated = snapshot(
        "Pay 3 life: Destroy Synthetic Probe. Any player may activate this ability but only during their turn.",
    );
    assert_eq!(activated["timing"], "YOUR_TURN");
    assert_eq!(activated["activators"], "ANY_PLAYER");
    assert_eq!(activated["effect"][0]["objects"]["ref"], "SELF");
    let turn = snapshot("Target artifact creature can't be regenerated this turn.");
    assert_eq!(turn["effect"][0]["effects"][0]["action"], "REGENERATE");
    assert_eq!(turn["effect"][0]["duration"]["kind"], "UNTIL_END_OF_TURN");
    let continuous = snapshot("Enchanted creature can't be regenerated.");
    assert_eq!(continuous["effects"][0]["objects"]["ref"], "ENCHANTED");
    reject(&[
        "Destroy target artifact. That creature can't be regenerated.",
        "Target artifact creature can't be regenerated next turn.",
    ]);
}

/// REQ-ING-009. CR 115.7a, 115.9. Count occurrences for mandatory
/// retargeting and inspect current characteristics for counters.
#[test]
fn req_ing_009_inspect_stack_targets() {
    let redirect = snapshot("Change the target of target spell or ability with a single target.");
    assert_eq!(redirect["targets"][0]["stackKind"], "SPELL_OR_ABILITY");
    assert_eq!(redirect["targets"][0]["stackTargets"]["count"], 1);
    assert_eq!(redirect["effect"][0]["choice"]["min"]["LITERAL"], 1);
    let both = snapshot("Counter target spell that targets you or a creature you control.");
    assert_eq!(both["targets"][0]["stackTargets"]["matches"]["op"], "OR");
    let one = snapshot("Counter target activated ability that targets only a player.");
    assert_eq!(
        one["targets"][0]["stackTargets"]["only"]["pred"],
        "IS_PLAYER"
    );
    let count = snapshot("Counter target spell with two targets.");
    assert_eq!(count["targets"][0]["stackTargets"]["count"], 2);
    reject(&[
        "Change the target of target spell with two targets.",
        "Counter target spell that targets only a creature in a graveyard.",
    ]);
}

/// REQ-ING-009. CR 115.3, 115.4 and 608.2b. A single verb applies to a
/// union of independently announced slots. Other explicitly forbids reuse.
#[test]
fn req_ing_009_joint_targets_and_distinct_damage() {
    for verb in ["Tap", "Untap", "Destroy", "Exile"] {
        let a = snapshot(&format!("{verb} target artifact and target creature."));
        assert_eq!(a["targets"].as_array().unwrap().len(), 2);
        assert!(a["targets"][1].get("previous").is_none());
        let objects = &a["effect"][0]["objects"];
        assert_eq!(objects["op"], "OR");
        assert_eq!(objects["conditions"][0]["slot"], 0);
        assert_eq!(objects["conditions"][1]["slot"], 1);
    }
    for text in [
        "Synthetic Probe deals 2 damage to any target and 3 damage to any other target.",
        "Target creature you control deals damage equal to its power to any other target.",
        "Destroy target artifact and another target artifact.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"][1]["previous"], "DIFFERENT", "{text}");
    }
    let a = snapshot("Synthetic Probe deals 2 damage to any other target.");
    assert_eq!(
        a["targets"][0]["selector"]["conditions"][1]["condition"]["ref"],
        "SELF"
    );
    reject(&[
        "Destroy target creature and target artifact unless you pay {X} per artifact this way.",
    ]);
}

/// REQ-ING-009. CR 115.3, 601.2c. The owner, controller or
/// distinctness of a later selection comes from the preceding slot.
#[test]
fn req_ing_009_previous_target_constrains_announcement() {
    let a = snapshot(
        "Target opponent shuffles up to five target artifact cards from their graveyard into their library.",
    );
    assert_eq!(a["targets"][1]["previous"], "OWNED_BY");
    assert_eq!(a["targets"][1]["max"], 5);
    assert_eq!(a["targets"][1]["min"], 0);
    assert_eq!(a["effect"][0]["objects"]["slot"], 1);
    assert_eq!(a["effect"][1]["player"]["slot"], 0);
    let b = snapshot("Target player draws two cards. Tap target creature that player controls.");
    assert_eq!(b["targets"][1]["previous"], "CONTROLLED_BY");
    for modifier in ["another", "a different"] {
        let a = snapshot(&format!(
            "Tap target creature. Untap {modifier} target creature."
        ));
        assert_eq!(a["targets"][1]["previous"], "DIFFERENT");
    }
    let own = snapshot("Shuffle all land cards from your graveyard into your library.");
    assert_eq!(own["effect"][0]["objects"]["zones"][0], "GRAVEYARD");
    reject(&[
        "Target player shuffles two target cards from your graveyard into their library.",
        "Tap two target creatures. Untap another target creature.",
    ]);
}

/// REQ-ING-006, REQ-DSL-015. A game result is not a life change.
#[test]
fn game_result_subject_and_timing() {
    for (line, want) in [
        ("You win the game.", "WIN"),
        ("You lose the game.", "LOSE"),
        ("Target opponent loses the game.", "LOSE"),
        ("Each player loses the game.", "LOSE"),
        ("Target player wins the game.", "WIN"),
    ] {
        let a = snapshot(line);
        assert_eq!(a["effect"][0]["id"], "native.game.result");
        let params = &a["effect"][0]["params"];
        assert_eq!(params["outcome"], want);
        if line.starts_with("Target") {
            assert_eq!(params["player"]["slot"], 0);
            assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        }
    }
    reject(&[
        "Each player wins the game.",
        "You lose the game unless you draw a card.",
    ]);
}

/// REQ-ING-006. Attachment state belongs to a live object. Card and
/// stack selectors cannot infer it from printed type lines.
#[test]
fn attached_object_selectors() {
    for word in ["enchanted", "equipped", "modified"] {
        let a = snapshot(&format!("Destroy target {word} creature."));
        assert_eq!(
            a["targets"][0]["selector"]["conditions"][1]["kind"],
            word.to_ascii_uppercase()
        );
        let a = snapshot(&format!("Tap all un{word} creatures."));
        assert!(a["effect"][0]["objects"].to_string().contains("NOT"));
    }
    reject(&[
        "Return target modified creature card from your graveyard to your hand.",
        "Counter target enchanted creature spell.",
    ]);
}

/// REQ-ING-006. Choice belongs to each sacrificer. An entire graveyard
/// targets its player, never a collection of individual cards.
#[test]
fn player_choices_and_whole_graveyards() {
    let a = snapshot(
        "Target opponent sacrifices two creatures of their choice. That player loses 1 life.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    let ops = &a["effect"];
    assert_eq!(ops[0]["player"], ops[1]["player"]);
    assert_eq!(ops[0]["count"]["LITERAL"], 2);
    assert_eq!(ops[0]["selector"]["pred"], "IS_CREATURE");
    let b = snapshot("Each player sacrifices all nonbasic lands.");
    let sacrifice = &b["effect"][0];
    assert_eq!(sacrifice["count"]["COUNT"], sacrifice["selector"]);
    assert_eq!(sacrifice["player"]["players"], "ALL_PLAYERS");
    for text in [
        "Exile target player's graveyard.",
        "Exile all cards in target player's graveyard.",
        "Exile all creature cards from target opponent's graveyard.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let op = &a["effect"][0];
        assert_eq!(op["toZone"], "EXILE");
        assert_eq!(op["objects"]["zones"], json!(["GRAVEYARD"]));
        assert_eq!(
            op["objects"]["conditions"][1]["player"],
            json!({"ref":"TARGET","slot":0})
        );
    }
    for text in [
        "Exile your graveyard.",
        "Exile all graveyards.",
        "Exile each opponent's graveyard.",
        "Exile all artifact and enchantment cards from all graveyards.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["effect"][0]["objects"]["zones"][0], "GRAVEYARD");
    }
    reject(&[
        "Target opponent sacrifices an artifact of your choice.",
        "Exile target player's library.",
    ]);
}

/// REQ-ING-006. Calculated X is a value expression scoped to one action.
#[test]
fn calculated_amounts_and_bonuses() {
    let a = snapshot("Target creature gets +X/-X until end of turn, where X is its power.");
    let boost = &a["effect"][0]["effects"][0]["modification"];
    assert_eq!(
        boost["power"],
        json!({"ATTR":{"ref":"TARGET","slot":0,"attr":"POWER"}})
    );
    assert_eq!(boost["toughness"]["MATH"]["rhs"], boost["power"]);
    assert_eq!(boost["toughness"]["MATH"]["lhs"]["LITERAL"], -1);
    let a = snapshot("Target creature gets +X/+0 until end of turn.");
    assert_eq!(
        a["effect"][0]["effects"][0]["modification"]["power"]["MATH"]["rhs"],
        "X"
    );
    for line in [
        "Target creature gets +1/+1 for each land you control until end of turn.",
        "Target creature gets +1/+1 until end of turn for each land you control.",
        "Target creature gets +X/+X until end of turn, where X is the number of lands you control.",
    ] {
        let a = snapshot(line);
        let e = &a["effect"][0]["effects"][0];
        assert_eq!(
            e["modification"]["power"]["COUNT"]["zones"][0],
            "BATTLEFIELD"
        );
    }
    let a = snapshot("Draw X cards, where X is the amount of life you gained this turn.");
    assert_eq!(
        a["effect"][0]["count"]["HISTORY"]["LIFE_GAINED_THIS_TURN"]["player"]["ref"],
        "CONTROLLER"
    );
    let a = snapshot(
        "Synthetic Probe deals X damage to any target, where X is the number of creature cards in your graveyard.",
    );
    assert_eq!(a["effect"][0]["amount"]["COUNT"]["zones"][0], "GRAVEYARD");
    let a = snapshot(
        "Put X +1/+1 counters on target creature, where X is the number of cards in your hand.",
    );
    assert!(a["effect"][0]["count"] != "X");
    let a = snapshot("Destroy all artifacts and enchantments.");
    assert_eq!(a["effect"][0]["objects"]["op"], "OR");
    let a = snapshot("Destroy target nonartifact, nonblack creature.");
    assert_eq!(
        a["targets"][0]["selector"]["conditions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    reject(&[
        "Draw a card, where X is your life total.",
        "Draw X cards, where X is the number of mystery objects you control.",
        "Target creature gets +X/+0 until end of turn, where X is the future.",
    ]);
}

/// REQ-ING-006. The group restriction is not a restriction to the
/// controller's graveyard and does not target a player.
#[test]
fn single_graveyard_card_targets() {
    let a = snapshot("Exile up to three target cards from a single graveyard.");
    let slot = &a["targets"][0];
    assert_eq!(slot["singleGraveyard"], true);
    assert_eq!(slot["min"], 0);
    assert_eq!(slot["max"], 3);
    assert_eq!(slot["selector"]["zones"], json!(["GRAVEYARD"]));
    assert_eq!(slot["selector"]["pred"], "IS_CARD_OR_TOKEN");
    let b = snapshot("Exile up to three target cards from graveyards.");
    assert!(b["targets"][0].get("singleGraveyard").is_none());
    let c = snapshot("Exile two target creature cards from a single graveyard.");
    assert_eq!(c["targets"][0]["min"], 2);
    assert_eq!(c["targets"][0]["selector"]["pred"], "IS_CREATURE");
}

#[test]
fn req_ing_009_back_replacement_observes_transformed_objects_only() {
    let record=normalize_card(&json!({
        "oracle_id":"00000000-0000-0000-0000-000000000095",
        "name":"Synthetic Front // Synthetic Back",
        "layout":"transform",
        "card_faces":[
            {"name":"Synthetic Front","type_line":"Creature","mana_cost":"{1}","power":"1","toughness":"2","oracle_text":""},
            {"name":"Synthetic Back","type_line":"Creature","mana_cost":"","power":"2","toughness":"1","oracle_text":"If Synthetic Back would be put into a graveyard from anywhere, exile it instead."}
        ]
    })).unwrap();
    let parsed = Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&record);
    assert!(parsed.fully_parsed(), "{parsed:?}");
    let ast = serde_json::to_value(&parsed.abilities[1][0].ast[0]).unwrap();
    assert_eq!(ast["functionsIn"], json!(["STACK", "BATTLEFIELD"]));
    let ordinary = snapshot(
        "If Synthetic Probe would be put into a graveyard from anywhere, exile it instead.",
    );
    assert_eq!(ordinary["functionsIn"][0], "LIBRARY");
}

#[test]
fn req_ing_006_counter_stack_instances_and_destinations() {
    for (noun, kind) in [
        ("activated ability", "ACTIVATED"),
        ("triggered ability", "TRIGGERED"),
        ("activated or triggered ability", "ABILITY"),
        ("spell or ability", "SPELL_OR_ABILITY"),
        (
            "spell, activated ability, or triggered ability",
            "SPELL_OR_ABILITY",
        ),
    ] {
        let a = snapshot(&format!("Counter target {noun} an opponent controls."));
        assert_eq!(a["targets"][0]["stackKind"], kind);
        assert_eq!(
            a["targets"][0]["selector"]["player"]["ref"],
            "EACH_OPPONENT"
        );
        assert_eq!(a["effect"][0]["abilities"], true);
        assert_eq!(a["effect"][0]["objects"]["slot"], 0);
    }
    for (action, zone) in [
        ("exile it", "EXILE"),
        ("put it on top of its owner's library", "LIBRARY_TOP"),
        (
            "put it on the bottom of its owner's library",
            "LIBRARY_BOTTOM",
        ),
        ("put it into its owner's hand", "HAND"),
    ] {
        let a = snapshot(&format!(
            "Counter target creature spell unless its controller pays {{2}}. If that spell is countered this way, {action} instead of into that player's graveyard."
        ));
        assert_eq!(a["effect"][0]["destination"], zone);
        assert!(a["effect"][0]["unless"].is_array());
        assert!(a["effect"][0].get("abilities").is_none());
    }
    let scaled = snapshot(
        "Counter target spell unless its controller pays {2} for each card in your graveyard.",
    );
    assert_eq!(
        scaled["effect"][0]["genericUnless"]["MATH"]["lhs"]["LITERAL"],
        2
    );
    let copy = snapshot("Copy target spell. You may choose new targets for the copy.");
    assert_eq!(copy["effect"][0]["newTargets"], true);
    assert_eq!(copy["targets"][0]["stackKind"], "SPELL");
    let redirect = snapshot("You may choose new targets for target spell or ability.");
    assert!(redirect.to_string().contains("CHANGE_TARGETS"));
    reject(&[
        "Counter target activated ability. If that spell is countered this way, exile it instead of putting it into its owner's graveyard.",
        "Counter target spell unless its controller pays {U} for each card in your graveyard.",
        "Counter target spell. If that spell is countered this way, exile it and draw a card.",
    ]);
}

#[test]
fn req_ing_006_prepared_requires_its_source() {
    let entry = snapshot("Synthetic Probe enters prepared.");
    assert_eq!(entry["match"]["event"], "ENTERS");
    assert_eq!(entry["replaceWith"][0]["set"]["prepared"], true);
    let effect = snapshot("When Synthetic Probe attacks, it becomes prepared.");
    assert_eq!(effect["effect"][0]["kind"], "prepared");
    assert_eq!(effect["effect"][0]["to"]["ref"], "SELF");
    let timed = snapshot(
        "At the beginning of your upkeep, if Synthetic Probe isn't prepared, it becomes prepared.",
    );
    assert_eq!(timed["effect"][0]["value"], true);
    reject(&[
        "It becomes prepared.",
        "Whenever a creature attacks, it becomes prepared.",
    ]);
}

/// REQ-ING-006, REQ-DSL-008. CR 205.1, 613.1, 613.4b.
#[test]
fn req_ing_006_temporary_characteristics_and_type_retention() {
    let a = snapshot(
        "Target creature loses all abilities and has base power and toughness 0/1 until end of turn.",
    );
    let parts = &a["effect"][0]["effects"];
    assert_eq!(parts[0]["modification"]["op"], "REMOVE_ALL_ABILITIES");
    assert_eq!(parts[1]["layer"], "7b");
    assert_eq!(parts[1]["modification"]["toughness"], 1);
    assert_eq!(parts[1]["affected"], parts[0]["affected"]);
    let a = snapshot(
        "Until end of turn, target land becomes a 4/3 red and green Beast creature with trample. It's still a land.",
    );
    let parts = a["effect"][0]["effects"].as_array().unwrap();
    let step =
        |layer: &str| parts.iter().find(|p| p["layer"] == layer).unwrap()["modification"].clone();
    assert_eq!(step("4")["op"], "ADD_TYPES");
    assert_eq!(step("4")["subtypes"], json!(["Beast"]));
    assert_eq!(step("5")["colors"], json!(["R", "G"]));
    assert_eq!(step("6")["ability"]["keyword"], "TRAMPLE");
    assert_eq!(step("7b")["power"], 4);
    let a = snapshot(
        "Target creature becomes a blue Frog with base power and toughness 1/1 until end of turn.",
    );
    let types = &a["effect"][0]["effects"][1]["modification"];
    assert_eq!(types["op"], "SET_TYPES");
    assert_eq!(types["subtypes"], json!(["Frog"]));
    assert!(types.get("cardTypes").is_none());
    let a = snapshot(
        "Up to one other target creature has base power and toughness 4/4 until end of turn.",
    );
    assert_eq!(a["targets"][0]["min"], 0);
    assert!(a["targets"][0]["selector"].to_string().contains("SAME_AS"));
    let a = snapshot("Target creature gains protection from blue until end of turn.");
    assert_eq!(
        a["effect"][0]["effects"][0]["modification"]["ability"]["keyword"],
        "PROTECTION"
    );
    let a = snapshot(
        "Target creature becomes a 3/3 green Beast creature in addition to its other colors and types until end of turn.",
    );
    let parts = a["effect"][0]["effects"].as_array().unwrap();
    assert!(
        parts
            .iter()
            .any(|p| p["modification"]["op"] == "ADD_COLORS")
    );
    assert!(parts.iter().any(|p| p["modification"]["op"] == "ADD_TYPES"));
    reject(&[
        "Target creature becomes a synthetic invalid type until end of turn.",
        "Target creature becomes a copy of a creature until end of turn.",
        "Target creature becomes a 3/3 creature with flying and a secret ability until end of turn.",
        "Target land has base power and toughness 3/3 until end of turn. It's still a land.",
    ]);
}

#[test]
fn req_ing_010_printed_token_names_and_permanent_types() {
    let inline = |text: &str| snapshot(text)["effect"][0]["inline"].clone();
    let guard = inline(
        "Create a tapped 2/2 white Soldier creature token named Practice Guard with vigilance.",
    );
    assert_eq!(guard["name"], "Practice Guard");
    assert_eq!(guard["abilities"], json!(["vigilance"]));
    let elf = inline("Create Seedling of Dawn, a legendary 1/1 green Elf creature token.");
    assert_eq!(elf["name"], "Seedling of Dawn");
    assert_eq!(elf["supertypes"], json!(["Legendary"]));
    let stone = inline("Create a colorless Equipment artifact token named Marker Stone.");
    assert_eq!(stone["name"], "Marker Stone");
    assert_eq!(stone["cardTypes"], json!(["Artifact"]));
    assert!(stone.get("power").is_none());
    reject(&[
        "Create a 1/1 white Bird creature token named Example and draw three cards.",
        "Create a white Bird creature token.",
        "Create a 4/4 artifact token.",
        "Create a colorless Equipment artifact token named First named Second.",
    ]);
}

/// REQ-ING-006, CR 615.2, 615.7, 615.10.
#[test]
fn req_ing_006_chosen_source_and_fixed_turn_shields() {
    let chosen = snapshot(
        "The next time a green or blue source of your choice would deal combat damage to target creature this turn, prevent that damage.",
    );
    let op = &chosen["effect"][0];
    assert_eq!(op["chooseSource"], true);
    assert_eq!(op["nextTime"], true);
    assert_eq!(op["combatOnly"], true);
    assert_eq!(op["source"]["op"], "OR");
    assert_eq!(op["recipients"]["ref"], "TARGET");
    assert_eq!(chosen["targets"].as_array().unwrap().len(), 1);
    let whole = snapshot(
        "Prevent all damage that would be dealt to you this turn by a source of your choice.",
    );
    assert_eq!(whole["effect"][0]["chooseSource"], true);
    assert!(whole["effect"][0]["nextTime"].is_null());
    let variable =
        snapshot("{X}{W}: Prevent the next X damage that would be dealt to any target this turn.");
    assert_eq!(variable["effect"][0]["amount"], "X");
    reject(&[
        "The next time a teal source of your choice would deal damage this turn, prevent that damage.",
    ]);
    // CR 615.5: the additional effect belongs to the same single use.
    let drawing = snapshot(
        "The next time a source of your choice would deal damage to you this turn, prevent that damage and draw a card.",
    );
    let rule = &drawing["effect"][0]["body"][0]["effects"][0];
    assert_eq!(rule["uses"], 1);
    assert_eq!(rule["ability"]["replaceWith"][0]["op"], "PREVENT");
    assert_eq!(
        rule["ability"]["replaceWith"][1]["instructions"][0]["op"],
        "DRAW"
    );
}

#[test]
fn req_ing_006_source_and_per_event_prevention() {
    let by =
        snapshot("Prevent all combat damage that would be dealt by target creature this turn.");
    assert_eq!(by["effect"][0]["source"], json!({"ref":"TARGET","slot":0}));
    assert_eq!(by["effect"][0]["combatOnly"], true);
    let both = snapshot(
        "Prevent all damage that would be dealt to and dealt by target creature this turn.",
    );
    assert_eq!(both["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        both["effect"][0]["body"][0]["recipients"],
        both["effect"][0]["body"][1]["source"]
    );
    let static_pair =
        parse("Prevent all combat damage that would be dealt to and dealt by enchanted creature.");
    assert!(static_pair.fully_parsed(), "{static_pair:?}");
    assert_eq!(static_pair.abilities[0][0].ast.len(), 2);
    let r = snapshot(
        "If a source an opponent controls would deal damage to you, prevent 2 of that damage.",
    );
    assert_eq!(
        r["match"]["filters"]["source"]["player"]["ref"],
        "EACH_OPPONENT"
    );
    assert_eq!(r["replaceWith"][0]["amount"], json!({"LITERAL":2}));
    let r = snapshot(
        "Prevent all noncombat damage that would be dealt to other creatures you control.",
    );
    assert_eq!(r["match"]["filters"]["combat"], false);
    reject(&[
        "Prevent all combat damage that would be dealt by target creature next turn.",
        "Prevent all damage that would be dealt to you by unknown things.",
    ]);
}

#[test]
fn req_ing_010_copy_token_characteristics_and_grants() {
    let effect = |text: &str| snapshot(text)["effect"][0].clone();
    let op = effect(
        "Create a token that's a copy of target creature, except it's not legendary and it's a 3/2 Bird artifact in addition to its other types.",
    );
    assert_eq!(op["op"], "CREATE_COPY_TOKEN");
    assert_eq!(
        op["except"],
        json!({"removeSupertypes":["Legendary"],"power":3,"toughness":2,"addSubtypes":["Bird"],"addCardTypes":["Artifact"]})
    );
    let free =
        effect("Create a token that's a copy of target creature, except it has no mana cost.");
    assert_eq!(free["except"], json!({"noManaCost":true}));
    let granted = effect(
        r#"Create a token that's a copy of target artifact, except it has haste and "When this artifact enters, draw a card.""#,
    );
    assert_eq!(
        granted["except"]["compiledAbilities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    reject(&[
        "Create a token that's a copy of target creature, except it has haste and something.",
        "Create a token that's a copy of target creature, except it isn't legendary and it isn't legendary.",
        "Create a token that's a copy of target creature, except it's a 2/2 UnknownType in addition to its other types.",
    ]);
}

#[test]
fn req_ing_009_token_groups_count_once_and_copy_a_single_batch() {
    let prefix =
        snapshot("For each artifact you control, create two 1/1 blue Bird creature tokens.");
    let suffix =
        snapshot("Create two 1/1 blue Bird creature tokens for each artifact you control.");
    assert_eq!(prefix["effect"], suffix["effect"]);
    assert_eq!(prefix["effect"][0]["count"]["MATH"]["op"], "MUL");
    let copies = snapshot(
        "For each creature you control, create a token that's a copy of that creature. Those tokens gain haste. Exile them at the beginning of the next end step.",
    );
    assert_eq!(copies["effect"][0]["op"], "CREATE_COPY_TOKEN");
    assert_eq!(copies["effect"][0]["of"]["zones"], json!(["BATTLEFIELD"]));
    assert!(copies["effect"][0]["except"]["rememberAs"].is_string());
    assert_eq!(copies["effect"].as_array().unwrap().len(), 3);
    reject(&[
        "For each artifact you control, create a token that's a copy of that creature.",
        "For each artifact you control, create a token that's a copy of target artifact.",
        "For each creature you control, create a 1/1 green Elf creature token for each land you control.",
    ]);
}

#[test]
fn req_ing_009_token_quote_types_and_created_counters() {
    let land = snapshot(
        r#"Create a tapped Planet land token named Practice Planet with "{T}: Add one mana of any color.""#,
    );
    let spec = &land["effect"][0]["inline"];
    assert_eq!(spec["name"], "Practice Planet");
    assert_eq!(spec["cardTypes"], json!(["Land"]));
    assert!(spec["compiledAbilities"][0].get("kind").is_some());
    let toxin = snapshot(
        r#"Create a 2/2 green Elf creature token with toxic 2 and "This creature can't block.""#,
    );
    let abilities = &toxin["effect"][0]["inline"]["compiledAbilities"];
    assert_eq!(abilities[0]["params"]["n"], 2);
    assert_eq!(abilities[1]["kind"], "STATIC");
    let token = snapshot("Create a 0/0 blue Bird creature token. Put X +1/+1 counters on it.");
    let steps = token["effect"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[1]["op"], "PUT_COUNTERS");
    assert_eq!(steps[1]["objects"]["ref"], "REMEMBERED");
    assert_eq!(
        steps[1]["objects"]["key"],
        steps[0]["modifiers"]["rememberAs"]
    );
    assert_eq!(steps[1]["count"], "X");
    reject(&[
        "Create a 1/1 blue Bird creature token. Put two +1/+1 counters on each of them.",
        "Create two 1/1 blue Bird creature tokens. Put two +1/+1 counters on it.",
    ]);
}

/// REQ-ING-006. Both halves of a hyphenated number must be a valid place value.
#[test]
fn counts_recognize_longer_words_and_digits() {
    for (word, expected) in [
        ("eleven", 11),
        ("fourteen", 14),
        ("eighteen", 18),
        ("twenty", 20),
        ("twenty-one", 21),
        ("fifty", 50),
        ("eighty-eight", 88),
        ("ninety-nine", 99),
        ("one hundred", 100),
        ("101", 101),
    ] {
        let ast = snapshot(&format!("Draw {word} cards."));
        assert_eq!(ast["effect"][0]["count"]["LITERAL"], expected);
    }
    reject(&[
        "Draw eleven-six cards.",
        "Draw ninety-ten cards.",
        "Draw twenty-0 cards.",
        "Draw one-two cards.",
    ]);
}

/// REQ-ING-006, REQ-ING-009. The chooser, owner's library, target
/// slot and remembered card remain independent across all clauses.
#[test]
fn inspected_groups_and_play_windows() {
    let a = snapshot(
        "Look at the top five cards of target opponent's library, then put them back in any order.",
    );
    assert_eq!(a["effect"][0]["objects"]["player"]["slot"], 0);
    assert_eq!(a["effect"][2]["choice"]["kind"], "ORDER");
    assert_eq!(a["effect"][2]["choice"]["chooser"]["ref"], "CONTROLLER");
    let a = snapshot(
        "Exile the top three cards of your library. Choose one of them. Until the end of your next turn, you may play that card.",
    );
    assert_eq!(a["effect"][2]["op"], "CHOOSE_FROM");
    assert_eq!(a["effect"][2]["choice"]["min"]["LITERAL"], 1);
    assert_eq!(
        a["effect"][2]["choice"]["candidates"]["SELECTOR"]["key"],
        a["effect"][0]["key"]
    );
    assert_eq!(
        a["effect"][2]["body"][0]["objects"]["var"],
        a["effect"][2]["bind"]
    );
    let a = snapshot(
        "Exile the top two cards of target opponent's library. Until your next end step, you may play those cards.",
    );
    assert_eq!(a["effect"][2]["duration"]["step"], "END");
    assert_eq!(a["effect"][2]["who"]["ref"], "CONTROLLER");
    let a = snapshot(
        "Reveal the top card of your library. If it's a land card, put it onto the battlefield. Otherwise, put it into your hand.",
    );
    assert_eq!(a["effect"][2]["toZone"], "BATTLEFIELD");
    assert_eq!(a["effect"][3]["objects"]["key"], a["effect"][0]["key"]);
    for text in [
        "Look at the top two cards of your library. Put one of them into your graveyard.",
        "Look at the top card of target player's library. You may put that card into their graveyard.",
        "Look at the top four cards of your library, then put them back in any order. You may shuffle.",
        "Look at the top five cards of target opponent's library, then exile one of them.",
        "Look at the top card of your library. If it's a land card, you may put it onto the battlefield tapped.",
        "Look at the top card of your library. If it's a land card, you may reveal it and put it into your hand.",
        "Look at the top four cards of your library. You may reveal a noncreature, nonland card from among them and put it into your hand. Put the rest into your graveyard.",
        "Look at the top four cards of your library. Put one of them into your hand, and exile the rest.",
    ] {
        snapshot(text);
    }
    reject(&[
        "Look at the top card of target player's library. You may put that card into your graveyard.",
        "Look at the top three cards of your library. If it's a land card, put it onto the battlefield.",
        "Look at the top card of your library. If it's a creature card, you may put it onto the battlefield. Otherwise, put it into your hand.",
    ]);
}

#[test]
fn revealed_value_is_captured_before_the_move() {
    let a = snapshot(
        "Reveal the top card of your library and put that card into your hand. You lose life equal to its mana value.",
    );
    let e = &a["effect"];
    assert_eq!(e[2]["value"]["AGGREGATE"]["attr"], "MANA_VALUE");
    assert_eq!(e[3]["toZone"], "HAND");
    assert_eq!(e[4]["amount"]["MEMORY"], e[2]["key"]);
}

#[test]
fn req_ing_009_counter_actions_preserve_counts_groups_and_timing() {
    let op = |text: &str| snapshot(text)["effect"][0].clone();
    let gain = op("Whenever you gain life, put that many +1/+1 counters on target creature.");
    assert_eq!(gain["count"], json!({"MEMORY":"event.amount"}));
    let many = op(
        "Put two +1/+1 counters on each of up to three target creatures for each artifact you control.",
    );
    assert_eq!(many["count"]["MATH"]["op"], "MUL");
    let amount = op("Put a number of charge counters on target artifact equal to its mana value.");
    assert_eq!(amount["count"]["ATTR"]["attr"], "MANA_VALUE");
    assert_eq!(amount["count"]["ATTR"]["slot"], 0);
    let group = op(
        "Put a number of +1/+1 counters equal to the number of creatures you control on target creature.",
    );
    assert!(group["count"]["COUNT"].is_object());
    let paired = snapshot("Tap up to two target creatures. Put a stun counter on each of them.");
    assert_eq!(
        paired["effect"][1]["objects"],
        paired["effect"][0]["objects"]
    );
    let double = op("Double the number of charge counters on target artifact.");
    assert_eq!(double["op"], "COPY_COUNTERS");
    assert_eq!(double["kind"], "charge");
    assert_eq!(double["objects"]["slot"], 0);
    let removal = op("Remove all charge counters from target artifact.");
    assert_eq!(
        removal["count"]["ATTR"]["attr"],
        json!({"COUNTERS":"charge"})
    );
    let sweep = op("Remove all charge counters from each artifact.");
    assert_eq!(sweep["op"], "REMOVE_SELECTED_COUNTERS");
    assert_eq!(sweep["kind"], "charge");
    assert!(sweep.get("count").is_none() && sweep.get("upTo").is_none());
    assert!(sweep["objects"].to_string().contains("Artifact"));
    let transfer = op("Move all +1/+1 counters from target creature onto target artifact.");
    assert_eq!(transfer["op"], "MOVE_COUNTERS");
    assert_eq!(transfer["from"]["slot"], 0);
    assert_eq!(transfer["to"]["slot"], 1);
    assert_eq!(transfer["count"]["ATTR"]["slot"], 0);
    let delayed = op("Whenever this creature attacks, put a +1/+1 counter on it at end of combat.");
    assert_eq!(delayed["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(delayed["effect"][0]["objects"]["var"], "$scheduledObjects");
    assert!(delayed["captures"]["$scheduledObjects"].is_object());
    reject(&[
        "Move two +1/+1 counters from each creature onto target creature.",
        "Put that many +1/+1 counters on target creature.",
        "Put a charge counter on each of them.",
        "Put a charge counter on him.",
        "Put a counter on target creature.",
        "Put a +1/+1 counter on target creature at end of upkeep.",
    ]);
}

/// REQ-ING-009. Scope top-card characteristics to this reveal.
/// Each library contributes its own independently bounded selection.
#[test]
fn per_library_look_and_reveal_condition() {
    let a = snapshot("Look at the top card of each player's library.");
    assert_eq!(a["effect"][0]["op"], "FOR_EACH");
    assert_eq!(
        a["effect"][0]["body"][0]["objects"]["player"]["var"],
        a["effect"][0]["bind"]
    );
    let a = snapshot(
        "Reveal the top card of your library. If it's a land card, draw a card. Otherwise, you lose 2 life.",
    );
    assert_eq!(a["effect"][2]["op"], "IF");
    assert_eq!(a["effect"][2]["else"][0]["op"], "LOSE_LIFE");
    let a = snapshot(
        "Reveal the top card of your library. You gain life equal to that card's mana value.",
    );
    assert_eq!(a["effect"][2]["amount"]["AGGREGATE"]["attr"], "MANA_VALUE");
    for t in [
        "Reveal the top card of your library. If a creature card is revealed this way, draw a card.",
        "Reveal the top card of your library. If it's an artifact card, put it into your hand. Otherwise, put it into your graveyard.",
        "Reveal the top five cards of your library. Put all land cards from among them onto the battlefield and the rest into your hand.",
        "Exile the top two cards of your library. Until the beginning of your next upkeep, you may play those cards.",
        "Exile the top X cards of your library, where X is Synthetic Probe's power. You may play those cards this turn.",
    ] {
        snapshot(t);
    }
    reject(&[
        "Look at the top card of your library. If a land card is revealed this way, draw a card.",
        "Reveal the top two cards of your library. You gain life equal to that card's mana value.",
    ]);
}

/// REQ-ING-006. A resolving choice must retain one shared target.
/// Random selection is still a discard with a specified count.
#[test]
fn resolution_tap_and_random_discard() {
    let a = snapshot("You may tap or untap target creature.");
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert!(a.get("modes").is_none());
    let choice = &a["effect"][0]["body"][0]["body"][0];
    assert_eq!(choice["op"], "CHOOSE_MODE");
    for (index, action) in ["TAP", "UNTAP"].iter().enumerate() {
        assert_eq!(choice["modes"][index]["effect"][0]["action"], *action);
        assert_eq!(choice["modes"][index]["effect"][0]["objects"]["slot"], 0);
    }
    let a = snapshot("Draw a card, then discard two cards at random.");
    assert_eq!(a["effect"][1]["op"], "DISCARD");
    assert_eq!(a["effect"][1]["choice"]["random"], true);
    assert_eq!(a["effect"][1]["count"]["LITERAL"], 2);
    let a = snapshot("Target opponent discards a card at random, then discards a card.");
    assert_eq!(a["effect"][0]["player"]["slot"], 0);
    assert_eq!(a["effect"][1]["player"]["slot"], 0);
    assert!(a["effect"][1].get("choice").is_none());
    snapshot("When Synthetic Probe enters, you may tap or untap target permanent.");
    snapshot("Tap or untap another target artifact.");
    snapshot("Two target creatures each get +2/+2 until end of turn.");
    reject(&[
        "You may tap or untap two target creatures.",
        "Target player draws two cards at random.",
    ]);
}

/// REQ-ING-006, REQ-EVENT-001. All recipients are one damage event batch.
#[test]
fn damage_controller_and_group() {
    let a = snapshot("Synthetic Probe deals 3 damage to target creature and its controller.");
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    let parts = &a["effect"][0]["recipients"]["conditions"];
    assert_eq!(parts[0]["slot"], 0);
    assert_eq!(parts[1]["conditions"][1]["of"]["slot"], 0);
    for t in [
        "Synthetic Probe deals 1 damage to each creature and each planeswalker.",
        "Synthetic Probe deals 2 damage to each creature, each planeswalker, and each player.",
        "Synthetic Probe deals 3 damage to each opponent and each creature your opponents control.",
    ] {
        let a = snapshot(t);
        assert_eq!(a["effect"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["recipients"]["op"], "OR");
    }
    reject(&["Synthetic Probe deals 3 damage to each creature and its controller."]);
}

/// REQ-ING-006, REQ-DSL-010. CR 120.2b, 608.2h. Additional amounts
/// do not introduce additional actions or unnecessary targets.
#[test]
fn damage_group_preserves_every_assignment() {
    for line in [
        "Synthetic Probe deals 4 damage to any target and 1 damage to you.",
        "{2}, {T}: Synthetic Probe deals 4 damage to any target and 1 damage to you.",
        "When Synthetic Probe enters, it deals 4 damage to any target and 1 damage to you.",
    ] {
        let a = snapshot(line);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["op"], "DEAL_DAMAGE_GROUP");
        let assignments = &a["effect"][0]["body"];
        assert_eq!(assignments[0]["amount"]["LITERAL"], 4);
        assert_eq!(assignments[0]["recipients"]["slot"], 0);
        assert_eq!(assignments[1]["amount"]["LITERAL"], 1);
        assert_eq!(assignments[1]["recipients"]["ref"], "CONTROLLER");
    }
    let a =
        snapshot("{T}: Synthetic Probe deals 3 damage to target creature and 2 damage to itself.");
    assert_eq!(a["effect"][0]["body"][1]["recipients"]["ref"], "SELF");
    let a = snapshot(
        "Synthetic Probe deals 3 damage to target player, 2 damage to target creature, and 1 damage to you.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 2);
    assert_eq!(a["effect"][0]["body"][1]["recipients"]["slot"], 1);
    let paid = snapshot(
        "Synthetic Probe deals 3 damage to any target and 1 damage to you unless you pay {3}.",
    );
    assert_eq!(paid["effect"][0]["op"], "UNLESS");
    assert_eq!(paid["effect"][0]["body"][0]["op"], "DEAL_DAMAGE_GROUP");
    assert_eq!(
        paid["effect"][0]["body"][0]["body"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    reject(&[
        "Synthetic Probe deals 3 damage to target player, 1 damage to you.",
        "Synthetic Probe deals 3 damage to any target and 1 damage to you unless you pay {QW}.",
    ]);
}

#[test]
fn req_ing_009_copy_counters_binds_the_departing_permanent() {
    let all = snapshot("Double the number of each kind of counter on each creature you control.");
    assert_eq!(all["effect"][0]["op"], "COPY_COUNTERS");
    assert!(all["effect"][0].get("kind").is_none());
    assert!(all["effect"][0].get("from").is_none());
    let own = snapshot("Double the number of each kind of counter you have.");
    assert_eq!(own["effect"][0]["objects"]["ref"], "CONTROLLER");
    for text in [
        "When this creature dies, put its counters on target artifact.",
        "Whenever another creature you control dies, if it had counters on it, put its counters on this creature.",
    ] {
        let death = snapshot(text);
        assert_eq!(
            death["trigger"]["event"]["bind"]["object"],
            "$eventConditionSubject"
        );
        assert_eq!(death["effect"][0]["from"]["var"], "$eventConditionSubject");
    }
    reject(&[
        "At the beginning of your upkeep, put its counters on target creature.",
        "When this creature enters, put its counters on target creature.",
        "Whenever one or more creatures die, put its counters on target creature.",
    ]);
}

#[test]
fn req_ing_009_announced_distributions_use_one_group() {
    for (text, op, min, max) in [
        (
            "Distribute four charge counters among one, two, or three target artifacts.",
            "PUT_COUNTERS",
            1,
            3,
        ),
        (
            "When this creature enters, distribute two +1/+1 counters among any number of target creatures you control.",
            "PUT_COUNTERS",
            0,
            2,
        ),
        (
            "Distribute three charge counters among up to two other target artifacts.",
            "PUT_COUNTERS",
            0,
            2,
        ),
        (
            "This spell deals 4 damage divided as you choose among any number of targets.",
            "DEAL_DAMAGE",
            0,
            4,
        ),
        (
            "Deal 3 damage divided as you choose among one or two target creatures.",
            "DEAL_DAMAGE",
            1,
            2,
        ),
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["targets"][0]["min"], min);
        assert_eq!(a["targets"][0]["max"], max);
        assert_eq!(a["effect"][0]["op"], op);
        assert_eq!(a["effect"][0]["divided"], true);
    }
    reject(&[
        "Distribute two charge counters among three target artifacts.",
        "Distribute three charge counters among one or three target artifacts.",
        "Deal 3 damage divided evenly among target creatures.",
    ]);
}

#[test]
fn req_ing_009_choice_and_counter_subjects_have_distinct_scopes() {
    let chosen = snapshot("Put a charge counter on another artifact you control.");
    assert!(chosen.get("targets").is_none());
    let choice = &chosen["effect"][0];
    assert_eq!(choice["op"], "CHOOSE_FROM");
    assert_eq!(choice["body"][0]["objects"]["var"], choice["bind"]);
    let divided =
        snapshot("Distribute four charge counters among any number of artifacts you control.");
    assert!(divided.get("targets").is_none());
    assert_eq!(divided["effect"][0]["choice"]["max"]["LITERAL"], 4);
    assert_eq!(divided["effect"][0]["body"][0]["divided"], true);
    let same = snapshot(
        "Tap up to three target creatures. Put a stun counter on each of those creatures.",
    );
    assert_eq!(same["targets"].as_array().unwrap().len(), 1);
    assert_eq!(same["effect"][1]["objects"]["slot"], 0);
    reject(&[
        "Tap up to two target lands. Put a charge counter on each of those creatures.",
        "Put a stun counter on each of those creatures.",
    ]);
}

/// REQ-ING-006, REQ-TURN-002. CR 508.1c-d, 509.1b-c, 611.2c.
#[test]
fn temporary_combat_rules_distinguish_each_blocker_from_one_block() {
    let effect = |text: &str| snapshot(text)["effect"][0].clone();
    let all = effect("All creatures able to block target creature this turn do so.");
    let any = effect("Target creature must be blocked this turn if able.");
    for rule in [&all, &any] {
        assert_eq!(rule["duration"]["kind"], "UNTIL_END_OF_TURN");
        assert_eq!(rule["effects"][0]["kind"], "BLOCK_REQUIREMENT");
        assert_eq!(rule["effects"][0]["attackers"]["slot"], 0);
    }
    assert_eq!(any["effects"][0]["perAttacker"], true);
    assert!(all["effects"][0].get("perAttacker").is_none());
    let pair = effect("{4}: Target creature blocks Synthetic Probe this turn if able.");
    assert_eq!(pair["effects"][0]["blockers"]["slot"], 0);
    assert_eq!(pair["effects"][0]["attackers"]["ref"], "SELF");
    let pair = effect("{3}: Target creature can't block Synthetic Probe this turn.");
    assert_eq!(pair["effects"][0]["kind"], "BLOCK_RESTRICTION");
    assert_eq!(pair["effects"][0]["attackers"]["ref"], "SELF");
    let attack = effect("Target creature attacks target opponent this turn if able.");
    assert_eq!(attack["effects"][0]["attackers"]["slot"], 0);
    assert_eq!(attack["effects"][0]["attackTarget"]["slot"], 1);
    let both = effect("Target creature can't attack or block this turn.");
    assert_eq!(both["effects"][0]["kind"], "ATTACK_RESTRICTION");
    assert_eq!(both["effects"][1]["kind"], "BLOCK_RESTRICTION");
    let capacity =
        effect("When Synthetic Probe enters, it can block two additional creatures this turn.");
    assert_eq!(capacity["effects"][0]["additional"], 2);
    let exception = effect(
        "{2}: Synthetic Probe gets +4/+0 until end of turn and can attack this turn as though it didn't have defender.",
    );
    assert_eq!(exception["effects"][1]["ignore"], "DEFENDER");
    let group = effect("Creatures without flying can't block this turn.");
    assert_eq!(group["effects"][0]["blockers"]["zones"][0], "BATTLEFIELD");
    reject(&[
        "Target creature blocks this turn if able unless you control an unknown.",
        "Target creature attacks each opponent this turn if able.",
        "Target creature blocks two additional creatures this turn if able.",
        "Target creature can attack this turn as though it didn't have flying.",
    ]);
}

/// REQ-ING-006, REQ-ING-009. A granted ability has its own source,
/// identity, and target list even in a compound temporary modification.
#[test]
fn req_ing_009_temporary_quoted_abilities_and_boosts() {
    let a = snapshot(
        r#"Until end of turn, target creature gets +2/+1 and gains flying and "{T}: Tap target creature.""#,
    );
    let c = &a["effect"][0];
    assert_eq!(c["duration"]["kind"], "UNTIL_END_OF_TURN");
    let parts = c["effects"].as_array().unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0]["modification"]["power"], 2);
    assert_eq!(parts[1]["modification"]["ability"]["keyword"], "FLYING");
    assert_eq!(parts[2]["modification"]["ability"]["kind"], "ACTIVATED");
    let grant = &parts[2]["modification"]["ability"];
    assert_eq!(grant["targets"].as_array().unwrap().len(), 1);
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(grant["effect"][0]["objects"]["slot"], 0);
    assert!(grant.get("textSpan").is_none());
    for text in [
        r#"Target land gains "{T}: Add {G}{G}" until end of turn."#,
        r#"Until end of turn, creatures you control gain "{1}: Regenerate this creature.""#,
        r#"Until end of turn, all creatures gain "Whenever this creature attacks, you gain 1 life.""#,
        "Until end of turn, target creature loses defender and gains flying.",
        "Until end of turn, target creature gets +1/+1 for each creature you control and gains vigilance.",
        "Until your next turn, target creature has lifelink and gets +1/+2.",
    ] {
        let _ = snapshot(text);
    }
    reject(&[
        r#"Until end of turn, target creature gains "Draw two cards.""#,
        r#"Until end of turn, target creature gains "{T}: Regenerate Synthetic Probe.""#,
        r#"Target land gains "{T}: Add {G}. Also invent a resource." until end of turn."#,
        "Until end of turn, creatures you control get +1/+1 and gain flying until your next turn.",
    ]);
}

#[test]
fn req_ing_009_move_entry_uses_modifiers_before_detection() {
    let action = &snapshot(
        "Return target creature card from your graveyard to the battlefield tapped and attacking with an additional +1/+1 counter on it.",
    )["effect"][0];
    assert_eq!(action["op"], "MOVE");
    assert_eq!(action["entryCounters"]["+1/+1"]["LITERAL"], 1);
    assert_eq!(action["attacking"], true);
    assert_eq!(action["tapped"], true);
    let blink = snapshot(
        "Exile target artifact, then return that card to the battlefield under its owner's control with two charge counters on it.",
    );
    assert_eq!(blink["effect"][2]["entryCounters"]["charge"]["LITERAL"], 2);
    let paid = snapshot(
        "Put a creature card from your hand onto the battlefield with a finality counter and a stun counter on it.",
    );
    let op = &paid["effect"][0];
    assert_eq!(op["entryCounters"]["finality"]["LITERAL"], 1);
    assert_eq!(op["entryCounters"]["stun"]["LITERAL"], 1);
    let group = snapshot(
        "Return up to two target creature cards from your graveyard to the battlefield with a charge counter on each.",
    );
    assert_eq!(group["effect"][0]["entryCounters"]["charge"]["LITERAL"], 1);
    reject(&[
        "Return target creature card from your graveyard to the battlefield with a charge counter on each.",
        "Return target artifact card from your graveyard to the battlefield with a stun counter and a stun counter on it.",
        "Put a creature card from your hand onto the battlefield tapped and attacking target player.",
    ]);
}

/// REQ-ING-009. Calculated characteristics include the instruction's own
/// subject even if announcing it required no targets.
#[test]
fn req_ing_009_calculated_self_values() {
    for text in [
        "{3}: Synthetic Probe gets +X/+0 until end of turn, where X is its power.",
        "{3}: Synthetic Probe gets +X/+X until end of turn, where X is its toughness.",
    ] {
        let a = snapshot(text);
        let value = &a["effect"][0]["effects"][0]["modification"]["power"]["ATTR"];
        assert_eq!(value["ref"], "SELF");
        assert_eq!(
            value["attr"],
            if text.ends_with("power.") {
                "POWER"
            } else {
                "TOUGHNESS"
            }
        );
    }
    let a = snapshot("{3}: Put X +1/+1 counters on Synthetic Probe, where X is its power.");
    assert_eq!(a["effect"][0]["count"]["ATTR"]["ref"], "SELF");
    reject(&[
        "Creatures you control get +X/+X until end of turn, where X is its power.",
        "Put X +1/+1 counters on each creature, where X is its power.",
    ]);
}

/// REQ-ING-009, CR 608.2h. Only a mandatory, unambiguous paid
/// object carries its last characteristics to these instructions.
#[test]
fn req_ing_009_paid_object_resolution_scope() {
    for text in [
        "You may sacrifice a creature. If you do, you gain life equal to the sacrificed creature's toughness.",
        "When Synthetic Probe enters, you may discard a card. If you do, draw cards equal to the discarded card's mana value.",
        "Sacrifice a creature. If you do, you gain life equal to the sacrificed creature's power.",
    ] {
        let card = parse(text);
        assert!(card.fully_parsed(), "{text}: {card:?}");
        let ability = json!(card.abilities[0][0].ast[0]);
        assert!(
            ability["effect"][0]["ifPaid"]
                .to_string()
                .contains("cost.object.")
        );
    }
    reject(&[
        "You may sacrifice a creature. If you don't, you gain life equal to the sacrificed creature's toughness.",
        "You may sacrifice two creatures. If you do, you gain life equal to the sacrificed creature's toughness.",
        "You may discard a card. If you do, you gain life equal to the sacrificed creature's toughness.",
        "You may sacrifice a creature. If you do, draw a card. You gain life equal to the sacrificed creature's toughness.",
    ]);
}

#[test]
fn req_ing_009_paid_object_snapshots() {
    let gated = snapshot(
        "{2}, Sacrifice another creature: Synthetic Probe gets +3/+1 until end of turn. If an Elf was sacrificed this way, you gain 4 life.",
    );
    assert!(
        gated["effect"]
            .to_string()
            .contains("cost.object.sacrificed.type.elf")
    );
    reject(&[
        "{2}: If an Elf was sacrificed this way, you gain 4 life.",
        "Sacrifice two creatures: If an Elf was sacrificed this way, you gain 4 life.",
        "Discard a card: If a creature was sacrificed this way, you gain 4 life.",
    ]);
    let a = snapshot(
        "{T}, Sacrifice a creature: You gain life equal to the sacrificed creature's toughness.",
    );
    assert_eq!(
        a["effect"][0]["amount"]["MEMORY"],
        "cost.object.sacrificed.toughness"
    );
    let a = snapshot("Discard a card: Draw cards equal to the discarded card's mana value.");
    assert_eq!(
        a["effect"][0]["count"]["MEMORY"],
        "cost.object.discarded.manaValue"
    );
    for head in [
        "As an additional cost to cast this spell, sacrifice a creature.",
        "As an additional cost to cast Synthetic Probe, sacrifice a creature.",
    ] {
        let text = format!(
            "{head}\nSynthetic Probe deals damage equal to the sacrificed creature's power to any target."
        );
        let card = parse(&text);
        assert!(card.fully_parsed(), "{text}: {card:?}");
        let a = json!(card.abilities[0][1].ast[0]);
        assert_eq!(
            a["effect"][0]["amount"]["MEMORY"],
            "cost.object.sacrificed.power"
        );
    }
    reject(&[
        "Draw cards equal to the sacrificed creature's power.",
        "{T}: You gain life equal to the sacrificed creature's power.",
        "Sacrifice two creatures: You gain life equal to the sacrificed creature's power.",
        "Sacrifice a creature: You gain life equal to the discarded card's mana value.",
    ]);
    for text in [
        "As an additional cost to cast this spell, you may sacrifice a creature.\nDraw cards equal to the sacrificed creature's power.",
        "As an additional cost to cast this spell, sacrifice a creature or pay {1}.\nDraw cards equal to the sacrificed creature's power.",
    ] {
        let card = parse(text);
        assert!(!card.fully_parsed(), "{text}");
        assert!(!card.abilities[0][1].residue.is_empty(), "{text}");
    }
}

/// REQ-ING-006, REQ-DSL-010. CR 611.2b-c.
#[test]
fn source_linked_durations_and_fixed_control_groups() {
    let a = snapshot(
        "{T}: Tap target creature. It doesn't untap during its controller's untap step for as long as Synthetic Probe remains tapped.",
    );
    let hold = &a["effect"][1];
    assert_eq!(hold["duration"]["kind"], "FOR_AS_LONG_AS");
    let terms = &hold["duration"]["predicate"]["lhs"]["COUNT"]["conditions"];
    assert_eq!(terms[0]["ref"], "SELF");
    assert_eq!(terms[1]["pred"], "TAPPED");
    assert_eq!(hold["effects"][0]["objects"]["slot"], 0);
    assert!(hold["effects"][0].get("nextUntap").is_none());
    for (condition, kind) in [
        ("you control Synthetic Probe", "WHILE_CONTROLLED_BY"),
        (
            "Synthetic Probe remains on the battlefield",
            "WHILE_SOURCE_ON_BATTLEFIELD",
        ),
        (
            "you control Synthetic Probe and Synthetic Probe remains tapped",
            "FOR_AS_LONG_AS",
        ),
    ] {
        let a = snapshot(&format!(
            "When Synthetic Probe enters, gain control of target creature for as long as {condition}."
        ));
        assert_eq!(a["effect"][0]["duration"]["kind"], kind);
    }
    let a = snapshot(
        "Gain control of all artifacts your opponents control until end of turn. Untap them. They gain haste until end of turn.",
    );
    let e = &a["effect"];
    assert_eq!(e[0]["op"], "REMEMBER");
    assert_eq!(e[1]["op"], "GAIN_CONTROL");
    assert_eq!(e[2]["action"], "UNTAP");
    assert_eq!(e[2]["objects"]["key"], e[0]["key"]);
    assert_eq!(e[3]["effects"][0]["affected"], e[1]["objects"]);
    assert_eq!(
        e[3]["effects"][0]["modification"]["ability"]["keyword"],
        "HASTE"
    );
    let a = snapshot(
        "Gain control of target creature until end of turn, untap it, and it gains haste until end of turn.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(a["effect"][2]["effects"][0]["affected"]["slot"], 0);
    reject(&[
        "Gain control of target creature until end of turn. Untap them. They gain haste until end of turn.",
        "Gain control of all creatures until end of turn, untap it, and it gains haste until end of turn.",
        "Gain control of target creature for as long as Synthetic Probe remains tapped and red.",
        "Target creature doesn't untap during its controller's untap step for as long as you control a hypothetical.",
    ]);
}

/// REQ-ING-009. CR 107.3, 608.2h. The expression belongs to this instruction.
#[test]
fn req_ing_009_calculated_action_operands() {
    let a = snapshot("Scry X, where X is the number of cards in your hand.");
    assert_eq!(a["effect"][0]["body"][0]["op"], "REMEMBER");
    assert_ne!(a["effect"][0]["body"][0]["objects"]["count"], "X");
    let a = snapshot("Surveil X, where X is 1 plus the number of creatures you control.");
    assert_eq!(
        a["effect"][0]["body"][2]["choice"]["max"]["MATH"]["op"],
        "ADD"
    );
    let a = snapshot("Incubate X, where X is the number of lands you control.");
    assert_eq!(a["effect"][0]["op"], "INCUBATE");
    assert!(a["effect"][0]["n"].get("COUNT").is_some());
    let a = snapshot(
        "Target creature gets +X/+X until end of turn, where X is the number of +1/+1 counters on it.",
    );
    let pt = &a["effect"][0]["effects"][0]["modification"];
    assert_eq!(
        pt["power"],
        json!({"ATTR":{"ref":"TARGET","slot":0,"attr":{"COUNTERS":"+1/+1"}}})
    );
    assert_eq!(pt["toughness"], pt["power"]);
    let a = snapshot("Put X +1/+1 counters on target creature, where X is that creature's power.");
    assert_eq!(a["effect"][0]["count"]["ATTR"]["slot"], 0);
    reject(&[
        "Scry X, where X is its power.",
        "Amass X, where X is the number of +1/+1 counters on it.",
        "Incubate 1, where X is the number of lands you control.",
    ]);
}

/// REQ-ING-009. CR 111.3, 608.2h.
#[test]
fn req_ing_009_calculated_token_characteristics() {
    let a =
        snapshot("Create an X/X green creature token, where X is the number of lands you control.");
    let make = &a["effect"][0];
    assert_eq!(make["op"], "CREATE_TOKEN");
    assert_eq!(make["count"], json!({"LITERAL":1}));
    assert!(make["inline"]["power"].get("COUNT").is_some());
    assert_eq!(make["inline"]["power"], make["inline"]["toughness"]);
    let a = snapshot("Create two X/1 white creature tokens, where X is your life total.");
    assert_eq!(
        a["effect"][0]["inline"]["power"]["PLAYER_ATTR"]["attr"],
        "LIFE"
    );
    assert_eq!(a["effect"][0]["inline"]["toughness"], 1);
    reject(&["Create an X/X green creature token, where X is its power."]);
}

/// REQ-ING-009. CR 701.10b-c.
#[test]
fn req_ing_009_double_stats() {
    let a = snapshot("Double target creature's power until end of turn.");
    assert_eq!(
        a["effect"][0]["effects"][0]["modification"]["op"],
        "DOUBLE_POWER"
    );
    assert_eq!(a["effect"][0]["effects"][0]["affected"]["slot"], 0);
    let a =
        snapshot("Double the power and toughness of each creature you control until end of turn.");
    let e = &a["effect"][0]["effects"][0];
    assert_eq!(e["layer"], "7c");
    assert_eq!(e["modification"]["op"], "DOUBLE_PT");
    assert_eq!(e["affected"]["zones"], json!(["BATTLEFIELD"]));
    let a = snapshot("Until end of turn, double target creature's toughness two times.");
    assert_eq!(a["effect"][0]["times"], json!({"LITERAL":2}));
    assert_eq!(
        a["effect"][0]["body"][0]["effects"][0]["modification"]["op"],
        "DOUBLE_TOUGHNESS"
    );
    reject(&[
        "Double its power until end of turn.",
        "Double target creature's power.",
    ]);
}

/// REQ-ING-009. CR 400.7, 701.18b.
#[test]
fn req_ing_009_library_time_and_cast_permissions() {
    for (phrase, restriction, duration) in [
        (
            "During your next turn, you may play that card.",
            "PLAY_DURING_NEXT_TURN",
            "UNTIL_END_OF_YOUR_NEXT_TURN",
        ),
        (
            "You may cast that card this turn.",
            "CAST_ONLY",
            "UNTIL_END_OF_TURN",
        ),
        (
            "You may cast it for as long as it remains exiled.",
            "CAST_ONLY",
            "PERMANENT",
        ),
        (
            "You may cast that card during your next turn.",
            "CAST_DURING_NEXT_TURN",
            "UNTIL_END_OF_YOUR_NEXT_TURN",
        ),
    ] {
        let a = snapshot(&format!("Exile the top card of your library. {phrase}"));
        let g = &a["effect"][2];
        assert_eq!(g["op"], "PLAY_PERMISSION_GRANT");
        assert_eq!(g["alsoAs"], restriction);
        assert_eq!(g["duration"]["kind"], duration);
    }
    let a = snapshot(
        "Exile the top three cards of your library. Until end of turn, you may cast spells from among those exiled cards.",
    );
    assert_eq!(a["effect"][2]["alsoAs"], "CAST_ONLY");
    let a = snapshot(
        "Exile the top card of your library. Until the end of your next turn, you may play it.",
    );
    assert!(a["effect"][2].get("alsoAs").is_none());
}

/// REQ-ING-009. The coordinated phrase that follows a recipient
/// can begin a second action, or name an additional recipient.
#[test]
fn req_ing_009_same_actor_and_different_recipient() {
    let a = snapshot(
        "Target player draws X cards and loses X life, where X is the number of cards in your hand.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    // Freeze the controller's hand size once, even when the target is the
    // controller and the draw changes that size before the life loss.
    let shared = &a["effect"][0];
    assert_eq!(shared["op"], "REPEAT");
    assert_eq!(shared["times"], json!({"LITERAL":1}));
    assert_eq!(
        shared["withX"],
        json!({"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}})
    );
    let actions = shared["body"].as_array().unwrap();
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0]["op"], "DRAW");
    assert_eq!(actions[0]["count"], "X");
    assert_eq!(actions[1]["op"], "LOSE_LIFE");
    assert_eq!(actions[1]["amount"], "X");
    assert_eq!(actions[0]["player"], json!({"ref":"TARGET","slot":0}));
    assert_eq!(actions[1]["player"], actions[0]["player"]);
    let b = snapshot(
        "{T}: Synthetic Probe deals 1 damage to target creature and that creature's controller loses 1 life.",
    );
    assert_eq!(b["effect"][0]["recipients"]["slot"], 0);
    assert_eq!(
        b["effect"][1]["player"],
        json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
    );
    let c = snapshot(
        "Synthetic Probe deals 1 damage to target creature and that creature's controller.",
    );
    assert_eq!(c["effect"].as_array().unwrap().len(), 1);
    assert_eq!(c["effect"][0]["recipients"]["op"], "OR");
    reject(&["Target player draws a card and loses 2 life, where X is your life total."]);
}

/// REQ-ING-009. CR 400.7j, 608.2g, 701.13a, 701.20a-b.
#[test]
fn req_ing_009_library_until_and_immediate_cast() {
    let a = snapshot(
        "Reveal cards from the top of your library until you reveal a creature card. Put that card into your hand and the rest on the bottom of your library in a random order.",
    );
    let op = &a["effect"][0];
    assert_eq!(op["op"], "LIBRARY_UNTIL");
    assert_eq!(op["body"][0]["objects"]["var"], "$libraryMatched");
    assert_eq!(op["body"][1]["objects"]["var"], "$libraryOther");
    assert_eq!(op["body"][1]["choice"]["random"], true);
    let a = snapshot(
        "Target player reveals cards from the top of their library until they reveal a land card, then puts those cards into their graveyard.",
    );
    assert_eq!(a["effect"][0]["player"]["slot"], 0);
    assert_eq!(a["effect"][0]["body"][0]["objects"]["var"], "$libraryBatch");
    let a = snapshot(
        "Exile cards from the top of your library until you exile a nonland card. You may cast that card without paying its mana cost.",
    );
    assert_eq!(a["effect"][0]["exile"], true);
    let cast = &a["effect"][0]["body"][0]["body"][0];
    assert_eq!(cast["op"], "CAST_FROM");
    assert_eq!(cast["objects"]["var"], "$libraryMatched");
    assert_eq!(cast["withoutPaying"], true);
    let a = snapshot(
        "Look at the top card of your library. You may cast that card without paying its mana cost.",
    );
    assert_eq!(a["effect"][2]["body"][0]["op"], "CAST_FROM");
    let a = snapshot(
        "Reveal cards from the top of your library until you reveal two land cards. Put those cards onto the battlefield tapped and the rest into your graveyard.",
    );
    assert_eq!(a["effect"][0]["count"], json!({"LITERAL":2}));
    assert_eq!(a["effect"][0]["body"][0]["tapped"], true);
    reject(&[
        "Reveal cards from the top of your library until you exile a creature card. Put that card into your hand.",
        "Exile the top two cards of your library. You may cast that card without paying its mana cost.",
    ]);
}

/// REQ-ING-009. Counted slots are shared by damage, counters, permanents
/// and cards in graveyards. Division is a separate choice.
#[test]
fn req_ing_009_number_of_targets() {
    for (line, bound) in [
        ("Tap X target lands.", "EXACT"),
        ("Exile up to X target creatures.", "UP_TO"),
        (
            "Return X target creature cards from your graveyard to your hand.",
            "EXACT",
        ),
        (
            "Put a charge counter on each of up to X target artifacts.",
            "UP_TO",
        ),
        (
            "Synthetic Probe deals X damage to each of X targets.",
            "EXACT",
        ),
        (
            "Synthetic Probe deals 4 damage divided as you choose among up to X target creatures.",
            "UP_TO",
        ),
    ] {
        let a = snapshot(line);
        assert_eq!(a["targets"][0]["xBound"], bound, "{line}");
        assert_eq!(a["targets"][0]["min"], 0);
        assert_eq!(a["targets"][0]["max"], u32::MAX);
        assert_eq!(a["effect"][0]["divided"] == true, line.contains("divided"));
    }
    let a = snapshot("Synthetic Probe deals 1 damage to each of up to three targets.");
    assert_eq!(a["targets"][0]["min"], 0);
    assert_eq!(a["targets"][0]["max"], 3);
    assert_eq!(a["effect"][0]["amount"]["LITERAL"], 1);
    assert!(a["effect"][0].get("divided").is_none());
    let b = snapshot("Synthetic Probe deals 2 damage to each of three target creatures.");
    assert_eq!(b["targets"][0]["min"], 3);
    assert_eq!(b["targets"][0]["max"], 3);
    reject(&[
        "Synthetic Probe deals 1 damage to each of one or three targets.",
        "Tap X target lands, where X is the number of artifacts you control.",
    ]);
}

/// REQ-ING-009. The creation quantity reads the original payment.
/// A printed ability of the created token cannot reuse that payment.
#[test]
fn req_ing_009_paid_token_count() {
    let a = snapshot(
        "{B}, {T}, Sacrifice another creature: Create X 1/1 black Rat creature tokens, where X is the sacrificed creature's toughness.",
    );
    assert_eq!(
        a["effect"][0]["count"]["MEMORY"],
        "cost.object.sacrificed.toughness"
    );
    let c = parse(
        "As an additional cost to cast this spell, sacrifice a creature.
Create X 1/1 green Insect creature tokens, where X is the sacrificed creature's power.",
    );
    assert!(c.fully_parsed(), "{c:?}");
    let b = serde_json::to_value(&c.abilities[0][1].ast[0]).unwrap();
    assert_eq!(
        b["effect"][0]["count"]["MEMORY"],
        "cost.object.sacrificed.power"
    );
    reject(&[
        "Create X 1/1 black Rat creature tokens, where X is the sacrificed creature's toughness.",
    ]);
}

#[test]
fn req_ing_009_personal_reference_needs_one_known_source() {
    for (original, canonical) in [
        (
            "When Synthetic Probe enters, she connives.",
            "When Synthetic Probe enters, Synthetic Probe connives.",
        ),
        (
            "Whenever Synthetic Probe attacks, he deals 2 damage to target opponent.",
            "Whenever Synthetic Probe attacks, Synthetic Probe deals 2 damage to target opponent.",
        ),
        (
            "When Synthetic Probe is dealt damage, put a +1/+1 counter on her.",
            "When Synthetic Probe is dealt damage, put a +1/+1 counter on Synthetic Probe.",
        ),
        (
            "Synthetic Probe enters with two charge counters on him.",
            "Synthetic Probe enters with two charge counters on it.",
        ),
    ] {
        let mut actual = snapshot(original);
        let mut expected = snapshot(canonical);
        for node in [&mut actual, &mut expected] {
            node.as_object_mut().unwrap().remove("textSpan");
        }
        assert_eq!(actual, expected, "{original}");
    }
    for original in [
        "Whenever a creature attacks, he deals 2 damage to target opponent.",
        "When Synthetic Probe enters, tap target creature. Untap him.",
        "When Synthetic Probe enters, he or she draws a card.",
        "When Synthetic Probe enters, she gets +1/+1 and he gains haste until end of turn.",
    ] {
        assert!(!parse(original).fully_parsed(), "{original}");
    }
}

#[test]
fn inspected_cards_preserve_scope_across_alternatives() {
    let a = snapshot(
        "Exile the top card of target player's library. If it's a land card, you gain 1 life.",
    );
    assert_eq!(a["effect"][0]["objects"]["player"]["slot"], 0);
    assert_eq!(
        a["effect"][2]["cond"]["lhs"]["COUNT"]["zones"],
        json!(["EXILE"])
    );
    let a = snapshot(
        "Look at the top three cards of target player's library. Put one back and the rest into that player's graveyard.",
    );
    let choice = &a["effect"][2];
    assert_eq!(choice["op"], "CHOOSE_FROM");
    assert_eq!(choice["choice"]["min"]["LITERAL"], 1);
    assert_eq!(choice["body"][0]["toZone"], "GRAVEYARD");
    assert_eq!(
        choice["body"][0]["objects"]["conditions"][1]["condition"]["var"],
        choice["bind"]
    );
    let a = snapshot(
        "Look at the top two cards of your library. Put one into your hand and the other into your graveyard.",
    );
    assert_eq!(a["effect"][2]["toZone"], "HAND");
    assert_eq!(a["effect"][3]["toZone"], "GRAVEYARD");
    let a = snapshot(
        "Look at the top five cards of target player's library, then put them back in any order. You may have that player shuffle.",
    );
    assert_eq!(a["effect"][3]["player"]["ref"], "CONTROLLER");
    assert_eq!(a["effect"][3]["body"][0]["player"]["slot"], 0);
    let a = snapshot(
        "Look at the top four cards of your library. You may reveal a land card from among them and put that card into your hand. Put the rest on the bottom of your library in a random order.",
    );
    assert_eq!(
        a["effect"][2]["choice"]["revealTo"]["players"],
        "ALL_PLAYERS"
    );
    assert_eq!(a["effect"][3]["position"], "BOTTOM");
    for text in [
        "Look at the top card of your library. If it's a land card, you may put it onto the battlefield tapped. If you don't put the card onto the battlefield, put it into your hand.",
        "Look at the top card of your library. You may put it onto the battlefield if it's a creature card. If you don't, put it into your hand.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["effect"][2]["choice"]["upTo"], true);
        assert_eq!(a["effect"][3]["toZone"], "HAND");
        assert_eq!(a["effect"][3]["objects"]["key"], a["effect"][0]["key"]);
    }
    let a = snapshot(
        "Exile the top two cards of your library. Choose one. Until the end of your next turn, you may play that card.",
    );
    assert_eq!(a["effect"][2]["op"], "CHOOSE_FROM");
    reject(&[
        "Look at the top two cards of your library. Put one back and the rest into their graveyard.",
        "Look at the top card of your library. If it's a land card, you may put it onto the battlefield tapped. If you don't put the card into your hand, put it into your hand.",
        "Look at the top five cards of your library, then put them back in any order. You may have that player shuffle.",
        "Exile the top two cards of your library. If it's a land card, draw a card.",
    ]);
}

/// REQ-ING-006. Granted keywords belong to the same event and condition.
#[test]
fn req_ing_006_entry_keyword_and_prefix_gate() {
    let joined = snapshot("Synthetic Probe enters tapped and with four charge counters on it.");
    assert_eq!(joined["replaceWith"][0]["set"]["tapped"], true);
    assert_eq!(joined["replaceWith"][0]["set"]["counterCount"], 4);
    reject(&["Synthetic Probe enters and with four charge counters on it."]);
    let got = snapshot(
        "If Synthetic Probe was kicked, it enters with three charge counters on it and with first strike.",
    );
    assert_eq!(got["replaceWith"][0]["set"]["grantKeyword"], "first strike");
    assert_eq!(got["replaceWith"][0]["set"]["counterCount"], 3);
    assert_eq!(got["condition"]["lhs"]["MEMORY"], "costPaid.kicker");
    let tapped =
        snapshot("If you control three or more other lands, Synthetic Probe enters tapped.");
    assert_eq!(tapped["replaceWith"][0]["set"]["tapped"], true);
    assert_eq!(tapped["condition"]["cmp"], "GE");
    reject(&[
        "Synthetic Probe enters with two charge counters on it and with flying until end of turn.",
        "Synthetic Probe enters with two charge counters on it and with nonsense.",
    ]);
}

/// REQ-ING-006. Group entry filters and source count multipliers stay separate.
#[test]
fn req_ing_006_group_entry_and_entry_amounts() {
    let plural =
        snapshot("Other artifacts you control enter with an additional charge counter on them.");
    assert!(plural["match"]["affected"].to_string().contains("SAME_AS"));
    let stepped = snapshot(
        "Synthetic Probe enters with two charge counters on it plus an additional charge counter on it for each other artifact you control.",
    );
    assert_eq!(stepped["replaceWith"][0]["set"]["counterBase"], 2);
    assert_eq!(stepped["replaceWith"][0]["set"]["counterCount"], 1);
    let group = snapshot(
        "Each other artifact you control enters with an additional charge counter on it for each artifact you already control.",
    );
    assert_eq!(
        group["replaceWith"][0]["set"]["counterMultiplier"],
        "MATCHING_PERMANENTS"
    );
    reject(&[
        "Synthetic Probe enters with two charge counters on it plus an additional stun counter on it for each artifact you control.",
    ]);

    for (line, multiplier) in [
        (
            "Each other creature you control enters with an additional X charge counters on it, where X is the number of charge counters on Synthetic Probe.",
            "SOURCE_SAME_COUNTERS",
        ),
        (
            "Each other creature you control enters with a number of additional charge counters on it equal to Synthetic Probe's toughness.",
            "SOURCE_TOUGHNESS",
        ),
        (
            "Synthetic Probe enters with X charge counters on it, where X is the total number of cards in all players' hands.",
            "TOTAL_HAND_SIZE",
        ),
        (
            "Synthetic Probe enters with X charge counters on it, where X is the total life lost by your opponents this turn.",
            "OPPONENT_LIFE_LOST",
        ),
        (
            "Synthetic Probe enters with three charge counters on it for each creature that convoked it.",
            "CREATURES_CONVOKED",
        ),
        (
            "Synthetic Probe enters with X charge counters on it, where X is the number of creatures that convoked it.",
            "CREATURES_CONVOKED",
        ),
        (
            "Synthetic Probe enters with a charge counter on it for each mana spent to cast it.",
            "MANA_SPENT_TO_CAST",
        ),
    ] {
        let got = snapshot(line);
        assert_eq!(
            got["replaceWith"][0]["set"]["counterMultiplier"],
            multiplier
        );
        if line.starts_with("Each") {
            assert!(
                got["match"]["affected"]
                    .to_string()
                    .contains("CONTROLLED_BY")
            );
        }
    }
    for line in [
        "Each other creature you control enters with an additional vigilance counter on it.",
        "Synthetic Probe enters with a charge counter on her.",
        "Synthetic Probe enters with a charge counter on him.",
    ] {
        assert_eq!(snapshot(line)["replaceWith"][0]["set"]["counterCount"], 1);
    }
    reject(&[
        "Each creature you control enters with an additional X charge counters on it, where X is the number of stun counters on Synthetic Probe.",
    ]);
}

/// REQ-ING-006. A group restriction on both sides of damage is live.
#[test]
fn req_ing_006_live_prevention_scopes() {
    let both = snapshot(
        "Prevent all combat damage that would be dealt to you and creatures you control this turn by creatures your opponents control.",
    );
    let op = &both["effect"][0];
    assert_eq!(op["liveGroups"], true);
    assert_eq!(op["includeController"], true);
    assert_eq!(op["combatOnly"], true);
    assert_eq!(op["source"]["zones"][0], "BATTLEFIELD");
    assert_eq!(op["recipients"]["zones"][0], "BATTLEFIELD");
    let all = snapshot("Prevent all damage that would be dealt to creatures this turn.");
    assert_eq!(all["effect"][0]["liveGroups"], true);
    assert!(all["effect"][0]["includeController"].is_null());
    let spell = snapshot("Prevent all damage that would be dealt by instant and sorcery spells.");
    assert_eq!(spell["match"]["filters"]["sourceZone"], "STACK");
    for line in [
        "Prevent all combat damage that would be dealt this turn by nongreen creatures.",
        "Prevent all damage that would be dealt to you this turn by attacking creatures.",
        "Prevent all damage that would be dealt this turn by sources you don't control.",
        "Prevent all damage that would be dealt to you and permanents you control this turn.",
        "Prevent all damage that would be dealt by creatures this turn.",
    ] {
        assert_eq!(snapshot(line)["effect"][0]["liveGroups"], true, "{line}");
    }
    reject(&[
        "Prevent all damage that would be dealt to you and target creature this turn.",
        "Prevent all damage that would be dealt by creatures this turn except for green creatures.",
    ]);
    let shared = snapshot("Prevent the next 2 damage that would be dealt to creatures this turn.");
    let rule = &shared["effect"][0]["effects"][0];
    assert_eq!(rule["pool"], json!({"LITERAL":2}));
    assert_eq!(rule["ability"]["match"]["affected"]["pred"], "IS_CREATURE");
}

/// REQ-ING-006. CR 614.1a, 616.1. Modify the damage event itself.
#[test]
fn req_ing_006_printed_damage_adjustments() {
    let hit = snapshot(
        "If another green source you control would deal noncombat damage to an opponent or a permanent an opponent controls, it deals that much damage plus 3 instead.",
    );
    assert_eq!(hit["kind"], "REPLACEMENT");
    assert_eq!(hit["match"]["event"], "DAMAGE_DEALT");
    assert_eq!(hit["match"]["filters"]["combat"], false);
    for quality in ["HAS_COLOR", "SAME_AS", "CONTROLLED_BY"] {
        assert!(
            hit["match"]["filters"]["source"]
                .to_string()
                .contains(quality)
        );
    }
    assert!(
        hit["match"]["affected"]
            .to_string()
            .contains("EACH_OPPONENT")
    );
    assert_eq!(hit["replaceWith"][0]["set"]["add"], 3);
    let all = snapshot(
        "If a source would deal damage to a permanent or player, it deals double that damage to that permanent or player instead.",
    );
    assert_eq!(all["replaceWith"][0]["set"]["multiply"], 2);
    let spell = snapshot(
        "If a spell would deal damage to a creature you control, it deals that much damage minus 2 to that creature instead.",
    );
    assert_eq!(spell["match"]["filters"]["sourceZone"], "STACK");
    assert_eq!(spell["replaceWith"][0]["set"]["add"], -2);
    for line in [
        "If Synthetic Probe would deal combat damage to a player, it deals double that damage to that player instead.",
        "If a source you control would deal damage to a permanent or player, it deals triple that damage instead.",
        "If an instant or sorcery source you control would deal damage to an opponent, it deals double that damage instead.",
        "If a blue or artifact source you control would deal damage to an opponent, it deals that much damage plus 2 instead.",
        "If a creature you control would deal damage to a player, it deals triple that damage instead.",
    ] {
        assert_eq!(snapshot(line)["kind"], "REPLACEMENT");
    }
    reject(&[
        "If a red source would deal damage to a player, it deals double that damage to that creature instead.",
        "If a source you control would deal damage to an opponent, it deals double that damage to another opponent instead.",
    ]);
    let doubled = snapshot(
        "If a source would deal damage to a player this turn, it deals double that damage instead.",
    );
    assert_eq!(
        doubled["effect"][0]["duration"]["kind"],
        "UNTIL_END_OF_TURN"
    );
    let rule = &doubled["effect"][0]["effects"][0]["ability"];
    assert_eq!(rule["match"]["affected"]["players"], "ALL_PLAYERS");
    assert_eq!(rule["replaceWith"][0]["set"]["multiply"], 2);
}

/// REQ-ING-006. CR 707.9b. Scope the choice before applying copy exceptions.
#[test]
fn req_ing_006_copy_selector_and_printed_stats() {
    let pair = snapshot(
        "You may have Synthetic Probe enter as a copy of any creature on the battlefield, except it's 3/8.",
    );
    assert_eq!(pair["replaceWith"][0]["except"]["power"], 3);
    assert_eq!(pair["replaceWith"][0]["except"]["toughness"], 8);
    let kind = snapshot(
        "You may have Synthetic Probe enter as a copy of any creature that entered this turn, except it's a Rogue in addition to its other creature types.",
    );
    assert_eq!(kind["replaceWith"][0]["except"]["addSubtypes"][0], "Rogue");
    assert_eq!(
        kind["replaceWith"][0]["selector"]["conditions"][1]["pred"],
        "ENTERED_THIS_TURN"
    );
    let paid = snapshot(
        "You may have Synthetic Probe enter as a copy of any creature on the battlefield with mana value less than or equal to the amount of mana spent to cast Synthetic Probe, except it's a Rogue in addition to its other types and has flying.",
    );
    assert_eq!(
        paid["replaceWith"][0]["selector"]["conditions"][1]["cmp"],
        "LE"
    );
    reject(&[
        "You may have Synthetic Probe enter as a copy of any creature, except it's an artifact in addition to its other creature types.",
    ]);
}

/// REQ-ING-006, REQ-EVENT-001. A prevention amount is per damage event.
#[test]
fn req_ing_006_source_specific_prevention_and_limits() {
    let shield = snapshot("If a green source would deal damage to you, prevent 3 of that damage.");
    assert_eq!(shield["match"]["filters"]["source"]["pred"], "HAS_COLOR");
    assert_eq!(shield["replaceWith"][0]["amount"]["LITERAL"], 3);
    let max = snapshot(
        "If a source would deal 4 or less damage to Synthetic Probe, prevent that damage.",
    );
    assert_eq!(max["match"]["filters"]["amountBelow"], 5);
    let keep = snapshot(
        "If a source would deal damage to another Rogue you control, prevent all but 2 of that damage.",
    );
    assert_eq!(keep["match"]["filters"]["leaveDamage"], 2);
    let counted = snapshot(
        "If a source would deal damage to equipped creature, prevent X of that damage, where X is the number of creatures you control.",
    );
    assert!(counted["replaceWith"][0]["amount"]["COUNT"].is_object());
    let gated = snapshot(
        "As long as Synthetic Probe is untapped, if a creature would deal combat damage to you, prevent 2 of that damage.",
    );
    assert!(gated["condition"].is_object());
    assert_eq!(gated["match"]["filters"]["sourceZone"], "BATTLEFIELD");
    reject(&[
        "If a green source would deal damage to you, prevent 3 of that damage and gain 1 life.",
    ]);
}

/// REQ-ING-009. Split only the found cards. The searcher and the player
/// naming one of the revealed cards may have different identities.
#[test]
fn req_ing_009_search_different_names_and_split_destinations() {
    let a = snapshot(
        "Search your library for up to two basic land cards, reveal those cards, put one onto the battlefield tapped and the other into your hand, then shuffle.",
    );
    let search = &a["effect"][0];
    assert_eq!(search["reveal"], true);
    assert_eq!(search["tapped"], true);
    assert_eq!(search["toZone"], "BATTLEFIELD");
    assert_eq!(search["remainderZone"], "HAND");
    assert_eq!(a["effect"][1]["op"], "SHUFFLE");
    let a = snapshot(
        "Search your library for three cards and reveal them. Target opponent chooses one. Put that card into your hand and the rest into your graveyard. Then shuffle.",
    );
    assert_eq!(a["effect"][0]["player"]["ref"], "CONTROLLER");
    assert_eq!(a["effect"][0]["splitChooser"]["slot"], 0);
    assert_eq!(a["effect"][0]["remainderZone"], "GRAVEYARD");
    let a = snapshot(
        "Search your library for up to three artifact cards with different names, reveal them, put them into your hand, then shuffle.",
    );
    assert_eq!(a["effect"][0]["differentNames"], true);
    for text in [
        "Search your library for up to two basic land cards and/or Gate cards, put them onto the battlefield tapped, then shuffle.",
        "Search your library for up to two creature and/or luminary cards, put them onto the battlefield, then shuffle.",
        "Search your library for two cards. Put one into your hand and the other into your graveyard. Then shuffle.",
        "Search your library for a Plains, Island, Swamp, Mountain, or Forest card and put that card onto the battlefield. Then shuffle.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["effect"][0]["op"], "SEARCH_LIBRARY");
        assert_eq!(a["effect"][1]["op"], "SHUFFLE");
    }
    reject(&[
        "Search your library for three cards. Target opponent chooses one. Put that card into your hand and the rest into your graveyard. Then shuffle.",
        "Search your library for two sorcery cards. Put one onto the battlefield and the other into your hand. Then shuffle.",
        "Search your library for three cards and reveal them. Put one into your hand and the other into your graveyard. Then shuffle.",
    ]);
}

/// REQ-ING-006, CR 119.9. Adjust the amount of each gain, not the total life.
#[test]
fn req_ing_006_gain_adjustments_are_mandatory_and_scoped() {
    let gain = snapshot("If you would gain life, you gain that much life plus 4 instead.");
    assert_eq!(gain["match"]["event"], "LIFE_GAINED");
    assert_eq!(gain["match"]["affected"]["ref"], "CONTROLLER");
    assert_eq!(gain["replaceWith"][0]["set"]["add"], 4);
    let twice = snapshot("If you would gain life, you gain twice that much life instead.");
    assert_eq!(twice["replaceWith"][0]["set"]["multiply"], 2);
    let all = snapshot("If a player would gain life, that player gains no life instead.");
    assert_eq!(all["match"]["affected"]["players"], "ALL_PLAYERS");
    assert_eq!(all["replaceWith"][0]["set"]["amount"], 0);
    reject(&[
        "If you would gain life, you may gain twice that much life instead.",
        "If you would gain life, you gain that much life plus 1 instead this turn.",
    ]);
}

/// REQ-ING-006. CR 400.3, 614.1. A graveyard owner and a controller
/// at death are different checks, especially for stolen permanents.
#[test]
fn req_ing_006_redirect_owners_and_battlefield_controls() {
    let card = snapshot(
        "If an artifact card would be put into an opponent's graveyard from anywhere, exile it instead.",
    );
    let filter = &card["match"]["affected"];
    assert!(filter.to_string().contains("OWNED_BY"));
    assert!(filter.to_string().contains("IS_TOKEN"));
    assert!(filter.get("zones").is_none());
    let all = snapshot(
        "If a card or token would be put into a graveyard from anywhere, exile it instead.",
    );
    assert_eq!(all["match"]["affected"]["pred"], "IS_CARD_OR_TOKEN");
    let dies = snapshot("If a creature an opponent controls would die, exile it instead.");
    assert_eq!(dies["match"]["filters"]["from"], "BATTLEFIELD");
    assert!(
        dies["match"]["affected"]
            .to_string()
            .contains("CONTROLLED_BY")
    );
    reject(&["If a creature an opponent controls would die this turn, exile it instead."]);
}

#[test]
fn req_ing_009_arithmetic_for_announced_or_event_amounts() {
    let a = snapshot("You gain X plus 3 life.");
    assert_eq!(
        a["effect"][0]["amount"],
        json!({"MATH":{"op":"ADD","lhs":"X","rhs":{"LITERAL":3}}})
    );
    let a = snapshot("Tap target creature. Put twice X stun counters on it.");
    assert_eq!(a["effect"][1]["count"]["MATH"]["rhs"]["LITERAL"], 2);
    let a = snapshot("Synthetic Probe deals five times X damage to each of up to X targets.");
    assert_eq!(a["effect"][0]["amount"]["MATH"]["rhs"]["LITERAL"], 5);
    assert_eq!(a["targets"][0]["xBound"], "UP_TO");
    let a = snapshot(
        "Put X +1/+1 counters on target creature, where X is one plus the number of lands you control.",
    );
    assert_eq!(a["effect"][0]["count"]["MATH"]["lhs"]["LITERAL"], 1);
    let a = snapshot("Whenever you gain life, create twice that many Treasure tokens.");
    assert_eq!(
        a["effect"][0]["count"]["MATH"]["lhs"]["MEMORY"],
        "event.amount"
    );
    reject(&[
        "Draw twice that many cards.",
        "You gain two times that much life.",
        "Draw that many plus two cards.",
    ]);
}

#[test]
fn req_ing_009_counter_group_keeps_one_target_announcement() {
    let a = snapshot("Put a +1/+0 counter on each of one or two target creatures. Untap them.");
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(a["targets"][0]["min"], 1);
    assert_eq!(a["targets"][0]["max"], 2);
    assert_eq!(a["effect"][0]["objects"], a["effect"][1]["objects"]);
    let a = snapshot(
        "Put a -0/-1 counter on each of up to X target creatures. Those creatures gain flying until end of turn.",
    );
    assert_eq!(a["targets"][0]["xBound"], "UP_TO");
    assert_eq!(
        a["effect"][0]["objects"],
        a["effect"][1]["effects"][0]["affected"]
    );
    reject(&[
        "Put a +1/+1 counter on each of one or three target creatures.",
        "Untap them.",
        "They gain haste until end of turn.",
    ]);
}

/// REQ-ING-006, REQ-EVENT-001. Token multiplicity retains effect,
/// controller and creature-type filters.
#[test]
fn req_ing_006_token_multipliers_preserve_restrictions() {
    let all = snapshot(
        "If one or more tokens would be created, twice that many of those tokens are created instead.",
    );
    assert_eq!(all["match"]["affected"]["players"], "ALL_PLAYERS");
    assert_eq!(all["replaceWith"][0]["set"]["multiply"], 2);
    let group = snapshot(
        "If one or more creature tokens would be created under your control, three times that many of those tokens are created instead.",
    );
    assert_eq!(group["match"]["affected"]["ref"], "CONTROLLER");
    assert_eq!(group["match"]["filters"]["creature"], true);
    assert_eq!(group["replaceWith"][0]["set"]["multiply"], 3);
    let action = snapshot(
        "If an effect would create one or more tokens under your control, it creates twice that many of those tokens instead.",
    );
    assert_eq!(action["match"]["filters"]["effect"], true);
    reject(&[
        "If one or more tokens would be created, twice that many of those tokens are created instead this turn.",
    ]);
}

#[test]
fn req_ing_009_venue_visit_matches_only_printed_lights() {
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let mut data = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000091", "name":"Synthetic Probe",
        "layout":"normal","type_line":"Artifact — Attraction",
        "keywords":["Visit"],"oracle_text":"Visit — Tap target creature."
    });
    let missing = normalize_card(&data).unwrap();
    assert!(missing.to_json_value().get("venueLights").is_none());
    assert!(!grammar.parse(&missing).fully_parsed());
    for invalid in [
        json!([]),
        json!([6, 6]),
        json!(4),
        json!([0, 2]),
        json!([7]),
    ] {
        data["attraction_lights"] = invalid;
        assert!(normalize_card(&data).is_err());
    }
    data["attraction_lights"] = json!([6, 3, 2]);
    let record = normalize_card(&data).unwrap();
    assert_eq!(record.to_json_value()["venueLights"], json!([2, 3, 6]));
    let card = grammar.parse(&record);
    let line = &card.abilities[0][0];
    assert!(card.fully_parsed(), "{line:?}, {:?}", card.keywords);
    assert_eq!(line.ast.len(), 3);
    for (ability, n) in line.ast.iter().zip([2, 3, 6]) {
        let a = serde_json::to_value(ability).unwrap();
        assert_eq!(a["kind"], "TRIGGERED");
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(
            a["trigger"]["event"]["filters"]["variant"],
            format!("VISIT_{n}")
        );
        assert_eq!(a["trigger"]["event"]["subject"]["ref"], "SELF");
    }
    data["type_line"] = json!("Artifact");
    assert!(
        !grammar
            .parse(&normalize_card(&data).unwrap())
            .fully_parsed()
    );
    data["type_line"] = json!("Artifact — Attraction");
    data["oracle_text"] = json!("Visit — Tap target creature. Unrecognized.");
    assert!(
        !grammar
            .parse(&normalize_card(&data).unwrap())
            .fully_parsed()
    );
}

/// REQ-ING-006. CR 121.6a, 614.11. A guard applies when drawing, before replacing it.
#[test]
fn req_ing_006_per_draw_guards_and_alternatives() {
    let win = snapshot(
        "If you would draw a card while your library has no cards in it, you win the game instead.",
    );
    assert!(win["condition"].to_string().contains("LIBRARY_SIZE"));
    let both = snapshot(
        "If you would draw a card while you have no cards in hand, instead you draw two cards and you lose 1 life.",
    );
    assert_eq!(
        both["replaceWith"][0]["instructions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let skip = snapshot("If you would draw a card, you may skip that draw instead.");
    assert_eq!(skip["optional"], true);
    assert_eq!(skip["replaceWith"][0]["op"], "SKIP");
    reject(&["If you would draw a card, instead draw two cards and destroy target creature."]);
}

/// REQ-ING-006. CR 614.9. Keep the original and redirected recipients distinct.
#[test]
fn req_ing_006_redirect_damage_preserves_both_endpoints() {
    let route = snapshot(
        "All noncombat damage that would be dealt to you is dealt to enchanted creature instead.",
    );
    assert_eq!(route["match"]["affected"]["ref"], "CONTROLLER");
    assert_eq!(route["match"]["filters"]["combat"], false);
    assert_eq!(route["replaceWith"][0]["set"]["recipient"], "ENCHANTED");
    let team = snapshot(
        "All combat damage that would be dealt to you and other permanents you control is dealt to Synthetic Probe instead.",
    );
    assert!(team["match"]["affected"].to_string().contains("NOT"));
    assert_eq!(team["replaceWith"][0]["set"]["recipient"], "SELF");
    let temp = snapshot(
        "All damage that would be dealt to you this turn is dealt to enchanted creature instead.",
    );
    assert_eq!(temp["effect"][0]["op"], "REDIRECT_DAMAGE");
    assert_eq!(temp["effect"][0]["duration"]["kind"], "UNTIL_END_OF_TURN");
    assert_eq!(temp["effect"][0]["to"]["ref"], "ENCHANTED");
    reject(&[
        "All damage that would be dealt to equipped creature is dealt to equipped creature instead.",
        "All damage that would be dealt to you next turn is dealt to enchanted creature instead.",
        "All damage that would be dealt to you is dealt to an opponent instead.",
    ]);
}

/// REQ-ING-006. CR 305.2. Distinguish a one-turn limit from a permanent's static rule.
#[test]
fn req_ing_006_extra_land_turn_has_a_duration() {
    for (line, n) in [
        ("You may play an additional land this turn.", 1),
        ("You may play up to four additional lands this turn.", 4),
    ] {
        let spell = snapshot(line);
        let effect = &spell["effect"][0];
        assert_eq!(effect["duration"]["kind"], "UNTIL_END_OF_TURN");
        assert_eq!(effect["effects"][0]["kind"], "ADDITIONAL_LAND_PLAY");
        assert_eq!(effect["effects"][0]["count"], n);
    }
    reject(&[
        "You may play an additional land from your graveyard this turn.",
        "You may play X additional lands this turn.",
        "You may play an additional land this turn only during combat.",
    ]);
}

/// REQ-ING-009. Resolve one alternative on the same target even when
/// the instructions occupy two printed lines.
#[test]
fn req_ing_009_postfixed_damage_replacement() {
    for text in [
        "Synthetic Probe deals 2 damage to target creature. It deals 4 damage instead if you control a land.",
        "Synthetic Probe deals 2 damage to target creature.\nSynthetic Probe deals 4 damage instead if you control a land.",
    ] {
        let ast = snapshot(text);
        assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
        let branch = &ast["effect"][0];
        assert_eq!(branch["op"], "IF");
        assert_eq!(branch["then"][0]["amount"]["LITERAL"], 4);
        assert_eq!(branch["else"][0]["amount"]["LITERAL"], 2);
        assert_eq!(
            branch["then"][0]["recipients"],
            branch["else"][0]["recipients"]
        );
    }
    reject(&[
        "Synthetic Probe deals 5 damage instead if you control a land.",
        "Draw a card. It deals 4 damage instead if you control a land.",
    ]);
}

/// REQ-ING-009. Shared qualifiers are disjunctions on one recipient.
/// Related assignments use the announced target of the same action.
#[test]
fn req_ing_009_compound_damage_selectors() {
    for text in [
        "Synthetic Probe deals 2 damage to each creature and planeswalker.",
        "Synthetic Probe deals 2 damage to each creature, planeswalker, and battle.",
        "Synthetic Probe deals 2 damage to target white or blue creature.",
        "Synthetic Probe deals 2 damage to each white and/or blue creature.",
        "Synthetic Probe deals 2 damage to target player or battle.",
        "Synthetic Probe deals 2 damage to target attacking, blocking, or tapped creature.",
    ] {
        let ast = snapshot(text);
        assert!(ast.to_string().contains("\"op\":\"OR\""), "{ast}");
    }
    for text in [
        "Synthetic Probe deals 3 damage to target creature and 1 damage to its controller.",
        "Synthetic Probe deals 3 damage to target creature and 1 damage to that creature's controller.",
        "Synthetic Probe deals 3 damage to target player and 1 damage to each creature that player controls.",
    ] {
        let ast = snapshot(text);
        assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
        let instr = &ast["effect"][0];
        assert_eq!(instr["op"], "DEAL_DAMAGE_GROUP");
        assert!(
            instr["body"][1]["recipients"]
                .to_string()
                .contains("TARGET"),
            "{ast}"
        );
    }
    reject(&[
        "Synthetic Probe deals 3 damage to target player and 1 damage to that creature's controller.",
    ]);
}

/// REQ-ING-006. CR 602.5. Temporary prohibitions bind a single object.
#[test]
fn req_ing_006_temporary_activation_and_combat_use_one_target() {
    let spell = snapshot(
        "Until your next turn, target creature can't attack or block and its activated abilities can't be activated.",
    );
    assert_eq!(spell["targets"].as_array().unwrap().len(), 1);
    let op = &spell["effect"][0];
    assert_eq!(op["effects"][0]["action"], "ACTIVATE");
    assert_eq!(op["effects"][0]["objects"]["slot"], 0);
    assert_eq!(op["effects"][1]["attackers"]["slot"], 0);
    assert_eq!(op["effects"][2]["blockers"]["slot"], 0);
    let lone = snapshot("Activated abilities of target creature can't be activated this turn.");
    assert_eq!(lone["effect"][0]["effects"].as_array().unwrap().len(), 1);
    reject(&[
        "Its activated abilities can't be activated this turn.",
        "Activated abilities of target creature can't be activated this turn except during your second combat.",
    ]);
}

/// REQ-ING-009. Casting an optional spell from hand is a private
/// selection. A named graveyard target still uses a declaration slot.
#[test]
fn req_ing_009_choose_spell_on_resolution() {
    for text in [
        "You may cast a spell from your hand without paying its mana cost.",
        "You may cast an instant or sorcery spell from your hand without paying its mana cost.",
        "You may cast a noncreature spell with mana value 3 or less from your hand without paying its mana cost.",
    ] {
        let ast = snapshot(text);
        let op = &ast["effect"][0];
        assert_eq!(op["op"], "CHOOSE_FROM");
        assert_eq!(op["choice"]["hidden"], true);
        assert_eq!(op["choice"]["min"]["LITERAL"], 0);
        assert_eq!(op["choice"]["max"]["LITERAL"], 1);
        assert_eq!(op["body"][0]["op"], "CAST_FROM");
        assert_eq!(op["body"][0]["objects"]["var"], op["bind"]);
    }
    let ast = snapshot(
        "You may cast target instant or sorcery card from an opponent's graveyard without paying its mana cost.",
    );
    assert_eq!(ast["effect"][0]["op"], "MAY");
    assert_eq!(ast["effect"][0]["body"][0]["objects"]["slot"], 0);
    assert!(ast["targets"][0].to_string().contains("EACH_OPPONENT"));
    reject(&[
        "You may cast two spells from your hand without paying their mana costs.",
        "You may cast a spell from your hand without paying its mana cost if your collection is green.",
    ]);
}

/// REQ-ING-009, CR 707.10. A copied trigger subject is a spell on
/// the stack. Each copy gets its own opportunity to retarget.
#[test]
fn req_ing_009_multiple_stack_copies() {
    let ast = snapshot(
        "Copy target instant or sorcery spell an opponent controls twice. You may choose new targets for the copies.",
    );
    assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
    assert_eq!(ast["effect"][0]["op"], "REPEAT");
    assert_eq!(ast["effect"][0]["times"]["LITERAL"], 2);
    assert_eq!(ast["effect"][0]["body"][0]["newTargets"], true);
    let ast = snapshot("Copy target triggered ability you control three times.");
    assert_eq!(ast["targets"][0]["stackKind"], "TRIGGERED");
    assert_eq!(ast["effect"][0]["times"]["LITERAL"], 3);
    let ast = snapshot(
        "Whenever you cast an instant spell, copy it. You may choose new targets for that copy.",
    );
    assert_eq!(ast["trigger"]["event"]["bind"]["object"], "$triggerSubject");
    assert_eq!(ast["effect"][0]["objects"]["var"], "$triggerSubject");
    let delay = snapshot(
        "When you next cast an instant or sorcery spell this turn, copy it and you may choose new targets for the copy.",
    );
    assert_eq!(delay["effect"][0]["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(delay["effect"][0]["oneShot"], true);
    assert_eq!(delay["effect"][0]["effect"][0]["newTargets"], true);
    reject(&[
        "Copy it.",
        "Whenever a creature enters, copy it.",
        "Copy target spell twice. You may choose new targets for the copy.",
    ]);
}

/// REQ-ING-006. CR 615.12. Duration, combat and source are independent.
#[test]
fn req_ing_006_unpreventable_damage_is_scoped() {
    let spell = snapshot(
        "Damage can't be prevented this turn. Synthetic Probe deals 2 damage to target creature.",
    );
    assert_eq!(spell["effect"][0]["duration"]["kind"], "UNTIL_END_OF_TURN");
    assert_eq!(spell["effect"][0]["effects"][0]["action"], "PREVENT_DAMAGE");
    assert_eq!(spell["effect"][1]["op"], "DEAL_DAMAGE");
    let group =
        snapshot("Combat damage that would be dealt by artifacts you control can't be prevented.");
    assert_eq!(group["effects"][0]["combat"], true);
    assert!(
        group["effects"][0]["objects"]
            .to_string()
            .contains("CONTROLLED_BY")
    );
    let one =
        snapshot("Noncombat damage that would be dealt by Synthetic Probe can't be prevented.");
    assert_eq!(one["effects"][0]["combat"], false);
    assert_eq!(one["effects"][0]["objects"]["ref"], "SELF");
    reject(&[
        "Damage can't be prevented or redirected.",
        "Damage that would be dealt to you can't be prevented this turn.",
    ]);
}

/// REQ-ING-009. Library owner, searching player and shuffler all
/// retain their roles. There is only one target for both instructions.
#[test]
fn req_ing_009_search_opposing_library() {
    for text in [
        "Search target player's library for a card and exile it. Then that player shuffles.",
        "Search target opponent's library for up to five cards and exile them. Then that player shuffles.",
    ] {
        let ast = snapshot(text);
        let step = &ast["effect"][0];
        assert_eq!(step["player"]["slot"], 0);
        assert_eq!(step["choice"]["chooser"]["ref"], "CONTROLLER");
        assert_eq!(step["choice"]["hidden"], true);
        assert_eq!(step["toZone"], "EXILE");
        assert_eq!(ast["effect"][1]["player"], step["player"]);
        assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
    }
    reject(&[
        "Search your library for a card and exile it. Then that player shuffles.",
        "Search target player's library for a card and exile it. Then shuffle.",
        "Search target player's library for a card, then shuffles and puts it on top.",
    ]);
}

/// REQ-ING-006. CR 615.12. The rider modifies exactly one damage action.
#[test]
fn req_ing_006_forced_damage_followup_is_not_a_turn_effect() {
    let hit = snapshot(
        "Synthetic Probe deals 4 damage to target creature. That damage can't be prevented.",
    );
    assert_eq!(hit["effect"][0]["unpreventable"], true);
    assert_eq!(hit["effect"].as_array().unwrap().len(), 1);
    let split = snapshot(
        "Synthetic Probe deals 4 damage to any target and 1 damage to you and the damage can't be prevented.",
    );
    assert_eq!(split["effect"][0]["op"], "DEAL_DAMAGE_GROUP");
    for part in split["effect"][0]["body"].as_array().unwrap() {
        assert_eq!(part["unpreventable"], true);
    }
    reject(&["Synthetic Probe deals 1 damage to you. That damage can't be prevented or doubled."]);
}

/// REQ-ING-006. CR 509.1b, 611.2. Resolve the subject now and apply
/// the restriction's quality test when blockers are declared.
#[test]
fn req_ing_006_evasion_keeps_duration_and_blocker_predicates() {
    let limited =
        snapshot("Target creature can't be blocked by creatures with power 4 or less this turn.");
    let part = &limited["effect"][0]["effects"][0];
    assert_eq!(part["blockers"]["pred"], "POWER");
    assert_eq!(part["blockers"]["cmp"], "LE");
    assert_eq!(part["attackers"]["slot"], 0);
    let fast =
        snapshot("Target creature can't be blocked this combat except by creatures with haste.");
    assert_eq!(fast["effect"][0]["duration"]["kind"], "UNTIL_END_OF_COMBAT");
    assert_eq!(
        fast["effect"][0]["effects"][0]["blockedOnlyBy"]["keyword"],
        "HASTE"
    );
    let held = snapshot(
        "Target creature can't attack or block for as long as you control Synthetic Probe.",
    );
    assert_eq!(held["effect"][0]["duration"]["kind"], "WHILE_CONTROLLED_BY");
    assert_eq!(held["effect"][0]["effects"].as_array().unwrap().len(), 2);
    let group = snapshot(
        "Until end of turn, creatures you control can't be blocked by creatures without flying.",
    );
    assert!(
        group["effect"][0]["effects"][0]["attackers"]
            .to_string()
            .contains("CONTROLLED_BY")
    );
    reject(&[
        "Target creature can't be blocked by creatures with power 4 or less this turn unless you discard a rare card.",
    ]);
}

/// REQ-ING-006. CR 101.2, 611.2. Restrictions bind the player
/// specified by the resolving spell and keep their own duration.
#[test]
fn req_ing_006_temporary_player_restrictions() {
    let lands = snapshot("Target player can't play lands this turn.");
    assert_eq!(lands["effect"][0]["effects"][0]["action"], "PLAY_LAND");
    assert_eq!(lands["effect"][0]["effects"][0]["players"]["slot"], 0);
    let casting = snapshot("Until your next turn, target opponent can't cast creature spells.");
    let effect = &casting["effect"][0];
    assert_eq!(effect["duration"]["kind"], "UNTIL_YOUR_NEXT_TURN");
    assert!(
        effect["effects"][0]["objects"]
            .to_string()
            .contains("CREATURE")
    );
    let gain = snapshot("Players can't gain life this turn. Damage can't be prevented this turn.");
    assert_eq!(gain["effect"][0]["effects"][0]["action"], "CANT_GAIN_LIFE");
    assert_eq!(gain["effect"][1]["effects"][0]["action"], "PREVENT_DAMAGE");
    assert_eq!(
        snapshot("You can't play lands.")["effects"][0]["players"]["ref"],
        "CONTROLLER"
    );
    reject(&[
        "Target player can't play lands this turn unless they pay {1}.",
        "Target player can't cast creature spells.",
    ]);
}

#[test]
fn req_ing_010_counted_copy_tokens_and_exceptions() {
    let effect = |text: &str| snapshot(text)["effect"][0].clone();
    let op = effect("Create two tokens that are copies of target creature.");
    assert_eq!(op["count"]["LITERAL"], 2);
    assert_eq!(op["of"]["slot"], 0);
    let op = effect(
        "Create three tapped tokens that are copies of target artifact, except they're 2/2 and they aren't legendary.",
    );
    assert_eq!(op["count"]["LITERAL"], 3);
    assert_eq!(op["except"]["power"], 2);
    assert_eq!(op["except"]["tapped"], true);
    assert_eq!(op["except"]["removeSupertypes"][0], "Legendary");
    let op = effect("Create a token that's a copy of target creature, except it's legendary.");
    assert!(op.get("count").is_none());
    assert_eq!(op["except"]["addSupertypes"][0], "Legendary");
    let op =
        effect("Create a token that's a copy of target creature and that's tapped and attacking.");
    assert_eq!(op["except"]["attacking"], true);
    assert_eq!(op["except"]["tapped"], true);
    reject(&[
        "Create a tapped token that's a copy of target creature and that's attacking.",
        "Create a token that's a copy of target creature, except it's legendary and it isn't legendary.",
        "Create five token that's a copy of target creature.",
    ]);
}

/// REQ-ING-006. CR 613.4b. Neither short form implies a zero in
/// the unmentioned component.
#[test]
fn req_ing_006_single_base_component() {
    let effect = snapshot("Creatures your opponents control have base toughness 5.");
    assert_eq!(
        effect["effects"][0]["modification"],
        json!({"op":"SET_BASE_TOUGHNESS","value":5})
    );
    let temp = snapshot("Target attacking creature has base power 0 until end of turn.");
    assert_eq!(
        temp["effect"][0]["effects"][0]["modification"],
        json!({"op":"SET_BASE_POWER","value":0})
    );
    let mix = snapshot("Until end of turn, target creature has base power 4 and gains trample.");
    assert_eq!(mix["effect"][0]["effects"].as_array().unwrap().len(), 2);
    reject(&[
        "Target creature has base toughness 1/1 until end of turn.",
        "Creatures you control have base power 2 unless it's a holiday.",
    ]);
}

#[test]
fn req_ing_009_follow_named_permanents_without_targeting() {
    for (text, expected) in [
        (
            "Discard a card: Synthetic Probe gains indestructible until end of turn. Tap it.",
            "SELF",
        ),
        (
            "{1}: Untap Synthetic Probe. Put a +1/+1 counter on it.",
            "SELF",
        ),
        (
            "{1}: Untap equipped creature. Put a +1/+1 counter on it.",
            "EQUIPPED",
        ),
        (
            "Enchanted creature gets +1/+1 until end of turn. Untap it.",
            "ENCHANTED",
        ),
    ] {
        let ability = snapshot(text);
        assert_eq!(ability["effect"][1]["objects"]["ref"], expected, "{text}");
        assert!(ability.get("targets").is_none());
    }
    let trigger = snapshot("When Synthetic Probe enters, you may tap it. If you do, draw a card.");
    assert_eq!(trigger["effect"][0]["cost"][0]["cost"], "TAP_OBJECTS");
    assert_eq!(trigger["effect"][0]["cost"][0]["selector"]["ref"], "SELF");
    reject(&[
        "Untap Synthetic Probe. Draw a card. Tap it.",
        "When another creature enters, you may tap it. If you do, draw a card.",
    ]);
}

/// REQ-ING-006. CR 113.11. A bare loss does not prevent later grants.
#[test]
fn req_ing_006_forbid_keyword_is_distinct_from_removal() {
    let effect = snapshot("Other artifacts you control lose reach and can't have or gain reach.");
    let m = &effect["effects"][0]["modification"];
    assert_eq!(m["op"], "FORBID_KEYWORD");
    assert_eq!(m["keyword"], "REACH");
    let temp = snapshot("Target creature can't have flying until end of turn.");
    assert_eq!(
        temp["effect"][0]["effects"][0]["modification"]["op"],
        "FORBID_KEYWORD"
    );
    assert_eq!(
        snapshot("Other artifacts you control lose reach.")["effects"][0]["modification"]["op"],
        "REMOVE_KEYWORD"
    );
    reject(&["Other artifacts you control lose reach and can't have or gain flying."]);
}

#[test]
fn req_ing_009_remove_selected_counter_kinds() {
    let op = |text: &str| snapshot(text)["effect"][0].clone();
    let all = op("Remove all counters from target permanent.");
    assert_eq!(all["op"], "REMOVE_SELECTED_COUNTERS");
    assert!(all.get("count").is_none() && all.get("kind").is_none());
    let one = op("Remove a counter from target creature.");
    assert_eq!(one["count"]["LITERAL"], 1);
    assert!(one.get("kind").is_none());
    let some = op("Remove up to three counters from target permanent.");
    assert_eq!(some["upTo"], true);
    assert_eq!(some["count"]["LITERAL"], 3);
    let specified = op("Remove up to two +1/+1 counters from target creature.");
    assert_eq!(specified["kind"], "+1/+1");
    assert_eq!(specified["upTo"], true);
    let any = op("Remove any number of charge counters from target artifact.");
    assert_eq!(any["kind"], "charge");
    assert!(any.get("count").is_none());
    let typed = op("Remove two charge counters from target artifact.");
    assert_eq!(typed["op"], "REMOVE_COUNTERS");
    reject(&[
        "Remove up to counters from target creature.",
        "Remove a counter from target creature for each artifact you control.",
    ]);
}

/// REQ-ING-006. Name the previous controller without targeting the card
/// in its new zone. A second action cannot move the departed target again.
#[test]
fn req_ing_006_prior_controller_by_noun() {
    for (action, kind) in [
        ("Destroy target creature", "creature"),
        ("Destroy target land", "land"),
        ("Destroy target Island", "land"),
        ("Exile target artifact or enchantment", "permanent"),
        ("Destroy target artifact", "artifact"),
        ("Counter target noncreature spell", "spell"),
    ] {
        let line = format!("{action}. Synthetic Probe deals 2 damage to that {kind}'s controller.");
        let a = snapshot(&line);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(
            a["effect"][1]["recipients"],
            json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
        );
    }
    let a = snapshot(
        "Whenever a land enters, Synthetic Probe deals 2 damage to that land's controller.",
    );
    assert_eq!(a["trigger"]["event"]["bind"]["object"], "$triggerSubject");
    reject(&[
        "Destroy target land. That creature's controller draws a card.",
        "Destroy two target artifacts. That artifact's controller draws a card.",
        "Destroy target land or creature. That land's controller draws a card.",
        "Counter target activated ability. That spell's controller draws a card.",
        "Exile target artifact. Tap that permanent.",
        "Whenever a creature enters, that land's controller draws a card.",
    ]);
}

/// REQ-ING-009, CR 701.40a. "It" after a manifest action is the permanent that the action made.
#[test]
fn req_ing_009_manifested_card_is_the_antecedent() {
    let first = "When Synthetic Probe enters, manifest the top card of your library";
    let a = snapshot(&format!("{first}, then put a +1/+1 counter on it."));
    let step = &a["effect"][0];
    assert_eq!(step["op"], "FOLLOW_MOVE", "{a}");
    assert_eq!(step["body"][0]["op"], "MANIFEST");
    assert_eq!(step["body"][1]["objects"]["var"], "$manifested");
    let a = snapshot(&format!("{first}."));
    assert_eq!(a["effect"][0]["op"], "MANIFEST");
    let dread = "When Synthetic Probe enters, manifest dread, then put a +1/+1 counter on it.";
    reject(&[dread]);
}

/// REQ-ING-006, REQ-ING-009. The grammatical subject of an optional
/// action chooses and receives the result, even after a zone change.
#[test]
fn req_ing_009_opt_in_for_each_recipient() {
    let a = snapshot("Counter target spell. That spell's controller may draw a card.");
    let may = &a["effect"][1];
    assert_eq!(may["op"], "MAY");
    assert_eq!(
        may["player"],
        json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
    );
    assert_eq!(may["body"][0]["player"], may["player"]);
    let a = snapshot("Whenever a creature dies, that creature's controller may draw a card.");
    assert_eq!(a["trigger"]["event"]["bind"]["object"], "$departedSubject");
    assert_eq!(a["effect"][0]["player"]["of"]["var"], "$departedSubject");
    let a = snapshot("Each player may draw a card for each creature they control.");
    let may = &a["effect"][0];
    assert_eq!(may["bind"], "$choosing");
    assert_eq!(may["body"][0]["player"]["var"], "$choosing");
    assert!(may["body"][0]["count"].to_string().contains("$choosing"));
    let a = snapshot("When Synthetic Probe enters, each opponent may scry 1.");
    assert_eq!(a["effect"][0]["op"], "FOR_EACH");
    let may = &a["effect"][0]["body"][0];
    assert_eq!(may["player"]["var"], "$choosing");
    assert_eq!(may["body"][1]["player"]["var"], "$choosing");
    for line in [
        "Target opponent may draw two cards.",
        "Target player may gain 2 life.",
        "Target player may mill two cards.",
        "Target player may discard a card.",
    ] {
        let a = snapshot(line);
        let may = &a["effect"][0];
        assert_eq!(may["player"]["slot"], 0);
        assert_eq!(may["body"][0]["player"], may["player"]);
        assert!(may.get("bind").is_none());
    }
    reject(&[
        "Each player may draw a card if they win.",
        "That creature's controller may draw a card.",
    ]);
}

/// REQ-ING-009. A second paragraph with a conditional alternative
/// uses one test and one target, including with an ability word.
#[test]
fn req_ing_009_spell_replacement_paragraphs() {
    for text in [
        "Synthetic Probe deals 1 damage to target creature.\nRaid — Synthetic Probe deals 4 damage instead if you attacked this turn.",
        "Synthetic Probe deals 1 damage to target creature.\nMetalcraft — If you control three or more artifacts, it deals 4 damage instead.",
        "Target creature gets +1/+1 until end of turn.\nMorbid — That creature gets +3/+3 until end of turn instead if a creature died this turn.",
        "Put a +1/+1 counter on target creature.\nMorbid — Put two +1/+1 counters on that creature instead if a creature died this turn.",
    ] {
        let word = text
            .split_once('\n')
            .unwrap()
            .1
            .split_once(" — ")
            .unwrap()
            .0;
        let mut card = record(text);
        card.keywords = vec![word.to_string()];
        let parsed = Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&card);
        assert!(parsed.keywords.unsupported.is_empty());
        assert_eq!(
            parsed.abilities[0][0].ast[0].base().ability_word.as_deref(),
            Some(word)
        );
        assert!(parsed.fully_parsed(), "{text}: {:?}", parsed.abilities);
        assert_eq!(parsed.faces[0].abilities.len(), 1);
        let line = &parsed.faces[0].abilities[0];
        assert_eq!(line.original, text);
        assert_eq!(line.body.spans.len(), line.body.tokens.tokens().len());
        assert_eq!(line.body.spans.last().unwrap().1, line.body.text.len());
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let action = &a["effect"][0];
        assert_eq!(action["op"], "IF");
        assert_ne!(action["then"], action["else"]);
        for arm in ["then", "else"] {
            assert!(action[arm].to_string().contains("TARGET"));
        }
    }
    let a = snapshot("Draw a card. Draw two cards instead if you control a land.");
    let branch = &a["effect"][0];
    assert_eq!(branch["then"][0]["count"]["LITERAL"], 2);
    assert_eq!(branch["else"][0]["count"]["LITERAL"], 1);
    reject(&[
        "Draw a card. Draw two cards instead if you control a cloud of ideas.",
        "Destroy target land. Destroy target creature instead if you control a land.",
        "Draw a card.\nRaid — Destroy target creature instead if you attacked this turn.",
    ]);
}

/// REQ-ING-009. Repeated mode choices keep the original list and
/// choice bounds. Ordinary choices remain distinct.
#[test]
fn req_ing_009_repeatable_mode_header() {
    for (header, min, max) in [("three", 3, 3), ("up to four", 0, 4)] {
        let line = format!(
            "Choose {header}. You may choose the same mode more than once.\n• Target player gains 2 life.\n• Draw a card."
        );
        let a = snapshot(&line);
        let modes = &a["modes"];
        assert_eq!(modes["repeatsAllowed"], true);
        assert_eq!(modes["min"], min);
        assert_eq!(modes["max"], max);
        assert_eq!(modes["modes"].as_array().unwrap().len(), 2);
        assert_eq!(modes["modes"][0]["targets"][0]["slot"], 0);
    }
    reject(&[
        "Choose three —\n• Draw a card.\n• Gain 2 life.",
        "Choose zero. You may choose the same mode more than once.\n• Draw a card.\n• Gain 2 life.",
    ]);
}

/// REQ-ING-009. No choice can exceed the pawprint budget. Equal prices
/// do not collapse the distinct printed options. Repeated targeted modes
/// have their own bindings.
#[test]
fn req_ing_009_pawprint_prices() {
    let line = "Choose up to three {P} worth of modes. You may choose the same mode more than once.\n{P} — Target player gains 1 life.\n{P}{P} — Draw a card.";
    let a = snapshot(line);
    let set = &a["modes"];
    assert_eq!(set["min"], 0);
    assert_eq!(set["max"], 1);
    let mut counts = vec![];
    for option in set["modes"].as_array().unwrap() {
        let instructions = option["effect"].as_array().unwrap();
        let targets = option["targets"].as_array().map_or(&[][..], Vec::as_slice);
        let mut n = 0;
        for op in instructions {
            if op["op"] == "GAIN_LIFE" {
                assert_eq!(op["player"]["slot"], targets[n]["slot"]);
                n += 1;
            } else {
                assert_eq!(op["op"], "DRAW");
            }
        }
        assert_eq!(n, targets.len());
        counts.push((n, instructions.len() - n));
    }
    counts.sort_unstable();
    assert_eq!(counts, [(0, 1), (1, 0), (1, 1), (2, 0), (3, 0)]);
    let fixed = line.replace(" You may choose the same mode more than once.", "");
    assert_eq!(
        snapshot(&fixed)["modes"]["modes"].as_array().unwrap().len(),
        3
    );
    assert_eq!(
        snapshot(&line.replace("{P}{P}", "{P}"))["modes"]["modes"]
            .as_array()
            .unwrap()
            .len(),
        9
    );
    for bad in [
        line.replace("three {P}", "zero {P}"),
        line.replace("{P}{P} —", "{P}{P}{P}{P} —"),
        line.replace("{P}{P} — Draw a card", "{P}{P} — Make a wish"),
    ] {
        assert!(!parse(&bad).fully_parsed(), "{bad}");
    }
}

/// REQ-ING-009. A flavor caption does not create an ability or
/// remove an unrecognized instruction from a mode.
#[test]
fn req_ing_009_named_options() {
    let text = "Choose one —\n• Rest — Draw a card.\n• Retreat — Return target creature to its owner's hand.";
    let a = snapshot(text);
    let modes = &a["modes"]["modes"];
    assert_eq!(modes[0]["effect"][0]["op"], "DRAW");
    assert_eq!(modes[1]["effect"][0]["op"], "MOVE");
    assert_eq!(modes[1]["targets"][0]["slot"], 0);
    assert!(!parse(&text.replace("Draw a card.", "Write a letter.")).fully_parsed());
    assert!(!parse(&text.replace("Rest", "Pay 2 life")).fully_parsed());
}

#[test]
fn req_ing_009_instead_keeps_one_counter_move_or_token_definition() {
    let counter = snapshot(
        "Counter target noncreature spell unless its controller pays {2}.\nFerocious — If you control a creature with power 4 or greater, counter that spell instead.",
    );
    let step = &counter["effect"][0];
    assert_eq!(step["op"], "IF");
    assert_eq!(step["then"][0]["objects"], step["else"][0]["objects"]);
    assert!(step["then"][0].get("unless").is_none());
    assert_eq!(step["else"][0]["unless"][0]["mana"], "{2}");
    let card = snapshot(
        "Return target creature card from your graveyard to your hand.\nThreshold — Return that card from your graveyard to the battlefield tapped instead if there are seven or more cards in your graveyard.",
    );
    assert_eq!(card["targets"].as_array().unwrap().len(), 1);
    let step = &card["effect"][0];
    assert_eq!(step["then"][0]["toZone"], "BATTLEFIELD");
    assert_eq!(step["then"][0]["tapped"], true);
    assert_eq!(step["else"][0]["toZone"], "HAND");
    let tokens = snapshot(
        "Create two 1/1 white Human creature tokens.\nFateful hour — If you have 5 or less life, create four of those tokens instead.",
    );
    let step = &tokens["effect"][0];
    assert_eq!(step["then"][0]["count"]["LITERAL"], 4);
    assert_eq!(step["then"][0]["inline"], step["else"][0]["inline"]);
    reject(&[
        "Draw a card. If you control a land, create three of those tokens instead.",
        "Destroy target creature. If you control a land, counter that spell instead.",
        "Return target creature to its owner's hand. If you control a land, return that card from your graveyard to the battlefield instead.",
    ]);
}

#[test]
fn req_ing_009_emblems_have_distinct_command_abilities() {
    let a = snapshot(
        r#"You get an emblem with "Creatures you control get +1/+1" and "Whenever you gain life, draw a card.""#,
    );
    let op = &a["effect"][0];
    assert_eq!(op["op"], "CREATE_EMBLEM");
    assert_eq!(op["player"]["ref"], "CONTROLLER");
    let abilities = op["abilities"].as_array().unwrap();
    assert_eq!(abilities.len(), 2);
    assert_eq!(abilities[0]["kind"], "STATIC");
    assert_eq!(abilities[1]["kind"], "TRIGGERED");
    assert_ne!(abilities[0]["abilityId"], abilities[1]["abilityId"]);
    assert!(
        abilities
            .iter()
            .all(|a| a["functionsIn"] == json!(["COMMAND"]))
    );
    let target = snapshot(
        r#"Target opponent gets an emblem with "At the beginning of your upkeep, you lose 1 life.""#,
    );
    assert_eq!(target["effect"][0]["player"]["slot"], 0);
    assert_eq!(
        target["effect"][0]["abilities"][0]["effect"][0]["player"]["ref"],
        "CONTROLLER"
    );
    reject(&[
        r#"You get an emblem with "Draw a card.""#,
        r#"You get an emblem with "Creatures you control have flying" and "An unsupported instruction.""#,
    ]);
}

/// REQ-ING-009. CR 608.2d, 122.5. Distinguish amounts selected on
/// resolution from the targets chosen on announcement.
#[test]
fn req_ing_009_bounded_amount_choices() {
    let a = snapshot(
        "{X}{G}: Put up to X spark counters on Synthetic Probe. This ability can't cause the total number of spark counters on Synthetic Probe to be greater than eight. Activate only during your upkeep.",
    );
    let effect = &a["effect"][0];
    assert_eq!(effect["choice"]["kind"], "NUMBER");
    assert_eq!(effect["choice"]["max"]["MATH"]["lhs"], "X");
    assert_eq!(effect["body"][0]["maximumTotal"], 8);
    assert_eq!(
        effect["body"][0]["count"]["MEMORY"],
        "resolution.number.$quantity"
    );
    let b = snapshot("Put up to three charge counters on target artifact.");
    assert_eq!(b["targets"][0]["min"], 1);
    assert_eq!(b["effect"][0]["choice"]["max"]["LITERAL"], 3);
    let draw = snapshot("Target opponent draws up to four cards.");
    assert_eq!(draw["effect"][0]["choice"]["chooser"]["ref"], "TARGET");
    let mill = snapshot("Each player mills up to six cards.");
    assert_eq!(mill["effect"][0]["op"], "FOR_EACH");
    assert_eq!(mill["effect"][0]["body"][0]["body"][0]["op"], "MILL");
    let mov = snapshot("Move a charge counter from target artifact onto another target artifact.");
    assert_eq!(mov["targets"][1]["previous"], "DIFFERENT");
    reject(&[
        "{3}: Put up to two spark counters on Synthetic Probe. This ability can't cause the total number of flame counters on Synthetic Probe to be greater than three.",
        "{2}: Put up to four spark counters on Synthetic Probe. This ability can't cause the total number of spark counters on target artifact to be greater than five.",
        "Draw up to many cards.",
    ]);
}

/// REQ-ING-009. CR 106.1b, 608.2h. Use the resolution-time group count.
/// The color choice either surrounds one group or belongs to each unit.
#[test]
fn req_ing_009_named_card_amounts_retain_zone_and_owner() {
    for line in [
        "Add {R}{R}, then add {R} for each card named Synthetic Probe in each graveyard.",
        "Draw a card, then draw cards equal to the number of cards named Synthetic Probe in all graveyards.",
    ] {
        let ast = snapshot(line);
        let count = ast["effect"][1].to_string();
        assert!(
            count.contains("HAS_NAME") && count.contains("Synthetic Probe"),
            "{ast}"
        );
        assert!(
            count.contains("GRAVEYARD") && !count.contains("OWNED_BY"),
            "{ast}"
        );
    }
    let ast = snapshot("Add {B} for each creature card named Synthetic Probe in your graveyard.");
    let count = ast["effect"][0]["times"]["COUNT"].to_string();
    for label in ["GRAVEYARD", "HAS_NAME", "OWNED_BY", "IS_CREATURE"] {
        assert!(count.contains(label), "{ast}");
    }
}

#[test]
fn req_ing_009_resolving_mana_scales_at_resolution() {
    for (line, zone) in [
        ("Add {R} for each creature you control.", "BATTLEFIELD"),
        ("Add {R} for each card in your hand.", "HAND"),
        (
            "Add {B} for each creature card in your graveyard.",
            "GRAVEYARD",
        ),
        ("Add {R} for each Goblin on the battlefield.", "BATTLEFIELD"),
    ] {
        let a = snapshot(line);
        let op = &a["effect"][0];
        assert_eq!(op["op"], "REPEAT", "{line}");
        assert_eq!(op["times"]["COUNT"]["zones"][0], zone, "{line}");
        assert_eq!(op["body"][0]["id"], "native.mana.add");
    }
    let a = snapshot(
        "At the beginning of your first main phase, add {B} for each charge counter on Synthetic Probe.",
    );
    assert_eq!(
        a["effect"][0]["times"]["ATTR"]["attr"]["COUNTERS"],
        "charge"
    );
    let a = snapshot(
        "Add {R} for each Berserker you control. Until end of turn, you don't lose this mana as steps and phases end.",
    );
    assert_eq!(
        a["effect"][0]["body"][0]["params"]["keepUntil"],
        "END_OF_TURN"
    );
    let a = snapshot(
        "At the beginning of your first main phase, add X mana of any one color, where X is the number of creatures you control.",
    );
    let choose = &a["effect"][0];
    assert_eq!(choose["op"], "CHOOSE_MODE");
    assert_eq!(choose["modes"].as_array().unwrap().len(), 5);
    assert_eq!(choose["modes"][0]["effect"][0]["op"], "REPEAT");
    let a = snapshot("Add {R} or {G} for each creature you control.");
    assert_eq!(a["effect"][0]["body"][0]["op"], "CHOOSE_MODE");
    let a = snapshot("When Synthetic Probe dies, draw a card for each +1/+1 counter on it.");
    let counters = &a["effect"][0]["count"]["ATTR"];
    assert_eq!(counters["attr"]["COUNTERS"], "+1/+1");
    assert!(counters["ref"] == "BOUND" || counters["ref"] == "SOURCE_LKI");
    reject(&[
        "Add {B} for each creature you control unless you don't.",
        "Add {R} for each charge counter on it.",
        "Draw a card for each charge counter on it.",
        "Add {G} for each card revealed this way.",
    ]);
}

/// REQ-ING-009, REQ-CAST-001. Distinguish a price on the spell
/// itself from a source granting a price to matching spells.
#[test]
fn req_ing_009_granted_alternative() {
    for (payment, kind) in [
        ("{3}{U}", "PAY_MANA"),
        ("four life", "PAY_LIFE"),
        ("six {E}", "PAY_ENERGY"),
    ] {
        let a = snapshot(&format!(
            "You may pay {payment} rather than pay the mana cost for artifact spells you cast from your hand."
        ));
        let rule = &a["effects"][0];
        assert_eq!(rule["kind"], "ALT_COST_GRANT");
        assert_eq!(rule["players"]["ref"], "CONTROLLER");
        assert_eq!(rule["cost"][0]["cost"], kind);
        assert_eq!(rule["spells"]["zones"], json!(["STACK"]));
        assert_eq!(rule["castOrigin"], "HAND");
    }
    let all = snapshot("You may pay {7} rather than pay the mana cost for spells you cast.");
    assert!(all["effects"][0].get("castOrigin").is_none());
    let exile =
        snapshot("You may pay {4} rather than pay the mana cost for a spell you cast from exile.");
    assert_eq!(exile["effects"][0]["castOrigin"], "EXILE");
    reject(&[
        "You may pay {X} rather than pay the mana cost for spells you cast.",
        "You may pay {3} rather than pay the mana cost for spells you cast from your library.",
        "You may pay four life rather than pay the mana cost for spells an opponent casts.",
    ]);
}

/// REQ-ING-009, REQ-TURN-003. CR 500.7, 614.10. Each extra or
/// skipped turn is independent. Skip only the named window.
#[test]
fn req_ing_009_extra_and_skipped_turn_recipients() {
    let a = snapshot("Target player takes an extra turn after this one.");
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        a["effect"][0]["params"]["player"],
        json!({"ref":"TARGET","slot":0})
    );
    let a = snapshot("Target player takes two extra turns after this one.");
    assert_eq!(a["effect"][0]["times"]["LITERAL"], 2);
    assert_eq!(a["effect"][0]["body"][0]["params"]["player"]["slot"], 0);
    for (text, field, window) in [
        (
            "Target opponent skips their next combat phase.",
            "phase",
            "Combat",
        ),
        ("Target player skips their next draw step.", "step", "Draw"),
        (
            "Each opponent skips their next untap step.",
            "step",
            "Untap",
        ),
    ] {
        let a = snapshot(text);
        let op = &a["effect"][0];
        assert_eq!(op["id"], "native.turn.skip");
        assert_eq!(op["params"][field], window);
        assert!(op["params"]["player"].is_object());
    }
    let a = snapshot("Draw four cards. You skip your next turn.");
    assert_eq!(
        a["effect"][1]["params"],
        json!({"player":{"ref":"CONTROLLER"}})
    );
    reject(&[
        "You skip your draw step this turn.",
        "Target player takes an extra turn after their next turn.",
        "Players skip their upkeep steps.",
    ]);
}

/// REQ-ING-008, REQ-ING-009. CR 601.2h and 701.20. A single
/// reveal retains its compact encoding. A typed hand predicate
/// cannot see the hand of another player.
#[test]
fn req_ing_009_multiple_reveal_costs() {
    let single = snapshot("Reveal an artifact card from your hand: Gain 2 life.");
    assert!(single["cost"][0].get("count").is_none());
    let two = snapshot("{1}, Reveal two red cards from your hand: Draw a card.");
    assert_eq!(two["cost"][1]["count"]["LITERAL"], 2);
    assert!(two["cost"][1]["selector"].to_string().contains("HAS_COLOR"));
    let all = snapshot(
        "If you have no land cards in hand, you may reveal your hand rather than pay this spell's mana cost.",
    );
    let item = &all["effects"][0]["cost"][0];
    assert_eq!(item["cost"], "REVEAL");
    assert_eq!(item["count"]["COUNT"], item["selector"]);
    assert_eq!(all["condition"]["rhs"]["LITERAL"], 0);
    assert!(all["condition"]["lhs"].to_string().contains("Land"));
    reject(&[
        "Reveal two invented cards from your hand: Gain 2 life.",
        "Reveal two cards from your graveyard: Gain 2 life.",
        "Reveal two red cards from your hand that share a type: Gain 2 life.",
    ]);
}

/// REQ-ING-008. Require both the X price and the bound. An
/// unrelated suffix remains available for diagnostics.
#[test]
fn req_ing_008_suspend_variable_payment() {
    let k = snapshot("Suspend X—{X}{3}{R}. X can't be 0.");
    assert_eq!(k["keyword"], "SUSPEND");
    assert_eq!(k["params"]["counterCountFromX"], true);
    assert_eq!(k["params"]["n"], 1);
    let fixed = snapshot("Suspend 3—{1}{W}");
    assert!(fixed["params"].get("counterCountFromX").is_none());
    reject(&[
        "Suspend X—{2}{G}. X can't be 0.",
        "Suspend X—{X}{G}. X can't be two.",
        "Suspend X—{X}{G}. X can't be 0. Invalid tail.",
    ]);
}

/// REQ-ING-009, CR 611.2c, 702.34a. The price is part of the grant.
#[test]
fn req_ing_009_graveyard_flashback_prices() {
    let one = snapshot(
        "Target sorcery card in your graveyard gains flashback until end of turn. The flashback cost is equal to its mana cost.",
    );
    assert_eq!(one["targets"][0]["selector"]["zones"], json!(["GRAVEYARD"]));
    let grant = &one["effect"][0]["effects"][0]["modification"];
    assert_eq!(grant["keyword"], "FLASHBACK");
    assert_eq!(grant["params"]["costFromMana"], true);
    let all = snapshot(
        "Each instant and sorcery card in your graveyard gains flashback until end of turn. The flashback cost is equal to its mana cost.",
    );
    assert_eq!(
        all["effect"][0]["effects"][0]["affected"]["zones"],
        json!(["GRAVEYARD"])
    );
    let discount = snapshot(
        "Flashback {7}{U}. Synthetic Probe costs {X} less to cast this way, where X is the greatest mana value of a leader you own on the battlefield or in the command zone.",
    );
    assert_eq!(
        discount["params"]["discountByGreatestManaValue"]["zones"],
        json!(["BATTLEFIELD", "COMMAND"])
    );
    reject(&[
        "Target instant card in your graveyard gains flashback until end of turn.",
        "Each sorcery card in your graveyard gains flashback until end of turn. The flashback cost is equal to its power.",
        "Flashback {3}. Synthetic Probe costs {X} less to cast this way, where X is a mystery.",
    ]);
}

/// REQ-ING-009. CR 113.7a, 113.9. The target is one stack
/// ability. Its source never adds a second target.
#[test]
fn req_ing_009_stack_source_selector_and_ability_payer() {
    for (source, kind) in [
        ("a creature", "IS_CREATURE"),
        ("a colorless", "IS_COLORLESS"),
        ("an enchantment", "Enchantment"),
        ("an artifact or enchantment", "OR"),
    ] {
        let line = format!(
            "Copy target activated or triggered ability you control from {source} source. You may choose new targets for the copy."
        );
        let a = snapshot(&line);
        let target = &a["targets"][0];
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(target["stackKind"], "ABILITY");
        assert_eq!(target["selector"]["pred"], "CONTROLLED_BY");
        assert!(
            target["stackTargets"]["source"].to_string().contains(kind),
            "{a}"
        );
    }
    let a = snapshot(
        "Counter target activated ability from an artifact source unless that ability's controller pays {W}.",
    );
    assert_eq!(a["targets"][0]["stackKind"], "ACTIVATED");
    assert!(a["effect"][0]["unless"].is_array());
}

/// REQ-ING-009. A main phase following combat is inserted at
/// the same anchor in reverse order, per CR 500.8.
#[test]
fn req_ing_009_additional_phase_order() {
    let a = snapshot(
        "Untap target creature. After this main phase, there is an additional combat phase followed by an additional main phase.",
    );
    let body = &a["effect"][1]["body"];
    assert_eq!(body[0]["params"]["after"], "THIS_MAIN", "{a}");
    assert_eq!(body[0]["params"]["phase"], "PostcombatMain");
    assert_eq!(body[1]["params"]["phase"], "Combat");
    let b = snapshot(
        "Whenever Synthetic Probe attacks, if it's the first combat phase of the turn, untap it. After this phase, there is an additional combat phase.",
    );
    assert!(
        b["interveningIf"].to_string().contains("turn.firstCombat"),
        "{b}"
    );
    assert_eq!(b["effect"][1]["params"]["after"], "CURRENT");
    let c =
        snapshot("If it's your main phase, there is an additional combat phase after this phase.");
    assert!(c.to_string().contains("turn.controllerMain"), "{c}");
}

/// REQ-ING-009. Two sequential damage instructions are distinct
/// from a fight. An attachment's host does not occupy a target slot.
#[test]
fn req_ing_009_damage_to_source_or_attachment() {
    let a = snapshot(
        "Synthetic Probe deals damage equal to its power to target creature. That creature deals damage equal to its power to Synthetic Probe.",
    );
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(a["effect"][1]["source"]["slot"], 0, "{a}");
    assert_eq!(a["effect"][1]["target"]["ref"], "SELF", "{a}");
    let b = snapshot("When Synthetic Probe enters, it deals 1 damage to enchanted creature.");
    assert_eq!(b["effect"][0]["recipients"]["ref"], "ENCHANTED", "{b}");
}

/// REQ-ING-009. Scope the current attack destination to one attacker.
#[test]
fn req_ing_009_damage_current_attack_destination() {
    for line in [
        "Whenever Synthetic Probe attacks, it deals 1 damage to the player or luminary it's attacking.",
        "Whenever Synthetic Probe becomes blocked, it deals 1 damage to the player or luminary it's attacking.",
        "Whenever a creature you control attacks, Synthetic Probe deals 1 damage to the player or luminary that creature is attacking.",
        "Whenever equipped creature attacks, it deals damage equal to its power to the player or luminary it's attacking.",
    ] {
        let a = snapshot(line);
        assert_eq!(
            a["trigger"]["event"]["bind"]["object"], "$triggerSubject",
            "{a}"
        );
        let r = &a["effect"][0]["recipients"]["conditions"];
        assert_eq!(r[0]["ref"], "ATTACK_TARGET_OF", "{a}");
        assert_eq!(r[0]["of"]["var"], "$triggerSubject");
        assert_eq!(r[1]["conditions"][1]["value"]["name"], "Luminary");
        assert!(a.get("targets").is_none());
    }
    reject(&[
        "Synthetic Probe deals 1 damage to the player or luminary it's attacking.",
        "When Synthetic Probe enters, it deals 1 damage to the player or luminary it's attacking.",
        "Whenever one or more creatures you control attack, Synthetic Probe deals 1 damage to the player or luminary it's attacking.",
    ]);
}

/// REQ-ING-009. CR 110.2a. Keep the search chooser, the searched
/// library owner and the controller of a permanent separate.
#[test]
fn req_ing_009_search_under_stated_controller() {
    let a = snapshot(
        "Search target opponent's library for a creature card and put that card onto the battlefield under your control. Then that player shuffles.",
    );
    let find = &a["effect"][0];
    assert_eq!(find["choice"]["chooser"]["ref"], "CONTROLLER");
    assert_eq!(find["underControlOf"]["ref"], "CONTROLLER");
    assert_eq!(find["player"]["ref"], "TARGET");
    assert_eq!(a["effect"][1]["player"], find["player"]);
    let a = snapshot(
        "Search your library for a Forest card, put it onto the battlefield tapped under target player's control, then shuffle.",
    );
    let find = &a["effect"][0];
    assert_eq!(find["player"]["ref"], "CONTROLLER");
    assert_eq!(find["underControlOf"]["slot"], 0);
    assert_eq!(find["tapped"], true);
}

/// REQ-ING-009. CR 118.12a. Countering a stack item may involve a
/// computed amount, one compound payment, or an exclusive choice of fees.
#[test]
fn req_ing_009_counter_payment_is_a_single_resolution_choice() {
    let fee = |tail: &str| {
        snapshot(&format!(
            "Counter target blue spell unless its controller {tail}."
        ))["effect"][0]
            .clone()
    };
    let twice = fee("pays twice {X}");
    assert_eq!(twice["genericUnless"]["MATH"]["rhs"], "X");
    let scaled = fee("pays {7} plus an additional {4} for each artifact you control");
    assert_eq!(scaled["genericUnless"]["MATH"]["lhs"]["LITERAL"], 7);
    assert_eq!(
        scaled["genericUnless"]["MATH"]["rhs"]["MATH"]["lhs"]["LITERAL"],
        4
    );
    let total = fee("pays {G} and 5 life");
    assert_eq!(total["unless"][0]["mana"], "{G}");
    assert_eq!(total["unless"][1]["amount"]["LITERAL"], 5);
    for (action, zone) in [
        ("discards their hand", "HAND"),
        ("exiles all cards from their graveyard", "GRAVEYARD"),
    ] {
        let whole = fee(action);
        assert_eq!(whole["unless"][0]["selector"]["zones"][0], zone);
        assert_eq!(
            whole["unless"][0]["count"]["COUNT"],
            whole["unless"][0]["selector"]
        );
    }
    let first = fee("pays {R} or {7}");
    assert_eq!(first["cost"][0]["mana"], "{R}");
    assert_eq!(first["body"][0]["cost"][0]["mana"], "{7}");
    assert_eq!(first["body"][0]["body"][0]["op"], "COUNTER_SPELL");
    let paid = fee("pays {9}. If they do, surveil 4");
    assert_eq!(paid["payer"]["of"]["slot"], 0);
    assert_eq!(paid["body"][0]["op"], "COUNTER_SPELL");
    assert_eq!(paid["ifPaid"][0]["key"], "action.surveil.looked");
    assert_eq!(paid["ifPaid"][0]["objects"]["count"]["LITERAL"], 4);
    reject(&[
        "Counter target red spell unless its controller pays twice {R}.",
        "Counter target activated ability unless that spell's controller pays {5}.",
        "Counter target green spell unless that player pays {2}.",
        "Counter target spell. If they do, draw three cards.",
        "Counter target spell unless its controller pays {G} plus an additional {1} for each land you control.",
    ]);
}

/// REQ-ING-009. The targeting spell or activation is distinct from
/// the targeted permanent. An unrelated event cannot supply the referent.
#[test]
fn req_ing_009_counter_payment_keeps_the_event_identity() {
    let original = snapshot(
        "Whenever an opponent casts a green spell, counter it unless that player pays {8}.",
    );
    assert_eq!(original["effect"][0]["payer"]["var"], "$eventPlayer");
    assert_eq!(
        original["effect"][0]["body"][0]["objects"]["var"],
        "$triggerSubject"
    );
    let both = snapshot(
        "Whenever Synthetic Probe becomes the target of a spell or ability an opponent controls, counter that spell or ability unless its controller pays {9}.",
    );
    assert_eq!(both["effect"][0]["abilities"], true);
    assert_eq!(both["effect"][0]["objects"]["var"], "$triggerSubject");
    reject(&[
        "Counter it unless its controller pays {6}.",
        "Whenever another creature enters, counter it.",
        "Whenever a player casts a red spell, counter that spell or ability.",
    ]);
}

/// CR 201.5. Both word orders restrict the controller and the printed name.
#[test]
fn req_ing_009_named_artifact_in_either_order() {
    for suffix in [
        "artifact you control named Synthetic Probe",
        "artifact named Synthetic Probe you control",
    ] {
        let ast = snapshot(&format!("{{T}}: Add {{C}} for each {suffix}."));
        let value = ast.to_string();
        for expected in ["COUNT", "HAS_NAME", "Synthetic Probe", "CONTROLLED_BY"] {
            assert!(value.contains(expected), "{suffix}: {ast}");
        }
    }
}

/// REQ-ING-009. CR 702.14. Named and unqualified ability losses have different scopes.
#[test]
fn req_ing_009_landwalk_preserves_variants_in_each_context() {
    let typed = snapshot("Equipped creature has nonbasic landwalk.");
    let types = &typed["effects"][0]["modification"]["ability"]["params"]["types"];
    assert_eq!(
        types,
        &json!([{"kind":"SUPERTYPE","value":"Basic","not":true}])
    );
    let target = snapshot("Destroy target creature with islandwalk.");
    assert!(
        target["targets"][0]["selector"]
            .to_string()
            .contains("ISLANDWALK")
    );
    let a = snapshot("Creatures without flying or forestwalk can't attack.");
    let selector = a["effects"][0]["attackers"].to_string();
    assert!(
        selector.contains("NOT") && selector.contains("FORESTWALK") && selector.contains("FLYING")
    );
    let temporary = snapshot("Target creature loses swampwalk until end of turn.");
    assert_eq!(
        temporary["effect"][0]["effects"][0]["modification"]["keyword"],
        "SWAMPWALK"
    );
    let all = snapshot("Target creature loses all landwalk abilities until end of turn.");
    assert_eq!(
        all["effect"][0]["effects"][0]["modification"]["keyword"],
        "LANDWALK"
    );
    let group = snapshot(
        "Creatures with landwalk abilities can be blocked as though they didn't have those abilities.",
    );
    assert_eq!(group["effects"][0]["ignoreLandwalk"], "ALL");
    let created = snapshot("Create a 2/2 blue Bird creature token with islandwalk.");
    assert_eq!(
        created["effect"][0]["inline"]["compiledAbilities"][0]["params"]["types"],
        json!(["Island"])
    );
    reject(&[
        "Target creature loses bogwalk until end of turn.",
        "Equipped creature has unknown landwalk.",
    ]);
}

/// REQ-ING-006, REQ-ING-009. Corroborate a translated ability word
/// against the printed anchor. The ballot and both outcomes must parse.
#[test]
fn req_ing_006_vote_metadata_requires_a_complete_ballot() {
    let parse = |line: &str| {
        let record = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000252",
            "name":"Synthetic Ballot",
            "type_line":"Sorcery",
            "layout":"normal",
            "mana_cost":"{4}",
            "keywords":["Will of the Planeswalkers"],
            "oracle_text":line,
        }))
        .unwrap();
        Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&record)
    };
    let text = "Will of the Planeswalkers — Starting with you, each player votes for dusk or dawn. If dawn gets more votes, you gain 8 life. If dusk gets more votes or the vote is tied, you draw three cards.";
    let card = parse(text);
    assert!(card.fully_parsed(), "{:?}", card.abilities);
    let ast = json!(card.abilities[0][0].ast[0]);
    assert_eq!(ast["effect"][0]["op"], "VOTE");
    assert_eq!(ast["effect"][1]["then"][0]["op"], "GAIN_LIFE");
    assert_eq!(ast["effect"][1]["else"][0]["op"], "DRAW");
    let invalid = parse(&text.replace("you draw three cards", "unknown outcome"));
    assert!(!invalid.fully_parsed());
    assert!(!invalid.abilities[0][0].residue.is_empty());
    let mismatch = parse("Draw three cards.");
    assert!(!mismatch.keywords.unsupported.is_empty());
}

/// REQ-ING-006, REQ-ING-009. Combat descriptions constrain the destination
/// independently of the attacker's other attributes.
#[test]
fn req_ing_009_attack_recipients_qualify_targets_groups_and_counts() {
    let direct = snapshot("Destroy target creature without flying that's attacking you.");
    let selector = &direct["targets"][0]["selector"];
    assert!(selector.to_string().contains("ATTACKING_PLAYER"));
    assert!(!selector.to_string().contains("ATTACKING_LUMINARY"));
    assert!(selector.to_string().contains("FLYING"));
    let both = snapshot("Exile target creature attacking you or a luminary you control.");
    let either = &both["targets"][0]["selector"]["conditions"][1];
    assert_eq!(
        either,
        &json!({"op":"OR","conditions":[
            {"pred":"ATTACKING_PLAYER","player":{"ref":"CONTROLLER"}},
            {"pred":"ATTACKING_LUMINARY","player":{"ref":"CONTROLLER"}}
        ]})
    );
    let grant = snapshot("Creatures attacking your opponents have reach.");
    assert!(
        grant["effects"][0]["affected"]
            .to_string()
            .contains("EACH_OPPONENT")
    );
    let counted = snapshot("You gain 3 life for each creature attacking you.");
    assert!(counted.to_string().contains("ATTACKING_PLAYER"));
    reject(&[
        "Destroy target creature attacking you or another player.",
        "Exile target creature attacking that player.",
        "Creatures attacking your opponents or you have reach.",
    ]);
}

#[test]
fn req_ing_009_attack_recipients_bind_the_defender_only_in_context() {
    let trigger = snapshot(
        "Whenever you attack a player, target creature that's attacking that player gains reach until end of turn.",
    );
    assert_eq!(
        trigger["trigger"]["event"]["bind"]["defender"],
        "$eventPlayer"
    );
    let subject = &trigger["targets"][0]["selector"];
    assert!(subject.to_string().contains("ATTACKING_PLAYER"));
    assert!(subject.to_string().contains("$eventPlayer"));
}

/// REQ-ING-006. Alternatives are mutually exclusive but additive clauses
/// retain their own live guard and leave the original bonus in place.
#[test]
fn req_ing_006_static_attachment_bonus_clauses_are_atomic() {
    for text in [
        "Equipped creature gets +1/+2. If it's a Wizard, it gets +2/+4 instead.",
        "Enchanted creature gets -1/-2. It gets -2/-4 instead as long as you've completed a dungeon.",
    ] {
        let card = parse(text);
        assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
        let arms = json!(card.abilities[0][0].ast);
        assert_eq!(arms.as_array().unwrap().len(), 2);
        assert_eq!(arms[0]["condition"]["op"], "NOT");
        assert_eq!(arms[0]["condition"]["condition"], arms[1]["condition"]);
        assert_ne!(arms[0]["abilityId"], arms[1]["abilityId"]);
        assert_eq!(
            arms[0]["effects"][0]["affected"],
            arms[1]["effects"][0]["affected"]
        );
    }
    let card = parse(
        "Equipped creature gets +1/+2. As long as it's blue, it gets an additional +4/+0. As long as it's legendary, it has menace.",
    );
    assert!(card.fully_parsed(), "{:?}", card.abilities);
    let arms = json!(card.abilities[0][0].ast);
    assert_eq!(arms.as_array().unwrap().len(), 3);
    assert!(arms[0].get("condition").is_none());
    assert!(arms[1]["condition"].to_string().contains("HAS_COLOR"));
    assert!(arms[2]["condition"].to_string().contains("HAS_SUPERTYPE"));
    reject(&[
        "Equipped creature gets +1/+1 and has flying. If it's a Wizard, it gets +3/+3 instead.",
        "Enchanted creature gets -1/-1. If it's blue, it gets -4/-4 instead. Draw two cards.",
        "Equipped creature gets +1/+1. If it's blue or chosen backwards, it gets +3/+3 instead.",
    ]);
}

#[test]
fn req_ing_006_attachment_types_and_colors_have_separate_layers() {
    let dual = snapshot(
        "Equipped creature gets +1/+2 and is a blue Wizard Elf in addition to its other colors and types.",
    );
    let modifiers = dual["effects"].as_array().unwrap();
    assert!(modifiers.iter().any(|part| part["layer"] == "4"
        && part["modification"] == json!({"op":"ADD_TYPES","subtypes":["Wizard","Elf"]})));
    assert!(modifiers.iter().any(|part| part["layer"] == "5"
        && part["modification"] == json!({"op":"ADD_COLORS","colors":["U"]})));
    let group = snapshot("Enchanted creature is a Wizard Elf in addition to its other types.");
    assert_eq!(group["effects"][0]["modification"]["op"], "ADD_TYPES");
    assert_eq!(group["effects"].as_array().unwrap().len(), 1);
    reject(&[
        "Equipped creature is a colorless Elf in addition to its other colors and types.",
        "Enchanted creature is a Wizard Definitelyunknown in addition to its other types.",
        "Enchanted creature is a Wizard in addition to its other colors and types.",
    ]);
}

/// REQ-ING-009. A conditional bonus retains the previous target.
#[test]
fn req_ing_009_prior_conditional_bonus_uses_one_announcement() {
    let ast = snapshot(
        "Target creature gains vigilance until end of turn. It also gets +4/+2 until end of turn if you control an artifact.",
    );
    assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
    let branch = &ast["effect"][1];
    assert_eq!(branch["op"], "IF");
    assert_eq!(branch["cond"]["pred"], "CONTROLS");
    assert_eq!(
        branch["then"][0]["effects"][0]["affected"],
        json!({"ref":"TARGET","slot":0})
    );
    let prior = snapshot(
        "Up to three target creatures each get +1/+3 until end of turn. Those creatures also gain haste until end of turn.",
    );
    assert_eq!(prior["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        prior["effect"][1]["effects"][0]["affected"],
        json!({"ref":"TARGET","slot":0})
    );
    let group = snapshot(
        "Creatures you control get +1/+3 until end of turn. Green creatures you control also gain vigilance until end of turn.",
    );
    assert_ne!(
        group["effect"][0]["effects"][0]["affected"],
        group["effect"][1]["effects"][0]["affected"]
    );
    let source = snapshot(
        "Synthetic Probe gets +1/+3 until end of turn. Synthetic Probe also gains trample until end of turn.",
    );
    assert_eq!(source["effect"][1]["effects"][0]["affected"]["ref"], "SELF");
    reject(&[
        "Those creatures also gain vigilance until end of turn.",
        "It also gets +4/+2 until end of turn.",
        "Target creature also gets +4/+2 until end of turn.",
    ]);
}

#[test]
fn req_ing_006_characteristics_match_cost_symbols_and_signed_life() {
    let mut input = record("");
    input.faces[0].power = Some("*".to_owned());
    input.faces[0].toughness = Some("*".to_owned());
    for (clause, evidence) in [
        (
            "the number of red mana symbols in the mana costs of cards in your graveyard",
            "GRAVEYARD",
        ),
        (
            "the number of blue mana symbols in the mana costs of permanents you control",
            "MANA_SYMBOLS",
        ),
        (
            "the number of green mana symbols in the mana costs of cards in your graveyard",
            "OWNED_BY",
        ),
        (
            "your life total minus the life total of an opponent with the most life",
            "opponent.highestLife",
        ),
        (
            "half the highest life total among your opponents, rounded up",
            "DIV_CEIL",
        ),
        ("7 minus the highest life total among players", "SUB"),
        (
            "the number of cards you've drawn this turn",
            "CARDS_DRAWN_THIS_TURN",
        ),
    ] {
        input.faces[0].rules_text = Some(format!(
            "Synthetic Probe's power and toughness are each equal to {clause}."
        ));
        let card = Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&input);
        assert!(card.fully_parsed(), "{clause}: {:?}", card.abilities);
        let a = json!(&card.abilities[0][0].ast[0]);
        let m = &a["effects"][0]["modification"];
        assert_eq!(m["power"], m["toughness"]);
        assert!(m["power"].to_string().contains(evidence), "{m}");
    }
    input.faces[0].rules_text=Some("Synthetic Probe's power and toughness are each equal to the number of colorless mana symbols in the mana costs of cards in your graveyard.".into());
    let bad = Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&input);
    assert!(!bad.fully_parsed());
}

/// REQ-ING-009. A restriction and the quantity it prices must agree.
#[test]
fn req_ing_009_declaring_taxes_retain_recipient_unit_and_duration() {
    let attack = snapshot(
        "Nonred creatures can't attack you unless their controller pays {3} for each creature they control that's attacking you.",
    );
    let rule = &attack["effects"][0];
    assert_eq!(rule["attackTarget"]["ref"], "CONTROLLER");
    assert!(rule["attackers"].to_string().contains("HAS_COLOR"));
    assert_eq!(rule["cost"][0]["mana"], "{3}");
    let block = snapshot(
        "Nonwhite creatures can't block creatures you control unless their controller pays 2 life for each blocking creature they control.",
    );
    let rule = &block["effects"][0];
    assert_eq!(rule["kind"], "BLOCK_COST");
    assert_eq!(rule["per"], "EACH_BLOCKER");
    assert_eq!(rule["cost"][0]["amount"]["LITERAL"], 2);
    assert!(rule["attackers"].to_string().contains("CONTROLLED_BY"));
    assert!(rule["blockers"].to_string().contains("HAS_COLOR"));
    let dynamic = snapshot(
        "Creatures can't attack you unless their controller pays {X} for each creature they control that's attacking you, where X is the number of basic land types among lands you control.",
    );
    assert_eq!(
        dynamic["effects"][0]["genericAmount"]["MEMORY"],
        "controller.basicLandTypes"
    );
    let timed = snapshot(
        "Until your next turn, creatures can't attack you or luminaries you control unless their controller pays 3 life for each of those creatures.",
    );
    assert_eq!(
        timed["effect"][0]["duration"]["kind"],
        "UNTIL_YOUR_NEXT_TURN"
    );
    assert_eq!(
        timed["effect"][0]["effects"][0]["includeControlledLuminaries"],
        true
    );
    let variable = snapshot(
        "{X}{G}: This turn, creatures can't block unless their controller pays {X} for each blocking creature they control.",
    );
    assert_eq!(variable["effect"][0]["effects"][0]["genericAmount"], "X");
    reject(&[
        "Creatures can't attack you unless their controller pays {2} for each blocking creature they control.",
        "Creatures can't block unless their controller pays {X} for each blocking creature they control.",
        "Creatures can't attack you unless their controller pays {1} for each of those creatures, where X is the number of lands you control.",
    ]);
}

/// REQ-ING-009. CR 110.1, 112.1. One slot with a choice of zones.
#[test]
fn req_ing_009_mixed_spell_and_permanent_targets() {
    let zones = json!(["BATTLEFIELD", "STACK"]);
    for line in [
        "Target spell or permanent becomes green.",
        "{2}: Target spell or permanent becomes blue until end of turn.",
        "Target spell or permanent becomes the color of your choice until end of turn.",
        "Return target spell or permanent to its owner's hand.",
        "Return target spell or permanent with mana value 3 or greater to its owner's hand.",
    ] {
        let a = snapshot(line);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let slot = &a["targets"][0];
        assert_eq!(slot["selector"]["zones"], zones);
        assert_eq!(slot["max"], 1);
        if line.contains("mana value") {
            assert!(slot.to_string().contains("MANA_VALUE"));
        }
    }
    let typed = snapshot("Return target spell or creature to its owner's hand.");
    let branch = &typed["targets"][0]["selector"];
    assert_eq!(branch["op"], "OR");
    assert_eq!(branch["conditions"][0]["condition"]["pred"], "IS_PERMANENT");
    assert_eq!(branch["conditions"][1]["pred"], "IS_CREATURE");
    let one = snapshot("{1}: Target spell becomes colorless.");
    assert_eq!(one["targets"][0]["selector"]["zones"], json!(["STACK"]));
    reject(&[
        "Target spell or permanent becomes violet.",
        "Target spell or permanent becomes white until next combat and changes shape.",
    ]);
}

/// REQ-ING-009. CR 701.6. A single target, next cast and all casts
/// in one turn are independently scoped.
#[test]
fn req_ing_009_counter_guards_bind_timing_and_spell_scope() {
    let single = snapshot("{1}: Target spell can't be countered.");
    assert_eq!(single["targets"][0]["selector"]["zones"], json!(["STACK"]));
    let bound = &single["effect"][0]["effects"][0];
    assert_eq!(bound["objects"], json!({"ref":"TARGET","slot":0}));
    assert_eq!(bound["action"], "COUNTER");
    for (t, key) in [
        (
            "The next artifact spell you cast this turn can't be countered.",
            "nextCast",
        ),
        (
            "The next instant or sorcery spell you cast this turn can't be countered.",
            "nextCast",
        ),
        (
            "Creature spells you cast this turn can't be countered.",
            "castThisTurn",
        ),
    ] {
        let card = snapshot(t);
        let rule = &card["effect"][0];
        assert_eq!(rule["duration"]["kind"], "UNTIL_END_OF_TURN");
        assert_eq!(rule["effects"][0][key], true);
        assert_eq!(rule["effects"][0]["players"]["ref"], "CONTROLLER");
    }
    let optional =
        snapshot("The next spell you cast this turn can't be countered unless you pay {3}.");
    assert_eq!(optional["effect"][0]["op"], "UNLESS");
    assert_eq!(
        optional["effect"][0]["body"][0]["effects"][0]["nextCast"],
        true
    );
    reject(&[
        "Target spell can't be countered by lands.",
        "The next spell you cast this turn can't be countered unless you pay {QW}.",
    ]);
}

/// REQ-ING-009. CR 608.2h. The preceding unambiguous spell can
/// supply information to later instructions even after being countered.
#[test]
fn req_ing_009_spell_value_reads_only_the_previous_spell() {
    for text in [
        "Counter target creature spell. Draw cards equal to that spell's mana value.",
        "Counter target spell. You gain life equal to that spell's mana value.",
        "Change the target of target spell with a single target. You lose life equal to that spell's mana value.",
        "Counter target artifact spell. Its controller loses life equal to the spell's mana value.",
    ] {
        let card = snapshot(text);
        assert_eq!(card["targets"].as_array().unwrap().len(), 1);
        assert_eq!(
            card["effect"][1][if text.contains("Draw") {
                "count"
            } else {
                "amount"
            }]["ATTR"],
            json!({"ref":"TARGET","slot":0,"attr":"MANA_VALUE"}),
            "{card}"
        );
    }
    let guarded = snapshot(
        "Counter target creature spell. If that spell's mana value was 5 or less, you gain 2 life.",
    );
    assert_eq!(guarded["effect"][1]["op"], "IF");
    assert!(guarded["effect"][1].to_string().contains("MANA_VALUE"));
    reject(&[
        "Counter target activated ability. You gain life equal to that spell's mana value.",
        "Destroy target artifact. Draw cards equal to that spell's mana value.",
        "You gain life equal to that spell's mana value.",
    ]);
}

/// REQ-ING-009. CR 101.4, 608.2d, 609.3.
#[test]
fn req_ing_009_group_selection_keeps_decisions_before_effects() {
    for (text, action, count) in [
        (
            "Each player chooses a creature they control. Destroy the rest.",
            "DESTROY",
            1,
        ),
        (
            "Each player chooses five permanents they control, then sacrifices the rest.",
            "SACRIFICE",
            5,
        ),
        (
            "Each opponent chooses two cards in their graveyard and exiles the rest.",
            "MOVE",
            2,
        ),
        (
            "Each opponent chooses a creature card in their graveyard. Put those cards onto the battlefield under your control.",
            "MOVE",
            1,
        ),
        (
            "Each opponent chooses a creature they control. You gain control of those creatures.",
            "GAIN_CONTROL",
            1,
        ),
        (
            "Starting with you, each player chooses an artifact, a creature, and a land from among the permanents they control, then sacrifices the rest.",
            "SACRIFICE",
            1,
        ),
        (
            "Each player chooses from among the permanents they control a land and an artifact, then sacrifices the rest.",
            "SACRIFICE",
            1,
        ),
    ] {
        let ast = snapshot(text);
        let step = &ast["effect"][0];
        assert_eq!(step["op"], "CHOOSE_FROM", "{text}");
        assert_eq!(step["choice"]["max"]["LITERAL"], count);
        assert_eq!(step["body"][0]["op"], action);
        let candidates = &step["choice"]["candidates"]["SELECTOR"];
        assert_eq!(
            candidates["conditions"][1]["player"]["var"],
            step["eachChooser"]
        );
        assert_eq!(
            step.get("alsoChoose").is_some(),
            text.contains("from among")
        );
        assert_eq!(
            step.get("startWithController").is_some(),
            text.starts_with("Starting")
        );
        if text.contains("opponent") {
            assert_eq!(step["choice"]["chooser"]["ref"], "EACH_OPPONENT");
        }
        if text.contains("graveyard") {
            assert_eq!(candidates["conditions"][1]["pred"], "OWNED_BY");
        }
    }
    reject(&[
        "Each player chooses a card in their graveyard. Destroy the rest.",
        "Each player chooses a creature they control and exiles the rest.",
        "Each player chooses a creature they control, then sacrifices half the rest.",
    ]);
}

/// REQ-ING-009. CR 608.2h and 701.21a. The player who sacrifices
/// chooses, and either that player or the spell controller benefits.
#[test]
fn req_ing_009_sacrifice_value_uses_the_actual_departure() {
    for (line, op, actor) in [
        (
            "Target opponent sacrifices a creature of their choice, then gains life equal to that creature's power.",
            "GAIN_LIFE",
            "TARGET",
        ),
        (
            "Target player sacrifices an artifact of their choice. You draw cards equal to that artifact's mana value.",
            "DRAW",
            "CONTROLLER",
        ),
        (
            "Sacrifice another creature. You lose life equal to the sacrificed creature's toughness.",
            "LOSE_LIFE",
            "CONTROLLER",
        ),
        (
            "Sacrifice a creature. Gain X life and draw X cards, where X is that creature's power.",
            "GAIN_LIFE",
            "CONTROLLER",
        ),
    ] {
        let card = snapshot(line);
        let linked = &card["effect"][0];
        assert_eq!(linked["op"], "FOLLOW_MOVE");
        assert_eq!(linked["body"][0]["op"], "SACRIFICE");
        let effect = &linked["body"][1];
        assert_eq!(effect["op"], op);
        assert_eq!(effect["player"]["ref"], actor);
        assert_eq!(
            effect[if op == "DRAW" { "count" } else { "amount" }]["ATTR"]["var"],
            linked["previousBind"]
        );
    }
    let separate = snapshot(
        "When a creature enters, sacrifice Synthetic Probe and create X 1/1 white Bird creature tokens, where X is that creature's mana value.",
    );
    assert_eq!(separate["effect"][0]["selector"]["ref"], "SELF");
    assert_eq!(separate["effect"][1]["op"], "CREATE_TOKEN");
    assert_eq!(separate["effect"][1]["count"]["ATTR"]["attr"], "MANA_VALUE");
    assert_eq!(
        separate["effect"][1]["count"]["ATTR"]["var"],
        separate["trigger"]["event"]["bind"]["object"]
    );
    reject(&[
        "Sacrifice two creatures. You gain life equal to that creature's power.",
        "Sacrifice a land. You draw cards equal to that creature's toughness.",
    ]);
}

/// REQ-ING-009. A paid object is a distinct antecedent from a
/// sacrifice instruction or an ambiguous set of payments.
#[test]
fn req_ing_009_sacrifice_value_distinguishes_a_paid_object() {
    for line in [
        "{2}, Sacrifice another creature: Draw X cards, where X is that creature's power.",
        "You may sacrifice an artifact creature. If you do, draw cards equal to that creature's power.",
    ] {
        let card = snapshot(line);
        assert!(
            card["effect"]
                .to_string()
                .contains("cost.object.sacrificed.power"),
            "{card}"
        );
    }
    reject(&[
        "Sacrifice two creatures: Draw cards equal to that creature's power.",
        "Sacrifice a land: You gain life equal to that creature's toughness.",
        "Sacrifice a creature, sacrifice a creature: Draw cards equal to that creature's power.",
    ]);
}

/// REQ-ING-009. CR 107.3i. A shared value is fixed once and the
/// second verb inherits the first player only when grammatically linked.
#[test]
fn req_ing_009_shared_x_has_one_definition_and_two_consumers() {
    for line in [
        "You gain X life and draw X cards, where X is your life total.",
        "Target opponent draws X cards and loses X life, where X is the number of cards in their graveyard.",
        "When Synthetic Probe dies, each opponent loses X life and you gain X life, where X is its power.",
        "{1}, Sacrifice a creature: You gain X life and draw X cards, where X is the sacrificed creature's power.",
    ] {
        let card = snapshot(line);
        let step = &card["effect"][0];
        assert_eq!(step["op"], "REPEAT");
        assert!(step["withX"].is_object(), "{card}");
        assert_eq!(step["times"]["LITERAL"], 1);
        assert_eq!(step["body"].as_array().unwrap().len(), 2);
        if line.starts_with("Target") {
            assert_eq!(step["body"][1]["player"]["slot"], 0);
            assert_eq!(card["targets"].as_array().unwrap().len(), 1);
        }
        if line.starts_with("When") {
            assert_eq!(step["body"][1]["player"]["ref"], "CONTROLLER");
            assert_eq!(step["withX"]["ATTR"]["attr"], "POWER");
        }
    }
    reject(&["You gain X life and draw X cards, where X is unknown."]);
}

/// REQ-ING-009. CR 107.1a, 120.2b. Fractions retain both the
/// rounding direction and denominator at the original action.
#[test]
fn req_ing_009_rounded_amounts_and_shared_damage() {
    let activated = snapshot("Pay half your life, rounded up: Draw three cards.");
    let fee = &activated["cost"][0]["amount"]["MATH"];
    assert_eq!(fee["op"], "DIV_CEIL");
    assert_eq!(fee["lhs"]["PLAYER_ATTR"]["attr"], "LIFE");
    reject(&["Pay half your life: You gain 3 life."]);
    for (text, key, op, n) in [
        (
            "Target player loses a third of their life, rounded up.",
            "amount",
            "DIV_CEIL",
            3,
        ),
        (
            "Target opponent mills a quarter of their library, rounded down.",
            "count",
            "DIV_FLOOR",
            4,
        ),
        (
            "Create half X Treasure tokens, rounded up.",
            "count",
            "DIV_CEIL",
            2,
        ),
        (
            "You get half X rad counters, rounded down.",
            "count",
            "DIV_FLOOR",
            2,
        ),
        (
            "Draw cards equal to half the number of artifacts you control, rounded down.",
            "count",
            "DIV_FLOOR",
            2,
        ),
    ] {
        let a = snapshot(text);
        let math = &a["effect"][0][key]["MATH"];
        assert_eq!(math["op"], op, "{a}");
        assert_eq!(math["rhs"]["LITERAL"], n);
    }
    let damage = snapshot(
        "Synthetic Probe deals half X damage, rounded down, to target opponent and half X damage, rounded up, to you.",
    );
    assert_eq!(damage["effect"][0]["op"], "DEAL_DAMAGE_GROUP");
    for (i, op) in ["DIV_FLOOR", "DIV_CEIL"].into_iter().enumerate() {
        assert_eq!(damage["effect"][0]["body"][i]["amount"]["MATH"]["op"], op);
    }
    reject(&[
        "You get half X energy counters.",
        "Create half X Food tokens.",
        "Target player loses a third of their life.",
    ]);
}

fn written(ast: Value, native: &[&str]) -> ParsedAbility {
    ParsedAbility {
        ast: serde_json::from_value(ast).unwrap(),
        required_native: native.iter().map(|n| (*n).to_owned()).collect(),
        mode_costs: std::collections::BTreeMap::new(),
        confidence: 100,
        residue: String::new(),
    }
}

/// REQ-ING-005. CR 607.2d. A land type can be set to the second of two chosen types.
#[test]
fn req_ing_005_the_second_chosen_type_sets_a_land_type() {
    let enters = json!([{"kind":"REPLACEMENT","abilityId":"test.choice",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"CHOOSE","store":"chosenType","choice":{
            "chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE","min":{"LITERAL":2},
            "max":{"LITERAL":2},"candidates":{"ENUM":["Island","Swamp","Forest"]}}}]}]);
    let sets = json!([{"kind":"STATIC","abilityId":"test.type","effects":[{"type":"CHAR",
        "layer":"4","affected":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE",
            "value":{"textToken":"chosenType"}},
        "modification":{"op":"SET_TYPES","chosenLandType":"chosenType2"}}]}]);
    let mut lines = [written(enters, &[]), written(sets, &[])];
    let before = lines.clone();
    assert!(
        !lines
            .iter()
            .any(|l| super::chosen::names_land_choice(&l.ast))
    );
    assert!(super::chosen::link(&mut lines).is_empty());
    assert_eq!(lines, before);
    // Without a line that makes the choice.
    assert_eq!(super::chosen::link(&mut lines[1..]), [0]);
    // CR 601.2b. A rule for the spell can have the type chosen as well.
    let cast = json!([{"kind":"STATIC","abilityId":"test.cast","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"ZONE_RULE","action":"CHOOSE_AT_CAST","choose":"CREATURE_TYPE"}]}]);
    let counts = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE",
        "value":{"textToken":"chosenType"}}});
    let size = json!([{"kind":"STATIC","abilityId":"test.size","effects":[{"type":"CHAR",
        "layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
        "modification":{"op":"SET_BASE_PT","power":counts,"toughness":counts}}]}]);
    let mut lines = [written(cast, &[]), written(size.clone(), &[])];
    assert!(super::chosen::link(&mut lines).is_empty());
    // CR 607.2d. So can one instruction, but not two of them.
    let keeps = json!([{"kind":"TRIGGERED","abilityId":"test.keep","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[{"op":"NATIVE_EFFECT","id":"native.choice.store","version":1,"params":{
            "store":"chosenType","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE",
                "hidden":true,"max":{"LITERAL":1},"candidates":{"ENUM":["Human","Goblin"]}}}}]}]);
    let store = || written(keeps.clone(), &["native.choice.store"]);
    let mut lines = [store(), written(size.clone(), &[])];
    assert!(super::chosen::link(&mut lines).is_empty());
    let mut lines = [store(), store(), written(size, &[])];
    assert_eq!(super::chosen::link(&mut lines), [2]);
}

/// REQ-ING-010. CR 107.3a. A line can have a mana ability and the least X of that ability.
#[test]
fn req_ing_010_mana_ability_with_its_least_x() {
    let line = |about: &str, action: &str| {
        written(
            json!([{"kind":"ACTIVATED","abilityId":"test.mana","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                    "params":{"mana":"{C}","player":{"ref":"CONTROLLER"},"amount":1}}]},
            {"kind":"STATIC","abilityId":"test.least","effects":[{"type":"RULE",
                "kind":"PROHIBITION","action":action,"objects":{"ref":"SELF"},
                "ability":about,"xMin":1}]}]),
            &["native.mana.add"],
        )
    };
    assert!(line("test.mana", "ACTIVATE").supports_native());
    assert!(!line("test.other", "ACTIVATE").supports_native());
    assert!(!line("test.mana", "CAST").supports_native());
}

/// REQ-ING-010. CR 706.3. A written "Visit" ability is made for each lit number of the card.
#[test]
fn req_ing_010_a_written_visit_has_the_lights_of_its_card() {
    let visit = json!({"kind":"TRIGGERED","abilityId":"f0a0.visit","trigger":{"mode":"EVENT",
        "event":{"kind":"ROLLED_DIE","subject":{"ref":"SELF"}}},"effect":[]});
    let by = |lights: Option<&[u8]>| super::trigger::visits_by_light(vec![visit.clone()], lights);
    let made = by(Some(&[2, 6])).unwrap();
    let numbers: Vec<_> = made
        .iter()
        .map(|node| &node["trigger"]["event"]["filters"]["variant"])
        .collect();
    assert_eq!(numbers, ["VISIT_2", "VISIT_6"]);
    assert_ne!(made[0]["abilityId"], made[1]["abilityId"]);
    assert!(by(None).is_none());
    assert!(by(Some(&[])).is_none());
    assert!(by(Some(&[7])).is_none());
}

/// REQ-ING-006. CR 115.7d, 608.2c, 608.2d: a later part of a sentence keeps its effect.
#[test]
fn req_ing_006_trailing_parts_of_a_sentence_are_kept() {
    let taken =
        snapshot("Gain control of target noncreature spell. You may choose new targets for it.");
    assert_eq!(taken["effect"][0]["id"], "native.spell.gain_control");
    assert_eq!(taken["effect"][0]["params"]["newTargets"], true);
    assert_eq!(taken["targets"][0]["selector"]["zones"], json!(["STACK"]));
    reject(&[
        "Gain control of target spell until end of turn.",
        "Gain control of target creature. You may choose new targets for it.",
    ]);

    let connive = snapshot(
        "{T}: Target creature you control connives X, where X is the number of artifacts you control.",
    );
    assert_eq!(connive["effect"][0]["op"], "CONNIVE");
    assert!(
        connive["effect"][0]["n"].get("LITERAL").is_none(),
        "{connive}"
    );
    assert_eq!(
        snapshot("Target creature connives 2.")["effect"][0]["n"],
        json!({"LITERAL":2})
    );

    let both = snapshot(
        "Exile all creature cards from all graveyards. For each card exiled this way, each opponent loses 1 life and you gain 1 life.",
    );
    let repeat = both["effect"].as_array().unwrap().last().unwrap();
    assert_eq!(repeat["op"], "REPEAT", "{both}");
    assert_eq!(repeat["body"].as_array().unwrap().len(), 3);
    for (step, op) in [(1, "LOSE_LIFE"), (2, "GAIN_LIFE")] {
        assert_eq!(repeat["body"][step]["op"], op);
        assert!(
            repeat["body"][step]["amount"].get("LITERAL").is_none(),
            "{both}"
        );
    }

    // CR 608.2d. One choice as the ability resolves; nothing is chosen on activation.
    let guard = snapshot(
        "{T}: Another target creature you control gains protection from colorless or from the color of your choice until end of turn.",
    );
    assert!(guard.get("modes").is_none());
    let modes = &guard["effect"][0]["body"][0]["modes"];
    let ids: Vec<_> = modes
        .as_array()
        .unwrap()
        .iter()
        .map(|mode| mode["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["colorless", "white", "blue", "black", "red", "green"]);
}
