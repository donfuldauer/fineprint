// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::Readings;
use crate::grammar::Grammar;
use crate::import::normalize::{NormalizedCardRecord, normalize_card};
use crate::status::{Build, Overrides, build};
use crate::tokenize::TokenizerConfig;
use fineprint_base::hash::sha256;
use fineprint_dsl::card::{Origin, SupportStatus};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ID: &str = "00000000-0000-0000-0000-000000000390";
const FIRST: &str = "Flying";
const ODD: &str =
    "When this creature enters, let there be one card more in your hand from your library.";
const PLAIN: &str = "When this creature enters, draw a card.";

fn record(text: &str) -> NormalizedCardRecord {
    normalize_card(
        &json!({"oracle_id":ID,"name":"Synthetic Reader","set":"demo","layout":"normal",
        "type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2",
        "oracle_text":text,"legalities":{}}),
    )
    .unwrap()
}

fn line(ability: usize, text: &str, reading: (&str, Value)) -> Value {
    json!({"sourceId":ID,"face":0,"ability":ability,
        "textHash":sha256(text.as_bytes()).to_hex(),(reading.0):reading.1})
}

fn readings(lines: &[Value]) -> Result<Readings, String> {
    Readings::from_json(json!({"version":1,"lines":lines}).to_string().as_bytes())
}

fn built(text: &str, lines: &[Value]) -> Build {
    let config = TokenizerConfig::default();
    let mut grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    grammar.set_readings(readings(lines).unwrap());
    build(
        &[record(text)],
        &grammar,
        &Overrides::default(),
        &BTreeMap::new(),
    )
    .unwrap()
}

/// REQ-ING-007. A written reading makes the line work like the same instruction in known words,
/// keeps the printed text and its place, and stays the toolchain's own output.
#[test]
fn a_reading_stands_for_its_line() {
    let text = format!("{FIRST}\n{ODD}");
    let unread = built(&text, &[]);
    assert_eq!(
        unread.definitions[ID].support_status,
        SupportStatus::Partial
    );

    let plain = built(&format!("{FIRST}\n{PLAIN}"), &[]);
    let wanted = &plain.definitions[ID].faces[0].abilities;
    let read = built(&text, &[line(1, ODD, ("words", json!(PLAIN)))]);
    let d = &read.definitions[ID];
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    assert_eq!(d.source.origin, Origin::Parser);
    assert_eq!(d.known_gaps, None);
    assert_eq!(d.faces[0].text, unread.definitions[ID].faces[0].text);
    assert_eq!(&d.faces[0].abilities, wanted);

    let mut node = serde_json::to_value(&wanted[1]).unwrap();
    node["abilityId"] = json!("@");
    node.as_object_mut().unwrap().remove("textSpan");
    let typed = built(&text, &[line(1, ODD, ("abilities", json!([node])))]);
    assert_eq!(&typed.definitions[ID].faces[0].abilities, wanted);
}

/// REQ-ING-007, REQ-ING-012. A reading counts for one line of one card and one wording, and the
/// grammar goes first.
#[test]
fn a_reading_for_another_text_is_ignored() {
    let text = format!("{FIRST}\n{ODD}");
    let words = ("words", json!(PLAIN));
    for wrong in [
        line(0, ODD, words.clone()),
        line(1, PLAIN, words.clone()),
        line(1, ODD, ("words", json!("Let this stay unread."))),
        line(1, ODD, ("words", json!("Flying\nDraw a card."))),
        line(1, ODD, ("abilities", json!([{"kind":"NOTHING"}]))),
    ] {
        let b = built(&text, &[wrong]);
        assert_eq!(b.definitions[ID].support_status, SupportStatus::Partial);
    }
    let known = format!("{FIRST}\n{PLAIN}");
    let other = (
        "words",
        json!("When this creature enters, you gain 3 life."),
    );
    assert_eq!(
        built(&known, &[line(1, PLAIN, other)]).definitions[ID],
        built(&known, &[]).definitions[ID]
    );
}

