// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Static permissions to cast spells and play lands from the top of the library, and who may look
//! at that card (REQ-DSL-010, REQ-CAST-001, REQ-API-002, REQ-CORE-004, REQ-NET-001; CR 116.2a,
//! 118.9, 305.2b, 305.3, 400.7, 401.2, 401.5, 601.3, 601.3e, 702.8a, 702.103d, 704.5b, 734.1,
//! 734.2). Synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// "You may cast spells that match `filter` from the top of your library." CR 601.3e: the filter
/// is about the proposed spell.
fn spells(filter: Value) -> Value {
    json!({"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST", "zone": "LIBRARY",
        "objects": within("STACK", filter)})
}
/// "You may play lands from the top of your library."
fn lands() -> Value {
    json!({"type": "RULE", "kind": "PLAY_PERMISSION", "action": "PLAY_LAND", "zone": "LIBRARY"})
}
fn law(id: &str, effects: Value) -> CardDefinitionDSL {
    card(
        id,
        "Enchantment",
        &[],
        "{0}",
        json!([fixed("law", effects)]),
    )
}
/// The permission for creature spells.
const CREATURES: &str = "test.creature_law";
/// The permission for artifact spells.
const ARTIFACTS: &str = "test.artifact_law";
/// The permission for lands.
const LANDS: &str = "test.land_law";
/// Creature cards nobody has seen; one of them is under test, the next one is below it.
const TOP: &str = "test.top_beast";
const NEXT: &str = "test.next_beast";

fn cards() -> Vec<CardDefinitionDSL> {
    let evoke = keyword("ev", "EVOKE", json!({"cost": [mana("{1}")]}));
    let warp = keyword("wa", "WARP", json!({"cost": [mana("{1}")]}));
    let flash = keyword("fl", "FLASH", Value::Null);
    let bestow = keyword("be", "BESTOW", json!({"cost": [mana("{1}")]}));
    let destroy = |kind: &str| json!([{"op": "DESTROY", "objects": of_type(kind)}]);
    let mut spirit = card("test.spirit", "Creature", &[], "{2}", json!([bestow]));
    spirit.faces[0].card_types = vec!["Enchantment".into(), "Creature".into()];
    vec![
        law(CREATURES, json!([spells(has_type("Creature"))])),
        law(ARTIFACTS, json!([spells(has_type("Artifact"))])),
        law(
            "test.enchantment_law",
            json!([spells(has_type("Enchantment"))]),
        ),
        law(LANDS, json!([lands()])),
        card(TOP, "Creature", &[], "{0}", json!([])),
        card(NEXT, "Creature", &[], "{0}", json!([])),
        card("test.costly", "Creature", &[], "{2}", json!([])),
        card("test.costly_twin", "Creature", &[], "{2}", json!([])),
        card(
            "test.fleeting",
            "Creature",
            &[],
            "{3}",
            json!([evoke, warp]),
        ),
        card("test.swift", "Creature", &[], "{0}", json!([flash])),
        card("test.trinket", "Artifact", &[], "{0}", json!([])),
        card("test.field", "Land", &[], "{0}", json!([])),
        card("test.meadow", "Land", &[], "{0}", json!([])),
        spirit.seal().unwrap(),
        creature("test.bear", 2),
        rock("test.rock", "{C}{C}"),
        console(&[
            ("wreck", destroy("Enchantment")),
            (
                "dig",
                json!([{"op": "MILL", "player": you(), "count": lit(1)}]),
            ),
        ]),
    ]
}

/// REQ-DSL-010, REQ-API-002, CR 601.3: the matching top card is offered for its owner; not the
/// card below it, not a card of the opponent's library, and nothing without the permission.
#[test]
fn req_dsl_010_the_top_card_of_the_own_library_is_offered() {
    let mut t = game(cards());
    let below = on_top(&mut t, NEXT);
    let top = on_top(&mut t, TOP);
    let theirs = put(&mut t, "test.costly", ZoneId::Library(P2), P2);
    pool(&mut t, units(4, &[]));
    assert!(!offered(&t, top), "no permission yet");
    field(&mut t, CREATURES);
    assert!(!offered(&t, below), "the second card");
    assert!(!offered(&t, theirs), "the opponent's library");
    assert_eq!(modes(&t, top), ["NORMAL"]);
    // The spell resolves like any other, and the next card has its turn.
    cast(&mut t, top, "NORMAL");
    complete(&mut t);
    assert_eq!(t.count("battlefield", TOP), 1);
    assert_eq!(t.count("libraries", TOP), 0);
    assert_eq!(modes(&t, below), ["NORMAL"], "the new top card");
}

