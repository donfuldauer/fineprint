// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
fn catalog() -> Value {
    json!({"a":{"name":"Sample A","mtgoId":12},"b":{"name":"Sample B, Test"},"c":{"name":"Front // Back"},"d":{"name":"The Captain’s Hat"},"e":{"name":"Sample A","token":true}})
}
fn read(s: &str) -> Value {
    parse(s, &catalog().to_string()).unwrap()
}

#[test]
fn arena_and_plain_lists() {
    let r = read(
        "\u{feff}About\r\nName Trial\r\n\r\nDeck\n4 Sample A (TST) 6\n1 Sample B, Test\n3 Sample A\n\nSideboard\n2 Front",
    );
    assert_eq!(r["name"], "Trial");
    assert_eq!(
        r["deck"]["main"],
        json!([{"cardDefId":"a","count":7},{"cardDefId":"b","count":1}])
    );
    assert_eq!(r["deck"]["sideboard"][0]["cardDefId"], "c");
    assert!(!r["warnings"].as_array().unwrap().is_empty());
    let r = read("1 Sample A\n\n2 Front // Back");
    assert_eq!(r["deck"]["sideboard"][0]["count"], 2);
}

#[test]
fn public_text_formats() {
    for s in [
        "1x Sample A (TST) 123 *F*",
        "1 Sample A [TST:123]",
        "1 Sample A #group",
        "1 [TST:123] Sample A",
        "1[TST:123] Sample A",
        "Sample A x1",
        "[metadata]\nName=Trial\n[main]\n1 Sample A|TST|1",
        "// Creatures (1)\n1 Sample A",
        "Sample A\nMaybeboard\n1 Side Option",
        "Deck\n1 Sample A\nSB: 1 Front",
        "1 Sample A (TST) 001 *CMDR*",
        "Commander\n1 Sample A\nDeck\n2 Front // Back",
        "1 Sample A\nCompanion\n1 Front\nSideboard\n2 The Captain's Hat",
    ] {
        let r = read(s);
        assert_eq!(
            r["deck"]["main"][0],
            json!({"cardDefId":"a","count":1}),
            "{s}"
        );
    }
    assert_eq!(
        read("1 Sample A *CMDR*")["deck"]["commandZone"],
        json!(["a"])
    );
}
#[test]
fn category_tags_can_have_options_and_company() {
    for tag in [
        "[Commander{top}]",
        "[Creature,Commander{top}]",
        "[Commander]",
    ] {
        let r = read(&format!("1x Sample A (tst) 1 {tag}"));
        assert_eq!(r["deck"]["commandZone"], json!(["a"]), "{tag}");
    }
    for tag in [
        "[Maybeboard{noDeck}{noPrice}]",
        "[Maybeboard{noDeck},Creature]",
    ] {
        let r = read(&format!(
            "1x Sample A (tst) 1 [Creature]\n1x Front (tst) 2 {tag}"
        ));
        let main = json!([{"cardDefId":"a","count":1}]);
        assert_eq!(r["deck"]["main"], main, "{tag}");
    }
    let r = read("Board,Qty,Name\nmain,1,Sample A\nacquire,1,Front");
    assert_eq!(r["deck"]["main"], json!([{"cardDefId":"a","count":1}]));
}
#[test]
fn layout_lines_are_not_cards() {
    let cards = "NAME:Trial\n1 [TST:1] Sample A\nSB: 1 [TST:2] Front";
    let plain = read(cards);
    assert_eq!(plain["name"], "Trial");
    let r = read(&format!(
        "{cards}\nLAYOUT MAIN:(1,1)(NONE,false,50)|([TST:1])\nLAYOUT SIDEBOARD:(1,1)(NONE,false,50)|([TST:2])"
    ));
    assert_eq!(r["deck"], plain["deck"]);
}
#[test]
fn tables_and_xml() {
    let r = read("Quantity,Name,Board\n2,\"Sample B, Test\",mainboard\n1,Front,sideboard");
    assert_eq!(r["deck"]["sideboard"][0]["count"], 1);
    for s in [
        "MTGO ID\tQuantity\n12\t2",
        "Card Name;Count;Sideboard\nSample A;2;false",
        "<Deck><Cards CatID='12' Quantity='2' Sideboard='false'/><Cards Name='Front' Quantity='1' Sideboard='true'/></Deck>",
        "<cockatrice_deck><deckname>Trial</deckname><zone name='main'><card number='2' name='Sample A'/></zone><zone name='side'><card number='2' name='Front'/></zone></cockatrice_deck>",
    ] {
        assert_eq!(
            read(s)["deck"]["main"],
            json!([{"cardDefId":"a","count":2}])
        );
    }
}
#[test]
fn structured_lists() {
    for s in [
        r#"{"boards":{"mainboard":{"cards":{"a":{"quantity":2,"card":{"name":"Sample A"}}}}}}"#,
        r#"{"cards":[{"card":{"oracleCard":{"name":"Sample A"}},"quantity":2,"categories":["Creature"]}]}"#,
        r#"{"decks":[{"name":"Local","deck":{"main":[{"count":2,"cardDefId":"a"}],"sideboard":[],"commandZone":["a"]}}]}"#,
        r#"[{"name":"Sample A","qty":2}]"#,
        r#"{"mainboard":{"Sample A":2}}"#,
    ] {
        assert_eq!(read(s)["deck"]["main"][0]["count"], 2);
    }
}
#[test]
fn malformed_or_ambiguous_lists_fail_as_a_unit() {
    for s in [
        "",
        "1 Sample A\n1 Missing",
        "0 Sample A",
        "9999999 Sample A",
        "1000 Sample A\n1 Sample A",
        "<Deck>",
        "<!DOCTYPE xml><Deck/>",
        "{",
        "1 Sample A\nSB: 1 Bogus",
        "Commander\n2 Sample A",
        "Deck\n1 Sample A\nCompanion\n2 Front",
        "Commander\n1 Sample A\n1 Sample A",
        r#"{"decks":[]}"#,
        r#"{"main":[],"commandZone":["missing"]}"#,
    ] {
        assert!(parse(s, &catalog().to_string()).is_err(), "{s}");
    }
    assert!(
        parse(
            "1 Duplicate",
            r#"{"a":{"name":"Duplicate"},"b":{"name":"Duplicate"}}"#
        )
        .unwrap_err()
        .contains("Ambiguous")
    );
}

