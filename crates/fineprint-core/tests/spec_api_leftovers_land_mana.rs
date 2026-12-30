// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What lands produce as other cards see it: a rule that replaces the output of a land tapped for
//! mana, and discounts that count lands or split cards (REQ-CAST-001, REQ-CAST-002, REQ-DSL-014,
//! REQ-ING-008; CR 106.7, 106.12, 601.2f). Public match API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_core::zones::ZoneId;
use support::*;

const LAW: &str = "test.law";
const SPELL: &str = "test.spell";

/// A land with "{T}: Add `mana`."
fn land(id: &str, mana: &str) -> CardDefinitionDSL {
    let mut make = activated(
        "make",
        json!([tap()]),
        json!([{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": mana}}]),
    );
    make["isManaAbility"] = json!(true);
    card(id, "Land", &[], "", json!([make]))
}
fn law(rule: Value) -> CardDefinitionDSL {
    card(
        LAW,
        "Artifact",
        &[],
        "{99}",
        json!([fixed("law", json!([rule]))]),
    )
}
/// "If a land is tapped for two or more mana, it produces {C} instead."
fn colorless_law() -> Value {
    json!({"type": "RULE", "kind": "MANA_RULE", "action": "PRODUCE_INSTEAD", "atLeast": 2,
        "mana": "{C}", "objects": within("BATTLEFIELD", has_type("Land"))})
}
/// The mana pool as (color, amount), by color.
fn pooled(t: &Table) -> Vec<(String, i64)> {
    let pool = t.view()["players"][0]["manaPool"].clone();
    let mut out: Vec<_> = pool
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["color"].as_str().unwrap().to_owned(),
                u["amount"].as_i64().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

/// REQ-ING-008, REQ-DSL-014: only a rule that says which permanents, from how much mana on, and
/// which mana instead can be carried out.
#[test]
fn req_ing_008_an_output_rule_states_all_its_terms() {
    accepted(&law(colorless_law()));
    for (key, value) in [
        ("atLeast", json!(0)),
        ("atLeast", json!("two")),
        ("mana", json!("{X}")),
        ("mana", json!("")),
        ("objects", json!("lands")),
        ("until", json!("END_OF_TURN")),
    ] {
        let mut rule = colorless_law();
        rule[key] = value;
        refused(&law(rule), &["PRODUCE_INSTEAD"]);
    }
}

/// REQ-CAST-001, REQ-DSL-014, CR 106.12: the land makes {C} instead of two mana. A land that makes
/// one mana, and an artifact that makes two, are not affected.
#[test]
fn req_cast_001_a_land_tapped_for_two_mana_makes_one_colorless() {
    let cards = || {
        vec![
            law(colorless_law()),
            land("test.double", "{G}{G}"),
            land("test.single", "{G}"),
            rock("test.rock", "{R}{R}"),
        ]
    };
    for (ruled, id, made) in [
        (false, "test.double", ("G", 2)),
        (true, "test.double", ("C", 1)),
        (true, "test.single", ("G", 1)),
        (true, "test.rock", ("R", 2)),
    ] {
        let mut t = game(cards());
        if ruled {
            field(&mut t, LAW);
        }
        let source = field(&mut t, id);
        activate(&mut t, source, "make");
        finish(&mut t);
        assert_eq!(pooled(&t), [(made.0.to_owned(), made.1)], "{ruled} {id}");
    }
}

/// REQ-CAST-001, REQ-CAST-002, CR 106.12: what can be paid for is judged with the replaced mana.
#[test]
fn req_cast_001_offers_and_payments_use_the_replaced_mana() {
    for (ruled, cost, payable) in [
        (false, "{G}{G}", true),
        (true, "{G}{G}", false),
        (true, "{G}", false),
        (true, "{2}", false),
        (true, "{1}", true),
    ] {
        let spell = card(SPELL, "Artifact", &[], cost, json!([]));
        let mut t = game(vec![
            law(colorless_law()),
            land("test.double", "{G}{G}"),
            spell,
        ]);
        if ruled {
            field(&mut t, LAW);
        }
        field(&mut t, "test.double");
        let id = in_hand(&mut t, SPELL);
        assert_eq!(offered(&t, id), payable, "{ruled} {cost}");
        if payable {
            cast(&mut t, id, "NORMAL");
            complete(&mut t);
            assert_eq!(t.count("battlefield", SPELL), 1, "{ruled} {cost}");
        }
    }
}

fn discounted(cost: &str, amount: Value) -> CardDefinitionDSL {
    let mut less = fixed(
        "less",
        json!([{"type": "RULE", "kind": "COST_REDUCTION", "objects": itself(),
            "genericAmount": amount}]),
    );
    less["functionsIn"] = json!(["STACK"]);
    card(SPELL, "Artifact", &[], cost, json!([less]))
}

/// REQ-CAST-002, REQ-DSL-014, CR 106.7, 601.2f: each land of an opponent that could make {C} takes
/// {1} off, tapped or not; other lands and one's own don't.
#[test]
fn req_cast_002_a_discount_counts_lands_that_could_make_colorless() {
    let spell = discounted("{3}", json!({"MEMORY": "opponent.colorlessLands"}));
    accepted(&spell);
    let mut t = game(vec![
        spell,
        land("test.waste", "{C}"),
        land("test.single", "{G}"),
    ]);
    let id = in_hand(&mut t, SPELL);
    pool(&mut t, units(1, &[]));
    field(&mut t, "test.waste");
    put(&mut t, "test.single", ZoneId::Battlefield, P2);
    put(&mut t, "test.waste", ZoneId::Battlefield, P2);
    // The unit in the pool and one's own land pay for two.
    assert!(offered(&t, id), "3 - 1 = 2");
    pool(&mut t, vec![]);
    assert!(!offered(&t, id), "only one land of one's own is left");
    put(&mut t, "test.waste", ZoneId::Battlefield, P2);
    assert!(offered(&t, id), "3 - 2 = 1");
}

/// REQ-CAST-002, REQ-DSL-014: a card with a second, adventure face counts in a graveyard whatever
/// the type of its first face is. A card that is two of the things counts once.
#[test]
fn req_cast_002_a_discount_counts_split_cards_in_the_graveyard() {
    let mut storied = creature("test.storied", 2);
    let mut tale = card("test.tale", "Sorcery", &["Adventure"], "{0}", json!([]))
        .faces
        .remove(0);
    tale.face_kind = FaceKind::Adventure;
    storied.layout = LayoutBehavior::Adventurer;
    storied.faces[0].face_kind = FaceKind::Main;
    storied.faces.push(tale);
    let storied = storied.seal().unwrap();
    let kinds = json!({"op": "OR", "conditions": [has_type("Instant"), has_type("Sorcery"),
        {"pred": "HAS_DESIGNATION", "kind": "ADVENTURE"}]});
    let own = json!({"pred": "OWNED_BY", "player": you()});
    let spell = discounted(
        "{2}",
        json!({"COUNT": within("GRAVEYARD", both(&[own, kinds]))}),
    );
    accepted(&spell);
    let mut t = game(vec![
        spell,
        storied,
        creature("test.plain", 2),
        card("test.sorcery", "Sorcery", &[], "{0}", json!([])),
    ]);
    let id = in_hand(&mut t, SPELL);
    put(&mut t, "test.plain", ZoneId::Graveyard(P1), P1);
    put(&mut t, "test.storied", ZoneId::Graveyard(P2), P2);
    pool(&mut t, units(1, &[]));
    assert!(!offered(&t, id), "nothing of one's own counts");
    put(&mut t, "test.storied", ZoneId::Graveyard(P1), P1);
    assert!(offered(&t, id), "2 - 1 = 1");
    pool(&mut t, vec![]);
    assert!(!offered(&t, id));
    put(&mut t, "test.sorcery", ZoneId::Graveyard(P1), P1);
    assert!(offered(&t, id), "2 - 2 = 0");
}