/// REQ-DSL-010, REQ-API-002, CR 601.3: the opponent gets no offer from either library.
#[test]
fn req_dsl_010_the_permission_is_for_its_controller_only() {
    let mut t = game(cards());
    let mine = on_top(&mut t, TOP);
    field(&mut t, CREATURES);
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P2);
    let theirs = put(&mut t, NEXT, ZoneId::Library(P2), P2);
    assert!(!offered(&t, theirs), "{:?}", actions(&t));
    assert!(!offered(&t, mine));
    assert_hidden(&t, TOP);
}

/// REQ-DSL-010, CR 601.3: a top card that does not match the filter is not offered, whatever is
/// below it.
#[test]
fn req_dsl_010_the_filter_limits_the_offer() {
    let mut t = game(cards());
    let below = on_top(&mut t, NEXT);
    let trinket = on_top(&mut t, "test.trinket");
    let c = field(&mut t, CONSOLE);
    field(&mut t, CREATURES);
    assert!(!offered(&t, trinket) && !offered(&t, below));
    // Once it is gone the creature card is on top.
    activate(&mut t, c, "dig");
    complete(&mut t);
    assert_eq!(t.count("graveyards", "test.trinket"), 1);
    assert_eq!(modes(&t, below), ["NORMAL"]);
}

/// REQ-DSL-010, REQ-CAST-001, CR 601.3: two permissions work side by side, whichever is older.
#[test]
fn req_dsl_010_two_permissions_in_both_orders() {
    for order in [[CREATURES, ARTIFACTS], [ARTIFACTS, CREATURES]] {
        for top in [TOP, "test.trinket"] {
            let mut t = game(cards());
            let it = on_top(&mut t, top);
            for law in order {
                field(&mut t, law);
            }
            assert_eq!(modes(&t, it), ["NORMAL"], "{order:?}: {top}");
            assert_eq!(known_top(&t).as_deref(), Some(top), "{order:?}");
        }
    }
}

/// REQ-DSL-010, REQ-CAST-001, CR 118.9, 118.9a: the mana cost or a zone-free alternative cost may
/// be paid; warp works from the hand only. What nobody can pay is not offered.
#[test]
fn req_dsl_010_mana_cost_or_zone_free_alternative_cost() {
    for (available, expected) in [
        (0, vec![]),
        (1, vec!["EVOKE"]),
        (3, vec!["EVOKE", "NORMAL"]),
    ] {
        let mut t = game(cards());
        let it = on_top(&mut t, "test.fleeting");
        field(&mut t, CREATURES);
        pool(&mut t, units(available, &[]));
        assert_eq!(modes(&t, it), expected, "{available} mana");
    }
    let mut t = game(cards());
    let it = on_top(&mut t, "test.fleeting");
    field(&mut t, CREATURES);
    pool(&mut t, units(3, &[]));
    cast(&mut t, it, "EVOKE");
    complete(&mut t);
    assert_eq!(mana_left(&t), 2, "only {{1}} was paid");
    assert_eq!(t.count("graveyards", "test.fleeting"), 1, "sacrificed");
}

/// REQ-DSL-010, REQ-CAST-001, CR 601.3e, 702.103d: the filter is judged for each way to cast the
/// card. Bestowed it is no creature spell, so a permission for creature spells does not cover
/// that; one for enchantment spells covers both.
#[test]
fn req_dsl_010_the_filter_is_judged_per_cast_option() {
    for (law, expected) in [
        (CREATURES, vec!["NORMAL"]),
        ("test.enchantment_law", vec!["BESTOW", "NORMAL"]),
    ] {
        let mut t = game(cards());
        field(&mut t, "test.bear");
        let it = on_top(&mut t, "test.spirit");
        pool(&mut t, units(2, &[]));
        field(&mut t, law);
        assert_eq!(modes(&t, it), expected, "{law}");
    }
}