#[test]
fn prefer_full_names_to_front_face_aliases() {
    let pack =
        r#"{"a":{"name":"Sample"},"b":{"name":"Sample // Illustration"},"c":{"name":"Commander"}}"#;
    let result = parse("2 Sample\n1 Commander", pack).unwrap();
    assert_eq!(
        result["deck"]["main"],
        json!([{"cardDefId":"a","count":2},{"cardDefId":"c","count":1}])
    );
}

#[test]
fn additional_public_export_variants() {
    for text in [
        "2 x Sample A\nSB: 1 Front / Back",
        "<deck><section name='Main'><card qty='2'>Sample A</card></section><section name='Sideboard'><card qty='1'>Front</card></section></deck>",
        "Name,Quantity,Categories\nSample A,2,Main\nFront,1,\"Creature,Sideboard\"",
        r#"{"data":{"name":"Example","mainBoard":[{"name":"Sample A","count":2}],"sideBoard":[{"name":"Front","count":1}]}}"#,
        r#"{"deck":[{"name":"Sample A","count":2}],"sideboard":["Front"]}"#,
        r#"[  {"cardName":"Sample A","quantity":2},{"name":"Front","sideboard":true} ]"#,
    ] {
        let r = read(text);
        assert_eq!(r["deck"]["main"][0]["count"], 2, "{text}");
        assert_eq!(r["deck"]["sideboard"][0]["cardDefId"], "c", "{text}");
    }
}

#[test]
fn companion_is_a_designation_when_the_sideboard_also_lists_it() {
    let one = json!([{"cardDefId":"c","count":1}]);
    for input in [
        "Companion\n1 Front\nDeck\n4 Sample A\nSideboard\n1 Front // Back",
        "Deck\n4 Sample A\nSideboard\n1 Front\nCompanion\n1 Front",
        "Deck\n4 Sample A\nCompanion\n1 Front",
        r#"{"boards":{"mainboard":{"Sample A":4},"companions":{"Front":1},"sideboard":{"Front":1}}}"#,
    ] {
        assert_eq!(read(input)["deck"]["sideboard"], one, "{input}");
    }
    let repeated = read("Deck\n4 Sample A\nCompanion\n1 Front\nSideboard\n1 Front\n2 Front");
    assert_eq!(repeated["deck"]["sideboard"][0]["count"], 3);
}
