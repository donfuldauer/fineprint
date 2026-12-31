// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Alternative costs and special actions that the static ability of a permanent gives to cards in a
//! hand, a graveyard or exile (issues #496 and #396; REQ-DSL-014, REQ-ING-008, REQ-CAST-001;
//! CR 113.1a, 113.6, 116.2, 118.9). Public match API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_core::sandbox::SandboxCommand;
use fineprint_core::zones::{Position, ZoneId};
use support::*;

const CARD: &str = "test.subject";
const LAW: &str = "test.law";

fn elves(zone: &str) -> Value {
    json!({"zones": [zone], "pred": "HAS_SUBTYPE", "value": {"name": "Elf"}})
}
fn price(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}
fn law(effect: Value) -> CardDefinitionDSL {
    let ability = json!({"kind": "STATIC", "abilityId": "law", "effects": [effect]});
    card(LAW, "Enchantment", &[], "{9}", json!([ability]))
}
/// "Elves in `zone` have the keyword."
fn giving(zone: &str, name: &str, params: Value) -> CardDefinitionDSL {
    law(part(
        "6",
        elves(zone),
        json!({"op": "ADD_KEYWORD", "keyword": name, "params": params}),
    ))
}
fn elf(kind: &str, abilities: Value) -> CardDefinitionDSL {
    card(CARD, kind, &["Elf"], "{9}", abilities)
}
fn banish(t: &mut Table, object: fineprint_base::ids::ObjectId) {
    arrange(
        t,
        SandboxCommand::MoveObject {
            object,
            to: ZoneId::Exile,
            position: Position::Top,
            bypass_replacements: true,
            bypass_triggers: true,
        },
    );
}
fn special(t: &Table, object: fineprint_base::ids::ObjectId, kind: &str) -> bool {
    actions(t)
        .iter()
        .any(|a| matches!(a, R::SpecialAction { object: o, kind: k } if *o == object && k == kind))
}

/// REQ-ING-008, REQ-DSL-014, CR 113.6 (#496, #396): registration accepts the static grant of a
/// keyword in the zone in which its cost can be paid, and refuses it where nothing offers it.
#[test]
fn req_ing_008_static_grants_are_accepted_where_they_are_offered() {
    for name in [
        "BESTOW",
        "BLITZ",
        "DASH",
        "EVOKE",
        "FORETELL",
        "FREERUNNING",
        "OVERLOAD",
        "PLOT",
        "SPECTACLE",
        "SURGE",
        "WARP",
    ] {
        let params = json!({"cost": [price("{1}")]});
        accepted(&giving("HAND", name, params.clone()));
        let below = giving("GRAVEYARD", name, params);
        // No condition of these is about the hand, so a permission to cast from elsewhere can use
        // them.
        if ["BLITZ", "FREERUNNING", "SPECTACLE", "SURGE"].contains(&name) {
            accepted(&below);
        } else {
            refused(&below, &["STATIC"]);
        }
    }
    for name in ["DISTURB", "ESCAPE", "FLASHBACK", "HARMONIZE"] {
        let params = json!({"cost": [price("{1}")]});
        accepted(&giving("GRAVEYARD", name, params.clone()));
        refused(&giving("HAND", name, params), &["STATIC"]);
    }
    // The discarded card keeps the madness that it had in the hand (CR 400.7k).
    let params = json!({"cost": [price("{1}")]});
    accepted(&giving("HAND", "MADNESS", params.clone()));
    refused(&giving("GRAVEYARD", "MADNESS", params), &["STATIC"]);
}

/// REQ-CAST-001, REQ-DSL-014, CR 113.1a, 118.9 (#396): each keyword is offered to the cards that the
/// ability names while its source is on the battlefield, for the granted cost.
#[test]
fn req_cast_001_static_grants_offer_alternative_costs() {
    for (granted, zone, at) in [
        ("BLITZ", "HAND", ZoneId::Hand(P1)),
        ("DASH", "HAND", ZoneId::Hand(P1)),
        ("EVOKE", "HAND", ZoneId::Hand(P1)),
        ("WARP", "HAND", ZoneId::Hand(P1)),
        ("FLASHBACK", "GRAVEYARD", ZoneId::Graveyard(P1)),
        ("ESCAPE", "GRAVEYARD", ZoneId::Graveyard(P1)),
    ] {
        let grant = giving(zone, granted, json!({"cost": [price("{1}")]}));
        let mut t = game(vec![elf("Creature", json!([])), grant]);
        let id = put(&mut t, CARD, at, P1);
        let other = put(&mut t, FILLER, at, P1);
        pool(&mut t, units(1, &[]));
        assert!(!offered(&t, id), "{granted}: not granted yet");
        let source = field(&mut t, LAW);
        assert_eq!(modes(&t, id), [granted]);
        assert!(
            !modes(&t, other).contains(&granted.to_owned()),
            "{granted}: the ability doesn't granted it"
        );
        let saved = t.engine.serialize_state(t.session).unwrap();
        cast(&mut t, id, granted);
        complete(&mut t);
        assert_eq!(mana_left(&t), 0, "{granted}");
        let zone = if granted == "EVOKE" {
            "graveyards"
        } else {
            "battlefield"
        };
        assert!(find(&t, zone, CARD).is_some(), "{granted}");

        t.session = t.engine.deserialize_state(&saved).unwrap();
        banish(&mut t, source);
        assert!(!offered(&t, id), "{granted}: the source left");
    }
}