/// REQ-DSL-010, REQ-API-002, CR 117.1a, 702.8a: normal timing. In the opponent's turn a creature
/// card is offered only if it has flash; neither the upkeep nor a full stack is a time for the
/// other one.
#[test]
fn req_dsl_010_normal_timing_including_flash() {
    for (id, instant) in [(TOP, false), ("test.swift", true)] {
        let mut t = game(cards());
        field(&mut t, CREATURES);
        let c = field(&mut t, CONSOLE);
        let it = on_top(&mut t, id);
        assert!(offered(&t, it), "{id}: main phase");
        activate(&mut t, c, "wreck");
        finish(&mut t);
        assert_eq!(stack(&t), 1);
        assert_eq!(offered(&t, it), instant, "{id}: full stack");

        let mut t = game(cards());
        field(&mut t, CREATURES);
        until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
        let it = on_top(&mut t, id);
        until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
        assert_eq!(offered(&t, it), instant, "{id}: the opponent's turn");
        until(&mut t, 3, "BEGINNING", Some("UPKEEP"), P1);
        assert_eq!(offered(&t, it), instant, "{id}: upkeep");
    }
}

/// REQ-DSL-010, REQ-API-002, CR 116.2a, 305.1: the top land card is offered and played; a
/// permission for creature spells does not cover lands, nor the one for lands creature spells.
#[test]
fn req_dsl_010_a_land_is_played_from_the_top() {
    let mut t = game(cards());
    let below = on_top(&mut t, "test.meadow");
    let top = on_top(&mut t, "test.field");
    field(&mut t, CREATURES);
    assert!(!offered(&t, top), "a permission for creature spells");
    field(&mut t, LANDS);
    assert!(offered(&t, top) && !offered(&t, below));
    let play = actions(&t)
        .into_iter()
        .find(|a| about(a) == Some(top))
        .unwrap();
    assert!(matches!(play, R::PlayLand { .. }), "{play:?}");
    submit(&mut t, play);
    complete(&mut t);
    assert_eq!(t.count("battlefield", "test.field"), 1);
    assert_eq!(t.count("libraries", "test.field"), 0);

    let mut t = game(cards());
    let beast = on_top(&mut t, TOP);
    field(&mut t, LANDS);
    assert!(!offered(&t, beast), "a permission for lands");
}

/// REQ-DSL-010, REQ-API-002, CR 305.2b, 305.3, 116.2a: the land limit counts lands from the
/// library and from the hand alike, and the timing stays that of a land.
#[test]
fn req_dsl_010_land_limit_and_timing_from_the_library() {
    for from_hand in [true, false] {
        let mut t = game(cards());
        field(&mut t, LANDS);
        let second = on_top(&mut t, "test.meadow");
        let first = if from_hand {
            in_hand(&mut t, "test.field")
        } else {
            on_top(&mut t, "test.field")
        };
        let play = actions(&t)
            .into_iter()
            .find(|a| about(a) == Some(first))
            .unwrap_or_else(|| panic!("from hand {from_hand}: {:?}", actions(&t)));
        submit(&mut t, play);
        complete(&mut t);
        assert_eq!(t.view()["players"][0]["landsPlayedThisTurn"], 1);
        assert!(!offered(&t, second), "the land drop is used: {from_hand}");
        let hand = in_hand(&mut t, "test.meadow");
        assert!(!offered(&t, hand), "control: from the hand too");
    }
    let mut t = game(cards());
    field(&mut t, LANDS);
    let c = field(&mut t, CONSOLE);
    let it = on_top(&mut t, "test.meadow");
    assert!(offered(&t, it));
    activate(&mut t, c, "wreck");
    finish(&mut t);
    assert!(!offered(&t, it), "full stack");
    let mut t = game(cards());
    field(&mut t, LANDS);
    on_top(&mut t, "test.meadow");
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    let it = found(&t, "libraries", "test.meadow");
    assert!(!offered(&t, it), "the opponent's turn");
}

/// REQ-CORE-004, REQ-NET-001, REQ-DSL-010: while the permission is in force its holder sees the
/// top card, and only that one; the opponent and a spectator see nothing about it.
#[test]
fn req_core_004_only_the_holder_sees_the_top_card() {
    for (law, id) in [(CREATURES, TOP), (LANDS, "test.field")] {
        let mut t = game(cards());
        on_top(&mut t, NEXT);
        let top = on_top(&mut t, id);
        field(&mut t, law);
        assert_eq!(known_positions(&t), json!({"0": id}), "{law}");
        assert!(offered(&t, top), "{law}");
        for hidden in [id, NEXT] {
            assert_hidden(&t, hidden);
        }
        // Nor while player 2 has priority and is asked.
        submit(&mut t, R::PassPriority);
        assert_eq!(t.request().chooser, P2);
        assert_hidden(&t, id);
        for a in actions(&t) {
            assert_ne!(about(&a), Some(top));
        }
        assert_eq!(known_top(&t).as_deref(), Some(id), "{law}");
    }
}