/// REQ-ING-007. Malformed files are refused as a whole.
#[test]
fn readings_are_checked() {
    let good = line(1, ODD, ("words", json!(PLAIN)));
    assert_eq!(readings(std::slice::from_ref(&good)).unwrap().len(), 1);
    assert!(readings(&[good.clone(), good.clone()]).is_err());
    let mut both = good.clone();
    both["abilities"] = json!([{}]);
    let mut extra = good.clone();
    extra["note"] = json!("x");
    let mut none = good;
    none.as_object_mut().unwrap().remove("words");
    for bad in [both, extra, none, json!(1)] {
        assert!(readings(&[bad]).is_err());
    }
    for bad in ["", "[]", "{\"version\":2,\"lines\":[]}", "{\"version\":1}"] {
        assert!(Readings::from_json(bad.as_bytes()).is_err());
    }
}

/// REQ-ING-007. A word that the card data lists as a keyword is no gap when it stands in a line with
/// a reading, and stays one everywhere else.
#[test]
fn a_reading_covers_the_keywords_of_its_line() {
    let odd = "Brightword! Let there be one card more in your hand from your library.";
    let config = TokenizerConfig::default();
    let status = |text: &str, lines: &[Value], names: &[&str]| {
        let mut grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        grammar.set_readings(readings(lines).unwrap());
        let mut card = record(text);
        card.keywords = names.iter().map(|&n| n.to_owned()).collect();
        let b = build(&[card], &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
        b.definitions[ID].support_status
    };
    let text = format!("{FIRST}\n{odd}");
    let read = [line(1, odd, ("words", json!(PLAIN)))];
    let word = ["Flying", "Brightword"];
    assert_eq!(status(&text, &[], &word), SupportStatus::Unsupported);
    assert_eq!(status(&text, &read, &word), SupportStatus::AutoParsed);
    let more = ["Flying", "Brightword", "Otherword"];
    assert_eq!(status(&text, &read, &more), SupportStatus::Unsupported);
    let twice = format!("{text}\nBrightword");
    assert_eq!(status(&twice, &read, &word), SupportStatus::Partial);
}

/// REQ-ING-007. A reading can stand for a line with the lines after it, and the lines that follow
/// keep the numbers of the printed ones.
#[test]
fn a_reading_covers_the_lines_after_it() {
    let more = "Then count it.";
    let text = format!("{ODD}\n{more}\n{ODD}");
    let words = ("words", json!(PLAIN));
    let mut both = line(0, &format!("{ODD}\n{more}"), words.clone());
    both["covers"] = json!(1);
    let last = line(2, ODD, words);
    let status = |lines: &[Value]| {
        let d = built(&text, lines).definitions[ID].clone();
        (d.support_status, d.faces[0].abilities.len())
    };
    assert_eq!(
        status(&[both.clone(), last.clone()]),
        (SupportStatus::AutoParsed, 2)
    );
    assert_eq!(
        status(std::slice::from_ref(&last)).0,
        SupportStatus::Partial
    );
    let mut wrong = both.clone();
    wrong["textHash"] = last["textHash"].clone();
    assert_eq!(status(&[wrong, last]).0, SupportStatus::Partial);
    for bad in [json!(0), json!(-1), json!("1"), json!(1000)] {
        both["covers"] = bad;
        assert!(readings(std::slice::from_ref(&both)).is_err());
    }
}

/// REQ-ING-007. CR 207.2a. A reading without abilities stands for reminder text that is broken over
/// two lines, and for nothing else.
#[test]
fn a_reading_leaves_out_broken_reminder_text() {
    let (one, two) = ("(This is a hint and goes", "on here. It has no rules.)");
    let text = format!("{one}\n{two}\n{FIRST}");
    let mut hint = line(0, &format!("{one}\n{two}"), ("abilities", json!([])));
    let first = line(0, one, ("abilities", json!([])));
    let status = |text: &str, line: &Value| {
        let d = built(text, std::slice::from_ref(line)).definitions[ID].clone();
        (d.support_status, d.faces[0].abilities.len())
    };
    assert_eq!(status(&text, &first).0, SupportStatus::Partial);
    hint["covers"] = json!(1);
    assert_eq!(status(&text, &hint), (SupportStatus::AutoParsed, 1));
    let rules = line(0, ODD, ("abilities", json!([])));
    assert_eq!(
        status(&format!("{ODD}\n{FIRST}"), &rules).0,
        SupportStatus::Partial
    );
}

/// REQ-ING-007. A reading goes before the grammar only when it says so.
#[test]
fn a_reading_can_replace_a_line_that_the_grammar_reads() {
    let other = json!("When this creature enters, you gain 3 life.");
    let known = format!("{FIRST}\n{PLAIN}");
    let plain = line(1, PLAIN, ("words", other));
    let mut first = plain.clone();
    first["override"] = json!(true);
    let read = |lines: &[Value]| built(&known, lines).definitions[ID].faces[0].clone();
    assert_eq!(read(&[plain]).abilities, read(&[]).abilities);
    assert_ne!(
        read(std::slice::from_ref(&first)).abilities,
        read(&[]).abilities
    );
    for bad in [json!(false), json!("true"), json!(1)] {
        first["override"] = bad;
        assert!(readings(std::slice::from_ref(&first)).is_err());
    }
}

/// REQ-ING-006. CR 100.2a. What a card says about its copies in a deck is a rule without an effect
/// on a game.
#[test]
fn a_card_lifts_its_own_copy_limit() {
    let rule = |text: &str| {
        let d = built(text, &[]).definitions[ID].clone();
        serde_json::to_value(&d.faces[0].abilities).unwrap()[0]["effects"][0].clone()
    };
    let any = rule("A deck can have any number of cards named Synthetic Reader.");
    assert_eq!(any["action"], "DECK_LIMIT");
    assert!(any["max"] == "ANY");
    let some = rule("A deck can have up to seven cards named Synthetic Reader.");
    assert_eq!(some["max"], 7);
}

/// The lines of a card with written readings, as JSON; an unread line is empty.
fn lines_of(text: &str, lines: &[Value]) -> Vec<Value> {
    let config = TokenizerConfig::default();
    let mut grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    grammar.set_readings(readings(lines).unwrap());
    let card = grammar.parse(&record(text));
    let nodes = card.abilities[0].iter().map(|l| &l.ast);
    nodes
        .map(|ast| serde_json::to_value(ast).unwrap())
        .collect()
}

fn shared() -> Value {
    json!({"ref":"LINKED","linkId":"action.linked.exiled.shared"})
}

fn plays_shared(ability: usize, text: &str) -> Value {
    let node = json!({"kind":"TRIGGERED","abilityId":"@","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"CARD_PLAYED","subject":{"ref":"CONTROLLER"},
            "filters":{"exiledWith":"action.linked.exiled.shared"}}},
        "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
    line(ability, text, ("abilities", json!([node])))
}

const EXILES: &str = "When this creature enters, exile target land card from a graveyard.";

/// REQ-ING-007, CR 607.2a. The event filter for cards "exiled with" the source gets the name of the
/// link, and a line that only names the zone exiles nothing.
#[test]
fn an_event_filter_shares_the_exile_link() {
    let zone = "Whenever you cast a spell from exile this way, you gain 1 life.";
    let gain = line(1, zone, ("words", json!("You gain 1 life.")));
    let read = lines_of(
        &format!("{EXILES}\n{zone}\n{ODD}"),
        &[gain, plays_shared(2, ODD)],
    );
    let link = &read[0][0]["linkIds"][0];
    assert!(link.is_string(), "{read:?}");
    assert_eq!(&read[2][0]["linkIds"][0], link);
    let event = &read[2][0]["trigger"]["event"];
    assert_eq!(&event["filters"]["exiledWith"], link, "{event}");
    assert!(read[1][0].get("linkIds").is_none(), "{read:?}");
    // Nothing exiles.
    let alone = lines_of(&format!("{FIRST}\n{ODD}"), &[plays_shared(1, ODD)]);
    assert_eq!(alone[1], json!([]));
}

/// REQ-ING-007, CR 607.2a. A spell that is exiled as it resolves can have the link.
#[test]
fn a_spell_exiled_as_it_resolves_has_the_link() {
    let odd = "Whenever a creature is called, exile it as it fades.";
    let mut node = json!({"kind":"TRIGGERED","abilityId":"@","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":{"pred":"IS_CREATURE"},
            "bind":{"object":"$triggerSubject"}}},
        "effect":[{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
            {"type":"RULE","kind":"ZONE_RULE","action":"EXILE_AS_RESOLVES",
                "objects":{"ref":"BOUND","var":"$triggerSubject"},
                "linkId":"action.linked.exiled.shared"}]}]});
    for declared in [false, true] {
        if declared {
            node["linkIds"] = json!(["action.linked.exiled.shared"]);
        }
        let files = line(0, odd, ("abilities", json!([node])));
        let read = lines_of(&format!("{odd}\n{ODD}"), &[files, plays_shared(1, ODD)]);
        let rule = &read[0][0]["effect"][0]["effects"][0];
        let link = &read[1][0]["trigger"]["event"]["filters"]["exiledWith"];
        assert!(link.is_string(), "{read:?}");
        assert_eq!(&rule["linkId"], link);
        assert_eq!(&read[0][0]["linkIds"], &json!([link]));
        assert_eq!(read[0][0]["linkIds"], read[1][0]["linkIds"]);
    }
}