/// REQ-DSL-014, CR 113.1a, 116.2 (#496): a static ability gives cards in a hand plot, foretell,
/// suspend, morph and disguise.
#[test]
fn req_dsl_014_static_grants_offer_special_actions() {
    for (name, params, mana) in [
        ("PLOT", json!({"cost": [price("{1}")]}), 1),
        ("FORETELL", json!({"cost": [price("{1}")]}), 2),
        ("SUSPEND", json!({"n": 1, "cost": [price("{1}")]}), 1),
    ] {
        let grant = giving("HAND", name, params);
        accepted(&grant);
        let mut t = game(vec![elf("Creature", json!([])), grant]);
        let id = in_hand(&mut t, CARD);
        pool(&mut t, units(mana, &[]));
        assert!(!special(&t, id, name), "{name}: not granted yet");
        field(&mut t, LAW);
        assert!(special(&t, id, name), "{name}: {:?}", actions(&t));
        submit(
            &mut t,
            R::SpecialAction {
                object: id,
                kind: name.into(),
            },
        );
        finish(&mut t);
        assert_eq!(mana_left(&t), 0, "{name}");
        assert!(find(&t, "exile", CARD).is_some(), "{name}");
    }
    for (name, cost) in [("MORPH", price("{1}")), ("DISGUISE", json!([price("{1}")]))] {
        let grant = giving("HAND", name, json!({"cost": cost}));
        accepted(&grant);
        let mut t = game(vec![elf("Creature", json!([])), grant]);
        let id = in_hand(&mut t, CARD);
        pool(&mut t, units(3, &[]));
        assert!(!offered(&t, id), "{name}: not granted yet");
        field(&mut t, LAW);
        assert_eq!(modes(&t, id), [name]);
        cast(&mut t, id, name);
        complete(&mut t);
        assert_eq!(mana_left(&t), 0, "{name}");
        assert!(find(&t, "battlefield", CARD).is_some(), "{name}");
    }
}

/// REQ-CAST-001, REQ-DSL-014, CR 113.6, 118.9 (#396): the rule of a permanent about cards in exile
/// offers their owner the cast for its cost. A printed cost for the graveyard doesn't come with it.
#[test]
fn req_cast_001_a_rule_of_a_permanent_offers_an_exiled_card() {
    let rule = json!({"type": "RULE", "kind": "ALT_COST_GRANT", "keyword": "FLASHBACK",
        "cost": [price("{2}")], "from": ["EXILE"], "objects": elves("EXILE")});
    let law = law(rule);
    accepted(&law);
    let gains = json!({"kind": "SPELL", "abilityId": "s", "effect": [gain(1)]});
    let own = keyword("own", "FLASHBACK", json!({"cost": [price("{1}")]}));
    for abilities in [json!([gains]), json!([gains, own])] {
        let mut subject = elf("Sorcery", abilities);
        subject.faces[0].card_types.insert(0, "Kindred".into());
        let mut t = game(vec![subject.seal().unwrap(), law.clone()]);
        let id = put(&mut t, CARD, ZoneId::Exile, P1);
        let foreign = put(&mut t, CARD, ZoneId::Exile, P2);
        let other = put(&mut t, FILLER, ZoneId::Exile, P1);
        pool(&mut t, units(2, &[]));
        assert!(!offered(&t, id), "no permission yet");
        let source = field(&mut t, LAW);
        assert_eq!(modes(&t, id), ["FLASHBACK"]);
        assert!(!offered(&t, foreign), "not the owner");
        assert!(!offered(&t, other), "the selector doesn't name it");
        pool(&mut t, units(1, &[]));
        assert!(!offered(&t, id), "only the cost of the rule");
        pool(&mut t, units(2, &[]));
        let saved = t.engine.serialize_state(t.session).unwrap();
        cast(&mut t, id, "FLASHBACK");
        complete(&mut t);
        assert_eq!(mana_left(&t), 0);
        assert_eq!(t.view()["players"][0]["life"], 21);

        t.session = t.engine.deserialize_state(&saved).unwrap();
        banish(&mut t, source);
        assert!(!offered(&t, id), "the source left");
    }
}