/// REQ-CORE-004, REQ-NET-001, R12: two games that differ only in the top card give the opponent
/// and a spectator byte-equal views and events, now and as the turns go on.
#[test]
fn req_core_004_the_top_card_does_not_influence_other_views() {
    let mut pair = [TOP, "test.trinket"].map(|id| {
        let mut t = game(cards());
        field(&mut t, CREATURES);
        on_top(&mut t, id);
        t
    });
    // Control: the games do differ, and the holder can tell.
    assert_ne!(
        pair[0].view()["zones"]["libraries"],
        pair[1].view()["zones"]["libraries"]
    );
    assert_ne!(pair[0].request().payload, pair[1].request().payload);
    for step in 0..40 {
        let [a, b] = &pair;
        assert_eq!(outsiders(a), outsiders(b), "step {step}");
        assert_eq!(told(a), told(b), "step {step}");
        assert_eq!(a.request().chooser, b.request().chooser, "step {step}");
        if a.request().chooser == P2 {
            assert_eq!(a.request(), b.request(), "step {step}");
        }
        for t in &mut pair {
            let q = t.request();
            let a = scripted_answer(&q);
            submit(t, a);
        }
    }
}

/// REQ-CORE-004, CR 401.2: nobody looks at the library without the permission, and a card that
/// comes to the top after it ended stays unknown.
#[test]
fn req_core_004_no_look_without_the_permission() {
    let mut t = game(cards());
    let c = field(&mut t, CONSOLE);
    on_top(&mut t, TOP);
    assert_eq!(known_positions(&t), json!({}), "no permission");
    field(&mut t, CREATURES);
    assert_eq!(known_top(&t).as_deref(), Some(TOP));
    activate(&mut t, c, "wreck");
    complete(&mut t);
    assert_eq!(t.count("graveyards", CREATURES), 1);
    let fresh = on_top(&mut t, "test.costly");
    pool(&mut t, units(2, &[]));
    assert_eq!(
        known_positions(&t)["0"],
        Value::Null,
        "the permission ended"
    );
    let view = seen_by(&t, fineprint_core::view::Viewer::Player(P1)).to_string();
    assert!(!view.contains("test.costly"), "{view}");
    assert!(!offered(&t, fresh));
    assert_hidden(&t, "test.costly");
}

/// REQ-CORE-004, CR 401.2: with two permissions the look ends with the last one only.
#[test]
fn req_core_004_the_look_stays_while_one_permission_remains() {
    use fineprint_core::sandbox::SandboxCommand;
    use fineprint_core::zones::Position;
    for (gone, stays) in [(CREATURES, ARTIFACTS), (ARTIFACTS, CREATURES)] {
        let mut t = game(cards());
        for law in [CREATURES, ARTIFACTS] {
            field(&mut t, law);
        }
        let object = found(&t, "battlefield", gone);
        arrange(
            &mut t,
            SandboxCommand::MoveObject {
                object,
                to: ZoneId::Graveyard(P1),
                position: Position::Top,
                bypass_replacements: false,
                bypass_triggers: false,
            },
        );
        assert_eq!(t.count("battlefield", stays), 1);
        assert_eq!(t.count("battlefield", gone), 0);
        let top = if stays == ARTIFACTS {
            "test.trinket"
        } else {
            TOP
        };
        let it = on_top(&mut t, top);
        assert_eq!(known_top(&t).as_deref(), Some(top), "{stays}");
        assert_eq!(modes(&t, it), ["NORMAL"], "{stays}");
    }
}

/// The holder does not know the card `id` and has no offer about `object`.
fn assert_unknown(t: &Table, id: &str, object: ObjectId, what: &str) {
    let view = seen_by(t, fineprint_core::view::Viewer::Player(P1)).to_string();
    assert!(!view.contains(id), "{what}: {id} is known: {view}");
    let q = t.request();
    assert!(!format!("{q:?}").contains(id), "{what}: {q:?}");
    if let ChoicePayload::PriorityAction { actions, .. } = &q.payload {
        assert!(!actions.iter().any(|a| about(a) == Some(object)), "{what}");
    }
    assert_hidden(t, id);
}