/// REQ-ING-006, CR 607.2a. Looking at the exiled cards doesn't keep them from being linked.
#[test]
fn cards_exiled_face_down_can_be_looked_at_and_linked() {
    let looks = "When this creature enters, exile the top card of your library face down. You may look at it for as long as it remains exiled.";
    let reader = json!({"kind":"ACTIVATED","abilityId":"@","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"MOVE","objects":shared(),"toZone":"HAND"}]});
    let reader = line(1, ODD, ("abilities", json!([reader])));
    let read = lines_of(&format!("{looks}\n{ODD}"), &[reader]);
    let link = &read[1][0]["effect"][0]["objects"]["linkId"];
    assert!(link.is_string(), "{read:?}");
    assert_eq!(&read[0][0]["linkIds"], &json!([link]));
    let effect = read[0][0]["effect"].as_array().unwrap();
    assert_eq!(effect.last().unwrap()["op"], "LOOK_AT");
    // Nor does damage before the exile.
    let hurts = "{T}: This creature deals 1 damage to you. Exile the top card of your library. You may play that card this turn.";
    let read = lines_of(&format!("{hurts}\n{ODD}"), &[plays_shared(1, ODD)]);
    let link = &read[1][0]["trigger"]["event"]["filters"]["exiledWith"];
    assert!(link.is_string(), "{read:?}");
    assert_eq!(&read[0][0]["linkIds"], &json!([link]));
}

/// REQ-ING-006, CR 607.2a. A card that is made and then exiled is linked, also as the permanent
/// enters. One that is made in exile isn't moved there.
#[test]
fn a_card_made_and_then_exiled_is_linked() {
    let text = "When this creature enters, call a card and exile it.";
    let make = |zone: &str| {
        json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,
            "params":{"kind":"CONJURE","name":"~","zone":zone}})
    };
    let gone =
        |bind: &str| json!({"op":"MOVE","objects":{"ref":"BOUND","var":bind},"toZone":"EXILE"});
    let mut hidden = gone("$d");
    hidden["faceDown"] = json!(true);
    let follow = |bind: &str, body: Value| json!({"op":"FOLLOW_MOVE","bind":bind,"body":body});
    let reader = json!({"kind":"ACTIVATED","abilityId":"@","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"MOVE","objects":shared(),"toZone":"HAND"}]});
    let look = json!({"op":"LOOK_AT","objects":{"ref":"BOUND","var":"$e"},
        "player":{"ref":"CONTROLLER"}});
    let trigger = |steps: Value| {
        json!({"kind":"TRIGGERED","abilityId":"@","functionsIn":["BATTLEFIELD"],
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "effect":steps})
    };
    let plain = follow("$d", json!([make("HAND"), hidden]));
    let inner = follow("$e", json!([gone("$d"), look]));
    let entering = json!({"kind":"REPLACEMENT","abilityId":"@",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"INSTEAD","instructions":[plain.clone()]}]});
    for (node, linked) in [
        (trigger(json!([plain])), true),
        (
            trigger(json!([follow("$d", json!([make("HAND"), inner]))])),
            true,
        ),
        (entering, true),
        (
            trigger(json!([follow("$d", json!([make("EXILE"), gone("$d")]))])),
            false,
        ),
    ] {
        let made = line(0, text, ("abilities", json!([node.clone()])));
        let reads = line(1, ODD, ("abilities", json!([reader])));
        let read = lines_of(&format!("{text}\n{ODD}"), &[made, reads]);
        let link = &read[1][0]["effect"][0]["objects"]["linkId"];
        assert_eq!(link.is_string(), linked, "{node} {read:?}");
        if linked {
            assert_eq!(&read[0][0]["linkIds"], &json!([link]));
        }
    }
}

