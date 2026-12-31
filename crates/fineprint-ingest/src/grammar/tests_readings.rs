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
    assert_eq!(any["action"], "DECK_COPIES");
    assert!(any.get("limit").is_none());
    let some = rule("A deck can have up to seven cards named Synthetic Reader.");
    assert_eq!(some["limit"], 7);
}