/// REQ-CORE-004, REQ-DSL-010, CR 401.5, 601.2i: the new top card is unknown, and not offered, as
/// long as the cast from the library goes on; afterwards its owner sees it.
#[test]
fn req_core_004_new_top_card_is_unknown_during_a_cast() {
    let mut t = game(cards());
    let next = on_top(&mut t, "test.costly_twin");
    let top = on_top(&mut t, "test.costly");
    let c = field(&mut t, "test.rock");
    field(&mut t, CREATURES);
    assert_eq!(known_top(&t).as_deref(), Some("test.costly"));
    cast(&mut t, top, "NORMAL");
    let mut asked = 0;
    while !has_priority(&t) {
        assert_unknown(&t, "test.costly_twin", next, "during the cast");
        let q = t.request();
        submit(&mut t, reply(&q, true));
        asked += 1;
        assert!(asked < 20);
    }
    assert!(asked > 0, "the payment is a question");
    assert_eq!(stack(&t), 1, "the spell is cast");
    let object = &t.objects("battlefield", "test.rock")[0];
    assert_eq!(object["status"]["tapped"], true, "{c:?}");
    assert_eq!(known_top(&t).as_deref(), Some("test.costly_twin"));
    assert_hidden(&t, "test.costly_twin");
    // Neither the timing nor the mana for it yet.
    assert!(!offered(&t, next));
    settle(&mut t);
    pool(&mut t, units(2, &[]));
    assert_eq!(modes(&t, next), ["NORMAL"]);
}

/// REQ-CORE-004, REQ-DSL-010, CR 401.5, 602.2: the same while an ability is activated whose cost
/// takes the top card away.
#[test]
fn req_core_004_new_top_card_is_unknown_during_an_activation() {
    let top_card = json!({"zones": ["LIBRARY"], "count": lit(1), "ordering": {"by": "ZONE_POSITION",
        "direction": "ASC"}, "pred": "OWNED_BY", "player": you()});
    let dig = activated(
        "deep",
        json!([{"cost": "EXILE_FROM_ZONE", "zone": "LIBRARY", "selector": top_card,
                "count": lit(1)},
            {"cost": "SACRIFICE", "selector": of_type("Creature"), "count": lit(1)}]),
        json!([gain(5)]),
    );
    let mut all = cards();
    all.push(card("test.drill", "Artifact", &[], "{0}", json!([dig])));
    let mut t = game(all);
    field(&mut t, "test.bear");
    field(&mut t, "test.bear");
    let next = on_top(&mut t, NEXT);
    on_top(&mut t, TOP);
    let drill = field(&mut t, "test.drill");
    field(&mut t, CREATURES);
    assert_eq!(known_top(&t).as_deref(), Some(TOP));
    activate(&mut t, drill, "deep");
    let mut asked = 0;
    while !has_priority(&t) {
        assert_unknown(&t, NEXT, next, "during the activation");
        let q = t.request();
        submit(&mut t, reply(&q, true));
        asked += 1;
        assert!(asked < 20);
    }
    assert!(asked > 0, "the sacrifice is a question");
    assert_eq!(t.count("exile", TOP), 1);
    assert_eq!(t.count("battlefield", "test.bear"), 1);
    assert_eq!(known_top(&t).as_deref(), Some(NEXT), "it is activated");
}

/// REQ-CORE-004, REQ-DSL-010, CR 401.5, 116.2a: the same while a land is played from the library:
/// the new top card is known only when that is finished.
#[test]
fn req_core_004_new_top_card_is_unknown_during_a_land_play() {
    let enters = |id: &str, kind: &str| {
        json!({"kind": "REPLACEMENT", "abilityId": id,
            "match": {"event": "ENTERS", "affected": {"ref": "SELF"}},
            "replaceWith": [{"op": "MODIFY_EVENT",
                "set": {"counterKind": kind, "counterCount": 1}}]})
    };
    let mut all = cards();
    all.push(card(
        "test.vault",
        "Land",
        &[],
        "{0}",
        json!([enters("a", "charge"), enters("b", "storage")]),
    ));
    let mut t = game(all);
    let next = on_top(&mut t, "test.meadow");
    let vault = on_top(&mut t, "test.vault");
    field(&mut t, LANDS);
    assert_eq!(known_top(&t).as_deref(), Some("test.vault"));
    let play = actions(&t)
        .into_iter()
        .find(|a| about(a) == Some(vault))
        .expect("the land is offered");
    submit(&mut t, play);
    let mut asked = 0;
    while !has_priority(&t) {
        assert_unknown(&t, "test.meadow", next, "during the land play");
        let q = t.request();
        submit(&mut t, reply(&q, true));
        asked += 1;
        assert!(asked < 20);
    }
    assert!(asked > 0, "the order of two replacements is a question");
    assert_eq!(t.count("battlefield", "test.vault"), 1);
    assert_eq!(known_top(&t).as_deref(), Some("test.meadow"));
    assert_hidden(&t, "test.meadow");
}

