// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Alternative costs that another object gives a card (issue #396; REQ-CAST-001, REQ-DSL-014;
//! CR 118.9, 118.9a, 400.7a, 400.7g). Public match API only; synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_core::api::IRulesEngine;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const CARD: &str = "test.subject";
const LAW: &str = "test.law";

fn elves(zone: &str) -> Value {
    within(
        zone,
        json!({"pred": "HAS_SUBTYPE", "value": {"name": "Elf"}}),
    )
}
/// "Until end of turn, elves in `zone` gain the keyword."
fn grant(zone: &str, name: &str, params: Value) -> CardDefinitionDSL {
    let m = json!({"op": "ADD_KEYWORD", "keyword": name, "params": params});
    console(&[("grant", json!([change("6", elves(zone), m)]))])
}
fn elf(kind: &str, abilities: Value) -> CardDefinitionDSL {
    card(CARD, kind, &["Elf"], "{9}", abilities)
}
fn cost(text: &str) -> Value {
    json!({"cost": [mana(text)]})
}

/// REQ-CAST-001, REQ-DSL-014, CR 118.9 (#396): each keyword is offered once it is granted, in the
/// zone it works in and for its own cost, and not after the turn in which the grant ends.
#[test]
fn req_cast_001_granted_alternative_costs_are_offered() {
    for (granted, zone, at) in [
        ("DASH", "HAND", ZoneId::Hand(P1)),
        ("BLITZ", "HAND", ZoneId::Hand(P1)),
        ("EVOKE", "HAND", ZoneId::Hand(P1)),
        ("WARP", "HAND", ZoneId::Hand(P1)),
        ("FLASHBACK", "GRAVEYARD", ZoneId::Graveyard(P1)),
    ] {
        let mut t = game(vec![
            elf("Creature", json!([])),
            grant(zone, granted, cost("{1}")),
        ]);
        let console = field(&mut t, CONSOLE);
        let id = put(&mut t, CARD, at, P1);
        pool(&mut t, units(1, &[]));
        assert!(!offered(&t, id), "{granted}: not granted yet");
        respond_with(&mut t, console, "grant");
        assert_eq!(modes(&t, id), [granted]);
        let saved = t.engine.serialize_state(t.session).unwrap();
        cast(&mut t, id, granted);
        complete(&mut t);
        assert_eq!(mana_left(&t), 0, "{granted}");
        // Evoke sacrifices the creature that was cast for it: the ability stayed with the spell.
        let zone = if granted == "EVOKE" {
            "graveyards"
        } else {
            "battlefield"
        };
        assert!(
            find(&t, zone, CARD).is_some(),
            "{granted}: {}",
            t.view()["zones"]
        );

        t.session = t.engine.deserialize_state(&saved).unwrap();
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
        pool(&mut t, units(1, &[]));
        assert!(!offered(&t, id), "{granted}: the grant ended");
    }
}

/// REQ-CAST-001, CR 400.7a, 400.7g, 702.109a (#396): the granted dash that was paid for returns the
/// creature at the end step; the same creature cast for its mana cost stays.
#[test]
fn req_cast_001_a_granted_dash_follows_the_permanent() {
    for (mode, mana) in [("DASH", 1), ("NORMAL", 9)] {
        let mut t = game(vec![
            elf("Creature", json!([])),
            grant("HAND", "DASH", cost("{1}")),
        ]);
        let console = field(&mut t, CONSOLE);
        let id = in_hand(&mut t, CARD);
        respond_with(&mut t, console, "grant");
        pool(&mut t, units(mana, &[]));
        cast(&mut t, id, mode);
        complete(&mut t);
        until(&mut t, 2, "PRECOMBAT_MAIN", None, P2);
        let zone = if mode == "DASH" {
            "hands"
        } else {
            "battlefield"
        };
        assert!(find(&t, zone, CARD).is_some(), "{mode}");
    }
}

/// REQ-CAST-001, CR 118.9, 118.9a (#396): a printed and a granted cost of the same keyword are two
/// costs to choose from, printed first.
#[test]
fn req_cast_001_printed_and_granted_costs_are_listed_together() {
    let own = keyword("own", "DASH", cost("{2}"));
    let mut t = game(vec![
        elf("Creature", json!([own])),
        grant("HAND", "DASH", cost("{1}")),
    ]);
    let console = field(&mut t, CONSOLE);
    let id = in_hand(&mut t, CARD);
    pool(&mut t, units(1, &[]));
    assert!(!offered(&t, id));
    respond_with(&mut t, console, "grant");
    // Only the granted cost can be paid, and the default names it.
    cast(&mut t, id, "DASH");
    let fineprint_core::choice::ChoicePayload::ChooseCostsAndX {
        alternative_costs, ..
    } = t.request().payload
    else {
        panic!("{:?}", t.request());
    };
    assert_eq!(alternative_costs.len(), 2);
    let default = t.request().default_on_timeout;
    assert!(
        matches!(
            default,
            R::ConfigureCosts {
                alternative: Some(1),
                ..
            }
        ),
        "{default:?}"
    );
    submit(&mut t, default);
    complete(&mut t);
    assert_eq!(mana_left(&t), 0);
    assert!(find(&t, "battlefield", CARD).is_some());
}

/// REQ-CAST-001, CR 118.9 (#396): an `ALT_COST_GRANT` rule of a permanent applies to the cards that
/// its selector names, in the zones that it names, while the permanent is there.
#[test]
fn req_cast_001_a_rule_of_a_permanent_gives_an_alternative_cost() {
    let law = |zone: &str| {
        let rule = json!({"type": "RULE", "kind": "ALT_COST_GRANT", "keyword": "FLASHBACK",
            "cost": [mana("{1}")], "from": [zone], "objects": elves(zone)});
        card(
            LAW,
            "Enchantment",
            &[],
            "{9}",
            json!([fixed("law", json!([rule]))]),
        )
    };
    let gains = json!({"kind": "SPELL", "abilityId": "s", "effect": [gain(1)]});
    let mut subject = elf("Sorcery", json!([gains]));
    subject.faces[0].card_types.insert(0, "Kindred".into());
    let mut t = game(vec![subject.seal().unwrap(), law("GRAVEYARD")]);
    let id = put(&mut t, CARD, ZoneId::Graveyard(P1), P1);
    let filler = put(&mut t, FILLER, ZoneId::Graveyard(P1), P1);
    pool(&mut t, units(1, &[]));
    assert!(!offered(&t, id));
    let source = field(&mut t, LAW);
    assert_eq!(modes(&t, id), ["FLASHBACK"]);
    assert!(!offered(&t, filler), "the selector doesn't name it");
    let saved = t.engine.serialize_state(t.session).unwrap();
    cast(&mut t, id, "FLASHBACK");
    complete(&mut t);
    assert_eq!(t.view()["players"][0]["life"], 21);
    // The rider of flashback belongs to a cast for that cost.
    assert!(find(&t, "exile", CARD).is_some());

    t.session = t.engine.deserialize_state(&saved).unwrap();
    arrange(
        &mut t,
        fineprint_core::sandbox::SandboxCommand::MoveObject {
            object: source,
            to: ZoneId::Exile,
            position: fineprint_core::zones::Position::Top,
            bypass_replacements: true,
            bypass_triggers: true,
        },
    );
    assert!(!offered(&t, id), "the permanent left");
}