/// REQ-ING-006, CR 706.3. A row of a result table can name two results.
#[test]
fn a_result_row_names_two_results() {
    let table = |row: &str| {
        let text = format!(
            "{{T}}: Roll a six-sided die.\n{row} \u{2014} Draw a card.\n3 \u{2014} You gain 1 life.\n4-6 \u{2014} You gain 2 life."
        );
        lines_of(&text, &[])
    };
    let read = table("1 or 2");
    assert_eq!(read.len(), 1);
    assert_eq!(read, table("1-2"));
    assert_eq!(read[0][0]["effect"][0]["body"].as_array().unwrap().len(), 3);
    assert_eq!(table("1 or 4"), [json!([])]);
}

/// REQ-ING-006. "It" isn't the target when that can be a player.
#[test]
fn counters_on_it_are_not_those_of_a_player() {
    for target in ["target player", "target opponent", "any target"] {
        let text = format!(
            "When this creature enters, it deals X damage to {target}, where X is the number of charge counters on it."
        );
        let read = lines_of(&text, &[]);
        let amount = &read[0][0]["effect"][0]["amount"]["ATTR"];
        assert_eq!(amount["attr"], json!({"COUNTERS":"charge"}), "{read:?}");
        assert_ne!(amount["ref"], "TARGET", "{read:?}");
    }
}