/// REQ-CAST-001, REQ-CORE-004, CR 734.1, 734.2: a reversed cast puts the card back on top, the
/// payments are undone, and nobody has learned anything, the holder not even the next card.
#[test]
fn req_cast_001_a_reversed_cast_returns_the_card_to_the_top() {
    let mut t = game(cards());
    let next = on_top(&mut t, "test.costly_twin");
    let top = on_top(&mut t, "test.costly");
    field(&mut t, "test.rock");
    field(&mut t, CREATURES);
    let zones = t.view()["zones"].clone();
    let others = outsiders(&t).map(|v| v.replace(&version(&t), ""));
    cast(&mut t, top, "NORMAL");
    let ChoicePayload::PayManaAndCosts { cancellable, .. } = t.request().payload else {
        panic!("{:?}", t.request())
    };
    assert!(cancellable);
    submit(&mut t, R::CancelAndRollback);
    assert!(has_priority(&t) && t.request().chooser == P1);
    assert_eq!(t.view()["zones"], zones, "the card is on top again");
    assert_eq!(known_positions(&t), json!({"0": "test.costly"}));
    assert_unknown(&t, "test.costly_twin", next, "after the reversal");
    assert_hidden(&t, "test.costly");
    let after = outsiders(&t).map(|v| v.replace(&version(&t), ""));
    assert_eq!(after, others, "the opponent learned nothing");
    // It may be cast again.
    cast(&mut t, top, "NORMAL");
    complete(&mut t);
    assert_eq!(t.count("battlefield", "test.costly"), 1);
}
fn version(t: &Table) -> String {
    format!("\"stateVersion\":{}", t.view()["stateVersion"])
}

/// REQ-API-002, REQ-CORE-004, R12: over random libraries, every offered action is accepted, only
/// the top card of the library is ever offered, and the other views never contain a card that
/// is still in it.
#[test]
fn req_core_004_random_libraries_never_leak_and_every_offer_is_accepted() {
    const POOL: [&str; 7] = [
        TOP,
        NEXT,
        "test.costly",
        "test.fleeting",
        "test.swift",
        "test.field",
        "test.trinket",
    ];
    let mut rng = 0x0383_0002_u64;
    let mut next = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        usize::try_from(rng % 1_000_003).unwrap() % n
    };
    let mut from_library = 0;
    for round in 0..6 {
        let mut t = game(cards());
        for law in [CREATURES, LANDS] {
            field(&mut t, law);
        }
        // Each definition at most once, so that its id names one card.
        let mut left = POOL.to_vec();
        for _ in 0..5 {
            on_top(&mut t, left.remove(next(left.len())));
        }
        pool(&mut t, units(next(5), &[]));
        for step in 0..8 {
            let library = t.view()["zones"]["libraries"]["PLAYER_1"].clone();
            let names: Vec<String> = library
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["cardDefId"].as_str().unwrap().to_owned())
                .filter(|id| id != FILLER)
                .collect();
            for id in &names {
                assert_hidden(&t, id);
            }
            if !has_priority(&t) {
                let q = t.request();
                submit(&mut t, reply(&q, true));
                continue;
            }
            let ids: Vec<ObjectId> = library
                .as_array()
                .unwrap()
                .iter()
                .map(|o| {
                    let id = o["objectId"].as_str().unwrap();
                    ObjectId::new(id.trim_start_matches("OBJ_").parse().unwrap())
                })
                .collect();
            let offers = actions(&t);
            let saved = t.engine.serialize_state(t.session).unwrap();
            for a in &offers {
                if let Some(o) = about(a)
                    && let Some(i) = ids.iter().position(|id| *id == o)
                {
                    assert_eq!(i, 0, "round {round}, step {step}: {a:?}");
                    from_library += 1;
                }
                let copy = t.engine.deserialize_state(&saved).unwrap();
                let q = pending(&t.engine, copy).unwrap();
                respond(&mut t.engine, copy, q.chooser, q.request_id, a.clone())
                    .unwrap_or_else(|e| panic!("{a:?} was offered: {e:?}"));
            }
            if offers.is_empty() {
                submit(&mut t, R::PassPriority);
            } else {
                let a = offers[next(offers.len())].clone();
                submit(&mut t, a);
            }
        }
    }
    assert!(from_library > 5, "{from_library}");
}

