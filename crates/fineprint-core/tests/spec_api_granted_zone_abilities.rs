// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolved effects that change the activated abilities of cards outside the battlefield
//! (REQ-CAST-001, REQ-LAYER-001; CR 113.6b, 602.2, 611.2c, 613.1f).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use hand::*;
use serde_json::{Value, json};

fn ability(zone: &str) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "g", "functionsIn": [zone],
        "cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 1}}],
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": 5}}]})
}

/// The creature cards of the controller in `zone`.
fn own(zone: &str) -> Value {
    json!({"zones": [zone], "op": "AND", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}},
        {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}]})
}

/// "Until end of turn, creature cards in your `zone`" get `modification`.
fn spell(id: &str, zone: &str, modification: Value) -> fineprint_dsl::card::CardDefinitionDSL {
    let effect = json!([{"op": "CREATE_CONTINUOUS_EFFECT",
        "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "6", "affected": own(zone),
            "modification": modification}]}]);
    sorcery(id, Value::Null, effect, &[])
}

/// Player 1 with a creature card, with or without the ability, in `zone`.
fn table(zone: &str, printed: bool) -> Table {
    let abilities = if printed {
        json!([ability(zone)])
    } else {
        json!([])
    };
    let bear = card("test.bear", "Creature", &[], "{0}", abilities);
    let dump = json!([{"op": "MOVE", "toZone": "GRAVEYARD", "objects": own("HAND")}]);
    let add = json!({"op": "ADD_ABILITY", "ability": ability(zone)});
    let cards = [
        (bear, 1),
        (spell("test.gain", zone, add), 1),
        (
            spell("test.lose", zone, json!({"op": "REMOVE_ALL_ABILITIES"})),
            1,
        ),
        (sorcery("test.dump", Value::Null, dump, &[]), 1),
    ];
    let mut t = Table::new(&cards, 2, 0);
    if zone == "GRAVEYARD" {
        t.act("test.dump", None);
        assert_eq!(t.count("graveyards", "test.bear"), 1);
    }
    t
}

fn offered(t: &Table) -> usize {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    actions
        .iter()
        .filter(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == "g"))
        .count()
}

/// REQ-CAST-001, CR 113.6b, 602.2, 613.1f: a card in a graveyard or hand has the ability that a
/// resolved effect grants it, and its owner can activate it there.
#[test]
fn req_cast_001_granted_ability_functions_outside_the_battlefield() {
    for zone in ["GRAVEYARD", "HAND"] {
        let mut t = table(zone, false);
        assert_eq!(offered(&t), 0, "{zone}");
        t.act("test.gain", None);
        assert_eq!(offered(&t), 1, "{zone}: the granted ability is not offered");
        let life = t.life(1);
        t.act("test.bear", Some("g"));
        assert_eq!(t.life(1), life + 4, "{zone}");
    }
}

/// REQ-CAST-001, CR 602.2, 613.1f: a card there that lost its abilities has none to activate,
/// until a later effect grants one.
#[test]
fn req_cast_001_lost_ability_outside_the_battlefield_is_not_offered() {
    for zone in ["GRAVEYARD", "HAND"] {
        let mut t = table(zone, true);
        assert_eq!(offered(&t), 1, "{zone}");
        t.act("test.lose", None);
        assert_eq!(offered(&t), 0, "{zone}: the lost ability is offered");
        t.act("test.gain", None);
        assert_eq!(offered(&t), 1, "{zone}");
    }
}
