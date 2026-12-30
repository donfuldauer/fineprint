// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What stays in place when a casting or activation is reversed (issues #486 and #410;
//! REQ-CORE-005, REQ-CAST-001; CR 734.1, 614.6, 118.11). Public match API only; synthetic cards
//! only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const VICTIM: &str = "test.victim";
const WITNESS: &str = "test.witness";
const DEVICE: &str = "test.device";
const REPLACER: &str = "test.replacer";
const SPELL: &str = "test.reversed_spell";
const OTHER: &str = "test.other_card";

fn of(zone: &str, kind: &str) -> Value {
    within(zone, has_type(kind))
}
/// The permanents or cards like [`VICTIM`]: the filler card in the hand is an artifact too.
fn food(zone: &str) -> Value {
    within(
        zone,
        json!({"pred": "HAS_SUBTYPE", "value": {"name": "Food"}}),
    )
}
/// The four ways to give up the artifact [`VICTIM`]: its zone, the cost item, and the zone the
/// item names.
fn ways() -> [(&'static str, Value, &'static str); 4] {
    [
        (
            "BATTLEFIELD",
            json!({"cost": "SACRIFICE", "selector": food("BATTLEFIELD"), "count": lit(1)}),
            "GRAVEYARD",
        ),
        (
            "HAND",
            json!({"cost": "DISCARD", "selector": food("HAND"), "count": lit(1)}),
            "GRAVEYARD",
        ),
        (
            "GRAVEYARD",
            json!({"cost": "EXILE_FROM_ZONE", "zone": "GRAVEYARD",
                "selector": food("GRAVEYARD"), "count": lit(1)}),
            "EXILE",
        ),
        (
            "BATTLEFIELD",
            json!({"cost": "RETURN_TO_HAND", "selector": food("BATTLEFIELD")}),
            "HAND",
        ),
    ]
}
/// An artifact with "if this would be put into `to`, put it into `instead`, and exile all creature
/// cards from your graveyard."
fn victim(to: &str, instead: &str) -> CardDefinitionDSL {
    let replaced = json!({"kind": "REPLACEMENT", "abilityId": "r",
        "functionsIn": ["BATTLEFIELD", "HAND", "GRAVEYARD"],
        "match": {"event": "ZONE_CHANGE", "affected": itself(), "filters": {"to": to}},
        "replaceWith": [{"op": "INSTEAD", "instructions": [
            {"op": "MOVE", "objects": of("GRAVEYARD", "Creature"), "toZone": "EXILE"},
            {"op": "MOVE", "objects": itself(), "toZone": instead}]}]});
    card(VICTIM, "Artifact", &["Food"], "{0}", json!([replaced]))
}
fn zone_of(zone: &str) -> ZoneId {
    match zone {
        "HAND" => ZoneId::Hand(P1),
        "GRAVEYARD" => ZoneId::Graveyard(P1),
        "EXILE" => ZoneId::Exile,
        "LIBRARY" => ZoneId::Library(P1),
        _ => ZoneId::Battlefield,
    }
}
/// How many copies of `id` player 1 has in the library, hand, graveyard and exile, and in play.
fn places(t: &Table, id: &str) -> [usize; 5] {
    ["libraries", "hands", "graveyards", "exile", "battlefield"].map(|zone| t.count(zone, id))
}
/// Answers with the defaults until player 1 has priority again.
fn to_priority(t: &mut Table) {
    for _ in 0..20 {
        if has_priority(t) {
            return;
        }
        let answer = t.request().default_on_timeout;
        submit(t, answer);
    }
    panic!("endless questions: {:?}", t.request());
}
/// Activates the mana ability "make" of `device` in the open payment window.
fn make_mana(t: &mut Table, device: ObjectId) {
    submit(
        t,
        R::PayCosts {
            mana_abilities: vec![(device, "make".into())],
            methods: vec![],
            auto_pay: false,
        },
    );
    while !matches!(
        t.request().payload,
        ChoicePayload::PayManaAndCosts { .. } | ChoicePayload::PriorityAction { .. }
    ) {
        let answer = t.request().default_on_timeout;
        submit(t, answer);
    }
}
fn mana_ability(cost: Value) -> Value {
    let mut make = activated(
        "make",
        cost,
        json!([{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": "{C}"}}]),
    );
    make["isManaAbility"] = json!(true);
    make
}

/// REQ-CORE-005, REQ-CAST-001, CR 734.1, 118.11: the first item of a cost is paid, and a
/// replacement sends its object elsewhere and takes what the second item needs. The activation is
/// reversed. If the object went into a library, that item stays paid; otherwise nothing does.
#[test]
fn req_core_005_a_cost_item_redirected_into_a_library_is_not_reversed() {
    for (from, item, to) in ways() {
        for instead in ["LIBRARY", "EXILE"] {
            // An object can't be "put into exile instead" of into exile.
            let instead = if instead == to { "HAND" } else { instead };
            let what = format!("{item} to {instead}");
            let run = json!([item, {"cost": "EXILE_FROM_ZONE", "zone": "GRAVEYARD",
                "selector": of("GRAVEYARD", "Creature"), "count": lit(1)}]);
            let source = card(
                SPELL,
                "Enchantment",
                &[],
                "{0}",
                json!([activated("go", run, json!([gain(5)]))]),
            );
            let mut t = game(vec![source, victim(to, instead), creature(WITNESS, 1)]);
            let source = field(&mut t, SPELL);
            put(&mut t, VICTIM, zone_of(from), P1);
            put(&mut t, WITNESS, zone_of("GRAVEYARD"), P1);
            let before = (places(&t, VICTIM), places(&t, WITNESS));
            assert!(ability_offered(&t, source, "go"), "{what}: not offered");
            activate(&mut t, source, "go");
            to_priority(&mut t);

            let view = t.view();
            assert_eq!(view["zones"]["stack"], json!([]), "{what}: reversed");
            assert_eq!(view["players"][0]["life"], 20, "{what}");
            let now = (places(&t, VICTIM), places(&t, WITNESS));
            if instead == "LIBRARY" {
                assert_eq!(now, ([1, 0, 0, 0, 0], [0, 0, 0, 1, 0]), "{what}: kept");
            } else {
                assert_eq!(now, before, "{what}: all reversed");
            }
            assert_eq!(t.request().chooser, P1, "{what}: CR 734.2");
        }
    }
}

/// REQ-CORE-005, REQ-CAST-001, CR 734.1: a mana ability whose cost was redirected into a library
/// stays activated when the casting is cancelled: the object stays there and the mana in the pool.
/// Redirected to another zone, all of it is reversed.
#[test]
fn req_core_005_a_mana_ability_with_a_redirected_cost_is_not_reversed() {
    for (from, item, to) in ways() {
        for instead in ["LIBRARY", "EXILE"] {
            let instead = if instead == to { "HAND" } else { instead };
            let what = format!("{item} to {instead}");
            let device = card(
                DEVICE,
                "Enchantment",
                &[],
                "{0}",
                json!([mana_ability(json!([item]))]),
            );
            let mut t = game(vec![
                device,
                victim(to, instead),
                creature(WITNESS, 1),
                card(SPELL, "Enchantment", &[], "{1}", json!([])),
            ]);
            let device = field(&mut t, DEVICE);
            put(&mut t, VICTIM, zone_of(from), P1);
            put(&mut t, WITNESS, zone_of("GRAVEYARD"), P1);
            let spell = in_hand(&mut t, SPELL);
            pool(&mut t, units(1, &[]));
            let before = (places(&t, VICTIM), places(&t, WITNESS));
            cast(&mut t, spell, "NORMAL");
            make_mana(&mut t, device);
            submit(&mut t, R::CancelAndRollback);

            assert!(has_priority(&t), "{what}");
            assert_eq!(find(&t, "hands", SPELL), Some(spell), "{what}: returned");
            let now = (places(&t, VICTIM), places(&t, WITNESS));
            if instead == "LIBRARY" {
                assert_eq!(now, ([1, 0, 0, 0, 0], [0, 0, 0, 1, 0]), "{what}: kept");
                assert_eq!(mana_left(&t), 2, "{what}");
            } else {
                assert_eq!((now, mana_left(&t)), (before, 1), "{what}: all reversed");
            }
        }
    }
}

/// REQ-CORE-005, CR 734.1: a kept mana ability keeps what the player picked for its cost, not what
/// the default would pick.
#[test]
fn req_core_005_a_kept_mana_ability_keeps_the_picks() {
    for newest in [false, true] {
        let item = json!({"cost": "SACRIFICE", "selector": food("BATTLEFIELD"),
            "count": lit(1)});
        let mut t = game(vec![
            card(
                DEVICE,
                "Enchantment",
                &[],
                "{0}",
                json!([mana_ability(json!([item]))]),
            ),
            victim("GRAVEYARD", "LIBRARY"),
            card(SPELL, "Enchantment", &[], "{1}", json!([])),
        ]);
        let device = field(&mut t, DEVICE);
        let mut both = [field(&mut t, VICTIM), field(&mut t, VICTIM)];
        both.sort();
        let spell = in_hand(&mut t, SPELL);
        pool(&mut t, units(1, &[]));
        cast(&mut t, spell, "NORMAL");
        submit(
            &mut t,
            R::PayCosts {
                mana_abilities: vec![(device, "make".into())],
                methods: vec![],
                auto_pay: false,
            },
        );
        assert!(
            matches!(
                t.request().payload,
                ChoicePayload::SelectObjectsFromZone { .. }
            ),
            "{:?}",
            t.request()
        );
        let (picked, other) = (both[usize::from(newest)], both[usize::from(!newest)]);
        submit(
            &mut t,
            R::SubmitObjectSelection {
                objects: vec![picked],
            },
        );
        submit(&mut t, R::CancelAndRollback);
        assert_eq!(places(&t, VICTIM), [1, 0, 0, 0, 1]);
        assert_eq!(found(&t, "battlefield", VICTIM), other, "newest: {newest}");
    }
}

/// The payment for [`SPELL`], cast from `zone`, after the mana ability of a device that draws a
/// card; `instead` replaces each draw.
fn payment(zone: &str, instead: &Value) -> (Table, ObjectId) {
    let mut make = activated(
        "make",
        json!([tap()]),
        json!([{"op": "NATIVE_EFFECT", "id": "native.mana.reveal_top", "version": 1,
            "params": {"mana": "{G}", "life": 0}}]),
    );
    make["isManaAbility"] = json!(true);
    let own = json!({"kind": "STATIC", "abilityId": "own", "functionsIn": [zone],
        "effects": [{"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST", "zone": zone,
            "objects": itself()}]});
    let own = if zone == "HAND" {
        json!([])
    } else {
        json!([own])
    };
    let mut t = game(vec![
        card(DEVICE, "Artifact", &[], "{0}", json!([make])),
        card(SPELL, "Creature", &[], "{2}", own),
        creature(OTHER, 1),
        card(
            REPLACER,
            "Enchantment",
            &[],
            "{0}",
            json!([{"kind": "REPLACEMENT", "abilityId": "rep", "functionsIn": ["BATTLEFIELD"],
                "match": {"event": "DRAWN", "affected": you()},
                "replaceWith": [{"op": "INSTEAD", "instructions": [instead]}]}]),
        ),
    ]);
    // Another card lies below the spell and one on it.
    put(&mut t, OTHER, zone_of(zone), P1);
    let spell = put(&mut t, SPELL, zone_of(zone), P1);
    put(&mut t, OTHER, zone_of(zone), P1);
    field(&mut t, REPLACER);
    let device = field(&mut t, DEVICE);
    pool(&mut t, units(2, &[]));
    cast(&mut t, spell, "NORMAL");
    make_mana(&mut t, device);
    (t, spell)
}
/// Player 1's cards in `zone`, in order.
fn pile(t: &Table, zone: &str) -> Vec<String> {
    let zones = t.view()["zones"].clone();
    let cards = match zone {
        "EXILE" => zones["exile"].clone(),
        "HAND" => zones["hands"]["PLAYER_1"].clone(),
        _ => zones["graveyards"]["PLAYER_1"].clone(),
    };
    let cards = cards.as_array().unwrap().iter();
    cards
        .map(|o| o["cardDefId"].as_str().unwrap().to_owned())
        .collect()
}

/// REQ-CORE-005, CR 734.1, 734.2, 601.2a: a mana ability that is not reversed has the result it
/// had, when the spell was on the stack, from whatever zone it was cast. The spell returns to that
/// zone as the same object, in its place, and can be cast again.
#[test]
fn req_core_005_a_cancelled_cast_is_not_seen_by_a_kept_mana_ability() {
    for zone in ["HAND", "GRAVEYARD", "EXILE"] {
        let counted = json!({"zones": [zone], "op": "AND", "conditions": [
            {"pred": "OWNED_BY", "player": you()}]});
        let gained = json!({"op": "GAIN_LIFE", "player": you(), "amount": {"COUNT": counted}});
        let moved = json!({"op": "MOVE", "objects": of(zone, "Creature"),
            "toZone": if zone == "EXILE" { "GRAVEYARD" } else { "EXILE" }});
        for (instead, moves) in [(gained, false), (moved, true)] {
            let what = format!("from {zone}, moves: {moves}");
            let (mut t, spell) = payment(zone, &instead);
            // During the payment the view still shows the match as it was before the cast.
            let mut left = pile(&t, zone);
            left.retain(|id| id != SPELL);
            let seen = i64::try_from(left.len()).unwrap();
            let life = if moves { 20 } else { 20 + seen };
            if moves {
                left.retain(|id| id != OTHER);
            }
            assert_eq!(mana_left(&t), 2, "{what}");
            submit(&mut t, R::CancelAndRollback);
            assert!(has_priority(&t), "{what}");
            assert_eq!(t.view()["players"][0]["life"], life, "{what}: life");
            // One for the top card of each library.
            assert_eq!(mana_left(&t), 4, "{what}: the mana stays too");

            let name = match zone {
                "HAND" => "hands",
                "GRAVEYARD" => "graveyards",
                _ => "exile",
            };
            assert_eq!(find(&t, name, SPELL), Some(spell), "{what}: same object");
            let after = pile(&t, zone);
            let without: Vec<_> = after.iter().filter(|id| *id != SPELL).cloned().collect();
            assert_eq!(without, left, "{what}: the other cards");
            if zone == "GRAVEYARD" && !moves {
                assert_eq!(after, [OTHER, SPELL, OTHER], "{what}: in its place");
            }
            cast(&mut t, spell, "NORMAL");
            complete(&mut t);
            assert_eq!(t.count("battlefield", SPELL), 1, "{what}: cast again");
        }
    }
}