// ---------------------------------------------------------------------------------------------
// A cast from the library that is cancelled after a mana ability that is not reversed.

/// The card that is cast, and the cards below it from the top down.
const CAST: &str = "test.cast_beast";
const BELOW: [&str; 6] = [
    "test.below_a",
    "test.below_b",
    "test.below_c",
    "test.below_d",
    "test.below_e",
    "test.below_f",
];
const DEVICE: &str = "test.device";
const REPLACER: &str = "test.replacer";

/// Player 1's payment for [`CAST`]: `below` cards are left in the library, which held `CAST` on
/// top unless it was cast from the hand. The mana ability of each device has been activated: it
/// reveals the top card of each library, then each player draws a card. `instead`, if any,
/// replaces each draw.
struct Payment {
    t: Table,
    cast: ObjectId,
    devices: Vec<ObjectId>,
}

fn payment(from_library: bool, instead: Option<&Value>, below: usize, devices: usize) -> Payment {
    let mut make = activated(
        "make",
        json!([tap()]),
        json!([{"op": "NATIVE_EFFECT", "id": "native.mana.reveal_top", "version": 1,
            "params": {"mana": "{G}", "life": 0}}]),
    );
    make["isManaAbility"] = json!(true);
    let mut cards = vec![
        law(CREATURES, json!([spells(has_type("Creature"))])),
        card(DEVICE, "Artifact", &[], "{0}", json!([make])),
        card(CAST, "Creature", &[], "{2}", json!([])),
        console(&[(
            "dig",
            json!([{"op": "MILL", "player": you(), "count": lit(50)}]),
        )]),
    ];
    cards.extend(BELOW.map(|id| card(id, "Creature", &[], "{2}", json!([]))));
    if let Some(instead) = instead {
        cards.push(card(
            REPLACER,
            "Enchantment",
            &[],
            "{0}",
            json!([{"kind": "REPLACEMENT", "abilityId": "rep", "functionsIn": ["BATTLEFIELD"],
                "match": {"event": "DRAWN", "affected": {"players": "ALL_PLAYERS"}},
                "replaceWith": [{"op": "INSTEAD", "instructions": [instead]}]}]),
        ));
    }
    let mut t = game(cards);
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "dig");
    complete(&mut t);
    assert_eq!(library(&t), Vec::<String>::new());
    for id in BELOW[..below].iter().rev() {
        on_top(&mut t, id);
    }
    let cast_card = if from_library {
        on_top(&mut t, CAST)
    } else {
        in_hand(&mut t, CAST)
    };
    field(&mut t, CREATURES);
    if instead.is_some() {
        field(&mut t, REPLACER);
    }
    let devices: Vec<_> = (0..devices).map(|_| field(&mut t, DEVICE)).collect();
    pool(&mut t, units(2, &[]));
    cast(&mut t, cast_card, "NORMAL");
    for device in &devices {
        submit(
            &mut t,
            R::PayCosts {
                mana_abilities: vec![(*device, "make".into())],
                methods: vec![],
                auto_pay: false,
            },
        );
        // CR 404.3: the order of cards put into a graveyard together.
        while let ChoicePayload::OrderCards { .. } = t.request().payload {
            let order = t.request().default_on_timeout;
            submit(&mut t, order);
        }
    }
    Payment {
        t,
        cast: cast_card,
        devices,
    }
}
/// The definitions in player 1's library, top first.
fn library(t: &Table) -> Vec<String> {
    names(&t.view()["zones"]["libraries"]["PLAYER_1"])
}
fn names(zone: &Value) -> Vec<String> {
    let cards = zone.as_array().unwrap().iter();
    cards
        .map(|o| o["cardDefId"].as_str().unwrap().to_owned())
        .collect()
}

/// Player 1's library, graveyard and hand, each without [`CAST`].
fn remains(t: &Table) -> [Vec<String>; 3] {
    let zones = t.view()["zones"].clone();
    ["libraries", "graveyards", "hands"].map(|name| {
        let mut cards = names(&zones[name]["PLAYER_1"]);
        cards.retain(|id| id != CAST);
        cards
    })
}
/// Whether the next check of state-based actions ends the game (CR 704.5b).
fn ends(t: &mut Table) -> bool {
    // Player 1 has kept priority; the check comes when both have passed.
    [P1, P2].into_iter().any(|p| {
        assert_eq!(t.request().chooser, p);
        submit(t, R::PassPriority).game_over.is_some()
    })
}
/// What replaces a draw in the cases below.
fn replaced_draws() -> [Option<Value>; 4] {
    [
        None,
        Some(json!({"op": "MILL", "player": you(), "count": lit(2)})),
        Some(json!({"op": "DRAW", "player": you(), "count": lit(2)})),
        Some(json!({"op": "SHUFFLE", "player": you()})),
    ]
}