/// REQ-ING-007. The sums over all sacrificed permanents need no count of one, and what one of them
/// was still does.
#[test]
fn totals_of_a_sacrifice_of_several() {
    let odd = "{T}, Sacrifice two creatures: Gain what the sacrificed creatures had.";
    let read = |key: &str| {
        let node = json!({"kind":"ACTIVATED","abilityId":"@","cost":[{"cost":"TAP_SOURCE"},
            {"cost":"SACRIFICE","count":{"LITERAL":2},
                "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"MEMORY":format!("cost.object.sacrificed.{key}")}}]});
        let node = line(0, odd, ("abilities", json!([node])));
        lines_of(odd, &[node])[0] != json!([])
    };
    for key in ["totalPower", "totalToughness", "totalManaValue", "count"] {
        assert!(read(key), "{key}");
    }
    assert!(!read("power"));
}

/// REQ-ING-007, CR 702.33a. A spell can note what was discarded for its kicker cost.
#[test]
fn a_spell_notes_the_card_discarded_for_its_kicker() {
    let odd = "This creature notes the discarded card.";
    let node = |action: &str| {
        let node = json!({"kind":"STATIC","abilityId":"@","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"ZONE_RULE","action":action,"key":"cast.fact.discarded",
                "value":{"MEMORY":"cost.object.discarded.manaValue"}}]});
        line(1, odd, ("abilities", json!([node])))
    };
    let noted = |first: &str, action: &str| {
        lines_of(&format!("{first}\n{odd}"), &[node(action)])[1] != json!([])
    };
    let kicker = "Kicker\u{2014}{1}, Discard a card.";
    assert!(noted(kicker, "REMEMBER_AT_CAST"));
    assert!(!noted(kicker, "KEEP_COUNTERS"));
    assert!(!noted(FIRST, "REMEMBER_AT_CAST"));
}

/// REQ-ING-008. A reading that no definition can hold sets its own card aside, not the import.
#[test]
fn a_reading_that_cannot_be_stored_sets_its_card_aside() {
    let grant = json!({"kind":"STATIC","abilityId":"@","effects":[{"type":"CHAR","layer":"6",
        "affected":{"ref":"SELF"},"modification":{"op":"ADD_ABILITY","ability":{
            "kind":"ACTIVATED","abilityId":"@.a","cost":[],"effect":[
                {"op":"DESTROY","objects":{"ref":"GRANT_SOURCE"}}]}}}]});
    let set_aside = built(ODD, &[line(0, ODD, ("abilities", json!([grant])))]);
    let d = &set_aside.definitions[ID];
    assert_eq!(d.support_status, SupportStatus::Unsupported);
    assert!(d.faces[0].abilities.is_empty());
    assert!(
        set_aside.issues[ID]
            .iter()
            .any(|i| i.contains("GRANT_SOURCE"))
    );
}