/// REQ-DSL-010, REQ-CORE-005, REQ-CORE-004, REQ-CORE-002, CR 734.1, 734.2, 400.7, 401.5, 704.5b:
/// a cast from the library is cancelled after mana abilities that are not reversed. Whatever
/// they did to the library, they did it without the card that was on the stack, and it returns
/// on top as the same object, known to its holder only.
#[test]
fn req_core_005_a_reversed_library_cast_survives_the_mana_abilities() {
    let mut losses = 0;
    for instead in replaced_draws() {
        for below in [0, 1, 2, 3, 6] {
            for devices in [1, 2] {
                let what = format!("{instead:?}, {below} below, {devices} devices");
                let run = |from_library| payment(from_library, instead.as_ref(), below, devices);
                let Payment {
                    mut t,
                    cast: object,
                    devices: used,
                } = run(true);
                submit(&mut t, R::CancelAndRollback);

                // The same payment completed shows what the abilities left behind.
                let mut done = run(true).t;
                let pay = R::PayCosts {
                    mana_abilities: vec![],
                    methods: vec![],
                    auto_pay: true,
                };
                let mut lost = submit(&mut done, pay).game_over.is_some();
                while !lost && !has_priority(&done) {
                    let q = done.request();
                    lost = submit(&mut done, reply(&q, true)).game_over.is_some();
                }
                assert_eq!(remains(&t), remains(&done), "{what}: completed");
                if !lost {
                    assert_eq!(mana_left(&t), mana_left(&done) + 2, "{what}: completed");
                }
                // So does the same card cast from the hand.
                let mut hand = run(false).t;
                submit(&mut hand, R::CancelAndRollback);
                assert_eq!(remains(&t), remains(&hand), "{what}: from the hand");
                assert_eq!(mana_left(&t), mana_left(&hand), "{what}: from the hand");

                let mut expected = library(&hand);
                expected.insert(0, CAST.to_owned());
                assert_eq!(library(&t), expected, "{what}: on top");
                assert_eq!(found(&t, "libraries", CAST), object, "{what}: same object");
                for id in [CAST, BELOW[0]] {
                    let copies = ["libraries", "graveyards", "hands", "exile", "battlefield"]
                        .map(|zone| t.count(zone, id));
                    let expected = usize::from(id == CAST || below > 0);
                    assert_eq!(copies.iter().sum::<usize>(), expected, "{what}: {id}");
                }
                for device in used {
                    assert!(!ability_offered(&t, device, "make"), "{what}: tapped");
                }

                // The player keeps priority, sees the card on top and may cast it again.
                assert!(has_priority(&t) && t.request().chooser == P1, "{what}");
                assert_eq!(known_positions(&t), json!({"0": CAST}), "{what}");
                assert_hidden(&t, CAST);
                assert_eq!(modes(&t, object), ["NORMAL"], "{what}: offered again");

                // A draw from the empty library counts, or not, as it did in the others.
                assert_eq!(ends(&mut hand), lost, "{what}: from the hand");
                losses += usize::from(lost);
                if lost {
                    assert!(ends(&mut t), "{what}: lost");
                } else {
                    cast(&mut t, object, "NORMAL");
                    complete(&mut t);
                    assert_eq!(t.count("battlefield", CAST), 1, "{what}: cast again");
                }
            }
        }
    }
    assert!(losses > 0, "control: some draws are from an empty library");
}

/// REQ-DSL-010, REQ-CORE-005, REQ-CORE-001, CR 734.1: a cancelled cast after a shuffle gives the
/// same state each time, the library order included.
#[test]
fn req_core_001_a_reversed_library_cast_after_a_shuffle_is_deterministic() {
    let shuffle = json!({"op": "SHUFFLE", "player": you()});
    let [a, b] = [(); 2].map(|()| {
        let mut t = payment(true, Some(&shuffle), 6, 2).t;
        submit(&mut t, R::CancelAndRollback);
        (t.view()["stateHash"].clone(), library(&t))
    });
    assert!(a.0.is_string());
    assert_eq!(a, b);
    let mut unshuffled = vec![CAST];
    unshuffled.extend(BELOW);
    assert_ne!(a.1, unshuffled, "control: the library was shuffled");
}
