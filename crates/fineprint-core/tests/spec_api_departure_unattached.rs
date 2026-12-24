// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-FMT-003, REQ-TEST-001. A player who leaves the game ends attachments: each
//! ended link is reported once, with the departure, naming the old host, and "becomes unattached"
//! abilities look back to the board before it (CR 701.3d, 603.10c, 800.4a, 800.4d). Black-box:
//! written from the brief of issue #384 (decision 1).

#[path = "spec_api_384_support.rs"]
mod support;

use serde_json::{Value, json};
use support::*;

const GEAR: &str = "test.gear";
const HOST: &str = "test.host";
const AURA: &str = "test.aura";
const CURSE: &str = "test.curse";
const WATCH: &str = "test.watch";
const CART: &str = "test.cart";
/// What the controller of the watcher gains for each permanent that becomes unattached.
const BOUNTY: i64 = 10;
/// What the controller of the cart gains when the cart becomes unattached.
const CART_BOUNTY: i64 = 100;

/// Stands for the withheld id of an attachment that is gone.
const HIDDEN: &str = "hidden";

/// How player 2 leaves the game.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Exit {
    /// CR 104.3a.
    Concedes,
    /// CR 704.5a: a state-based action.
    Loses,
}

fn enchant(object: Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
        "params": {"object": object}})
}
fn unattached(id: &str, subject: Value, bounty: i64) -> Value {
    triggered(
        id,
        on_event("UNATTACHED", subject),
        json!([gain(lit(bounty))]),
    )
}

/// Three seats, and a console that puts any seat's card onto the battlefield under any player's
/// control and moves the attachments.
fn board() -> Game {
    let plain = |id: &str, kind: &str, subtypes: &[&str], abilities: Value| {
        card(id, kind, subtypes, "{0}", abilities)
    };
    let cards = vec![
        plain(GEAR, "Artifact", &["Equipment"], json!([])),
        plain(HOST, "Creature", &["Fish"], json!([])),
        plain(
            AURA,
            "Enchantment",
            &["Aura", "Role"],
            json!([enchant(of_type("Creature"))]),
        ),
        plain(
            CURSE,
            "Enchantment",
            &["Aura", "Curse"],
            json!([enchant(json!({"player": true}))]),
        ),
        plain(
            WATCH,
            "Enchantment",
            &["Shrine"],
            json!([unattached("w", json!({"zones": ["BATTLEFIELD"]}), BOUNTY)]),
        ),
        plain(
            CART,
            "Artifact",
            &["Equipment", "Vehicle"],
            json!([unattached("c", itself(), CART_BOUNTY)]),
        ),
    ];
    let gear = all_of(json!([
        has_subtype("Equipment"),
        {"op": "NOT", "condition": has_subtype("Vehicle")}
    ]));
    let mut in_hand = deploy("gear", "Equipment");
    in_hand["effect"][0]["objects"]["conditions"][0] = gear.clone();
    let mut gear_in_play = gear;
    gear_in_play["zones"] = json!(["BATTLEFIELD"]);
    let buttons = vec![
        in_hand,
        deploy("host", "Fish"),
        deploy("aura", "Role"),
        deploy("curse", "Curse"),
        deploy("watch", "Shrine"),
        deploy("cart", "Vehicle"),
        button(
            "equip",
            &[],
            json!([attach(gear_in_play.clone(), kin("Fish"))]),
        ),
        button("hitch", &[], json!([attach(kin("Vehicle"), kin("Fish"))])),
        button("kill", &[], json!([move_to(kin("Fish"), "GRAVEYARD")])),
        button(
            "phase",
            &[],
            json!([{"op": "PHASE_OUT", "objects": kin("Fish")}]),
        ),
        button(
            "drain",
            &[a_player()],
            json!([{"op": "LOSE_LIFE", "player": target(0), "amount": lit(100)}]),
        ),
    ];
    Game::new(3, cards, buttons)
}

/// The board after these console abilities: `(ability, card owner, controller)`, or only the
/// name for the ones without targets.
fn staged(steps: &[&[&str]]) -> Game {
    let mut g = board();
    for step in steps {
        g.press(step[0], &step[1..]);
        assert!(g.stack().is_empty(), "nothing triggers yet: {step:?}");
    }
    g.events.clear();
    g
}

/// The ended links reported so far: the attachment and what it was attached to. Domain events
/// withhold the id of an object that the caller can no longer see (REQ-NET-004).
fn endings(g: &Game) -> Vec<(String, Value)> {
    let mut out: Vec<_> = g
        .events
        .iter()
        .filter(|e| e["type"] == "AttachmentChangedEvent" && e["to"].is_null())
        .map(|e| {
            let id = e["attachmentId"].as_str().unwrap_or(HIDDEN);
            (id.to_owned(), e["from"].clone())
        })
        .collect();
    // The order among several reports is open.
    out.sort_by_key(|(id, _)| id.clone());
    out
}
/// `links` (attachment card, old host card or player 2) as [`endings`] reports them: the id of an
/// object that is still on the battlefield, and only its kind otherwise. `ids` were taken before.
fn as_reported(g: &Game, ids: &[(String, String, bool)]) -> Vec<(String, Value)> {
    let board = g.t.view()["zones"]["battlefield"].to_string();
    let seen = |id: &str| board.contains(&format!("\"objectId\":\"{id}\""));
    let mut out: Vec<_> = ids
        .iter()
        .map(|(attachment, host, player)| {
            let shown = if seen(attachment) { attachment } else { HIDDEN };
            let host = if *player {
                json!({"kind": "PLAYER", "id": host})
            } else {
                json!({"kind": "OBJECT", "id": seen(host).then_some(host)})
            };
            (shown.to_owned(), host)
        })
        .collect();
    out.sort_by_key(|(id, _)| id.clone());
    out
}
/// The ids behind `links`.
fn ids(g: &Game, links: &[(&str, &str)]) -> Vec<(String, String, bool)> {
    links
        .iter()
        .map(|(attachment, host)| {
            let player = host.starts_with("PLAYER_");
            let host = if player {
                (*host).to_owned()
            } else {
                g.wire(host)
            };
            (g.wire(attachment), host, player)
        })
        .collect()
}

/// How many triggered abilities were put on the stack.
fn put_on_stack(g: &Game) -> usize {
    let stacked = |e: &&Value| e["type"] == "TriggerPutOnStackEvent";
    g.events.iter().filter(stacked).count()
}

fn exit(g: &mut Game, how: Exit) {
    match how {
        Exit::Concedes => g.concede(P2),
        Exit::Loses => g.press("drain", &["PLAYER_2"]),
    }
    let left: Vec<_> = g
        .events
        .iter()
        .filter(|e| e["type"] == "PlayerLeftGameEvent")
        .collect();
    assert_eq!(left.len(), 1, "player 2 left: {left:?}");
    assert_eq!(left[0]["playerId"], "PLAYER_2");
}

/// Player 2 leaves the staged board: exactly `links` (attachment card, old host card or player 2)
/// are reported with the departure, `stacked` abilities trigger and player 1 gains `gained`, and
/// nothing is reported again by state-based actions and turns that follow.
fn check(steps: &[&[&str]], how: Exit, links: &[(&str, &str)], stacked: usize, gained: i64) {
    let mut g = staged(steps);
    let name = format!("{how:?} after {steps:?}");
    let ids = ids(&g, links);
    let life = [g.life(1), g.life(3)];
    exit(&mut g, how);
    let expected = as_reported(&g, &ids);
    assert_eq!(endings(&g), expected, "with the departure: {name}");
    // Triggers wait until a player would next receive priority.
    g.main_of(P3);
    assert_eq!(put_on_stack(&g), stacked, "triggered abilities: {name}");
    assert_eq!(endings(&g), expected, "reported again: {name}");
    assert_eq!(
        [g.life(1), g.life(3)],
        [life[0] + gained, life[1]],
        "life of players 1 and 3: {name}"
    );
}

const WATCHED: &[&str] = &["watch", "PLAYER_1", "PLAYER_1"];

/// Control, REQ-EVENT-002, CR 701.3d, 603.10c: the same board and the same observation without a
/// departure. A host that dies ends one link: one report naming it and one trigger.
#[test]
fn req_event_002_cr_701_3d_control_a_dying_host_is_reported_once() {
    let mut g = staged(&[
        WATCHED,
        &["host", "PLAYER_2", "PLAYER_2"],
        &["gear", "PLAYER_1", "PLAYER_1"],
        &["equip"],
    ]);
    let ids = ids(&g, &[(GEAR, HOST)]);
    let life = g.life(1);
    g.press("kill", &[]);
    let expected = as_reported(&g, &ids);
    assert_eq!(endings(&g), expected);
    assert_eq!(g.stack().len(), 1);
    g.main_of(P2);
    assert_eq!(endings(&g), expected);
    assert_eq!(g.life(1), life + BOUNTY);
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d, 800.4a: the host leaves with its owner and the
/// attachment stays.
#[test]
fn req_fmt_003_cr_701_3d_host_object_leaves() {
    for how in [Exit::Concedes, Exit::Loses] {
        let steps: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_2", "PLAYER_2"],
            &["gear", "PLAYER_1", "PLAYER_1"],
            &["equip"],
        ];
        check(steps, how, &[(GEAR, HOST)], 1, BOUNTY);
    }
}

/// REQ-FMT-003, CR 704.5n, 701.3d: the Equipment that lost its host stays on the battlefield,
/// attached to nothing.
#[test]
fn req_fmt_003_cr_704_5n_equipment_stays_without_its_host() {
    let mut g = staged(&[
        &["host", "PLAYER_2", "PLAYER_2"],
        &["gear", "PLAYER_1", "PLAYER_1"],
        &["equip"],
    ]);
    assert_eq!(g.permanent(GEAR)["attachedTo"], g.wire(HOST).as_str());
    g.concede(P2);
    assert_eq!(g.permanents(HOST).len(), 0);
    assert_eq!(g.permanent(GEAR)["attachedTo"], Value::Null);
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d, 303.4c, 704.5m: an Aura that lost the creature it
/// enchanted is put into the graveyard afterwards; that is no second report.
#[test]
fn req_fmt_003_cr_303_4c_aura_of_a_host_that_leaves() {
    for how in [Exit::Concedes, Exit::Loses] {
        let steps: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_2", "PLAYER_2"],
            &["aura", "PLAYER_1", "PLAYER_1"],
        ];
        check(steps, how, &[(AURA, HOST)], 1, BOUNTY);
    }
    let mut g = staged(&[
        &["host", "PLAYER_2", "PLAYER_2"],
        &["aura", "PLAYER_1", "PLAYER_1"],
    ]);
    g.concede(P2);
    g.main_of(P3);
    assert_eq!(g.permanents(AURA).len(), 0);
    assert_eq!(g.held("graveyards", 1, AURA), 1);
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d ("that player leaves the game"), 704.5m: the host is
/// the departing player.
#[test]
fn req_fmt_003_cr_701_3d_host_is_the_departing_player() {
    for how in [Exit::Concedes, Exit::Loses] {
        let steps: &[&[&str]] = &[WATCHED, &["curse", "PLAYER_1", "PLAYER_1", "PLAYER_2"]];
        check(steps, how, &[(CURSE, "PLAYER_2")], 1, BOUNTY);
    }
}

/// REQ-FMT-003, CR 704.5m: the Aura attached to a player who left goes to its owner's graveyard.
#[test]
fn req_fmt_003_cr_704_5m_aura_of_a_departed_player_goes_to_the_graveyard() {
    let mut g = staged(&[&["curse", "PLAYER_1", "PLAYER_1", "PLAYER_2"]]);
    g.concede(P2);
    g.main_of(P3);
    assert_eq!(g.permanents(CURSE).len(), 0);
    assert_eq!(g.held("graveyards", 1, CURSE), 1);
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d, 603.10c, 800.4a: the attachment leaves with its owner
/// and the host stays. The trigger sees the attachment as it was before.
#[test]
fn req_fmt_003_cr_603_10c_attachment_leaves() {
    for how in [Exit::Concedes, Exit::Loses] {
        let gear: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_1", "PLAYER_1"],
            &["gear", "PLAYER_2", "PLAYER_2"],
            &["equip"],
        ];
        check(gear, how, &[(GEAR, HOST)], 1, BOUNTY);
        let aura: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_3", "PLAYER_3"],
            &["aura", "PLAYER_2", "PLAYER_2"],
        ];
        check(aura, how, &[(AURA, HOST)], 1, BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d, 800.4a: both ends leave; the link is reported once.
#[test]
fn req_fmt_003_cr_701_3d_both_ends_leave() {
    for how in [Exit::Concedes, Exit::Loses] {
        let steps: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_2", "PLAYER_2"],
            &["gear", "PLAYER_2", "PLAYER_2"],
            &["equip"],
        ];
        check(steps, how, &[(GEAR, HOST)], 1, BOUNTY);
        let curse: &[&[&str]] = &[WATCHED, &["curse", "PLAYER_2", "PLAYER_2", "PLAYER_2"]];
        check(curse, how, &[(CURSE, "PLAYER_2")], 1, BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 701.3d: one departure ends several links, one report each.
#[test]
fn req_fmt_003_cr_701_3d_every_link_is_reported() {
    let steps: &[&[&str]] = &[
        WATCHED,
        &["host", "PLAYER_2", "PLAYER_2"],
        &["gear", "PLAYER_1", "PLAYER_1"],
        &["equip"],
        &["aura", "PLAYER_3", "PLAYER_3"],
        &["curse", "PLAYER_1", "PLAYER_1", "PLAYER_2"],
    ];
    let links = [(GEAR, HOST), (AURA, HOST), (CURSE, "PLAYER_2")];
    check(steps, Exit::Concedes, &links, 3, 3 * BOUNTY);
}

/// REQ-EVENT-002, REQ-FMT-003, CR 800.4a: an object the departing player controlled but did not
/// own is exiled; the link that ends is reported once, by that zone change.
#[test]
fn req_fmt_003_cr_800_4a_exiled_end_is_reported_once() {
    for how in [Exit::Concedes, Exit::Loses] {
        let gear: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_3", "PLAYER_3"],
            &["gear", "PLAYER_1", "PLAYER_2"],
            &["equip"],
        ];
        check(gear, how, &[(GEAR, HOST)], 1, BOUNTY);
        let host: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_1", "PLAYER_2"],
            &["gear", "PLAYER_3", "PLAYER_3"],
            &["equip"],
        ];
        check(host, how, &[(GEAR, HOST)], 1, BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 800.4a: one end of the link leaves with its owner and the other
/// is exiled right after. The link had already ended: still one report.
#[test]
fn req_fmt_003_cr_800_4a_link_ended_before_the_exile_is_not_reported_again() {
    for how in [Exit::Concedes, Exit::Loses] {
        let gear_exiled: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_2", "PLAYER_2"],
            &["gear", "PLAYER_1", "PLAYER_2"],
            &["equip"],
        ];
        check(gear_exiled, how, &[(GEAR, HOST)], 1, BOUNTY);
        let host_exiled: &[&[&str]] = &[
            WATCHED,
            &["host", "PLAYER_1", "PLAYER_2"],
            &["gear", "PLAYER_2", "PLAYER_2"],
            &["equip"],
        ];
        check(host_exiled, how, &[(GEAR, HOST)], 1, BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 603.10c, 603.3a: the abilities are those of the board before
/// the departure. A watcher and an attachment that leave with their owner trigger for the
/// remaining player who controlled them.
#[test]
fn req_event_002_cr_603_10c_departing_abilities_look_back() {
    for how in [Exit::Concedes, Exit::Loses] {
        let watcher: &[&[&str]] = &[
            &["watch", "PLAYER_2", "PLAYER_1"],
            &["host", "PLAYER_2", "PLAYER_2"],
            &["gear", "PLAYER_1", "PLAYER_1"],
            &["equip"],
        ];
        check(watcher, how, &[(GEAR, HOST)], 1, BOUNTY);
        let cart: &[&[&str]] = &[
            &["cart", "PLAYER_2", "PLAYER_1"],
            &["host", "PLAYER_1", "PLAYER_1"],
            &["hitch"],
        ];
        check(cart, how, &[(CART, HOST)], 1, CART_BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 603.10c: the attachment's own ability triggers when its host
/// leaves with its owner.
#[test]
fn req_event_002_cr_603_10c_ability_of_the_attachment_that_stays() {
    for how in [Exit::Concedes, Exit::Loses] {
        let steps: &[&[&str]] = &[
            &["cart", "PLAYER_1", "PLAYER_1"],
            &["host", "PLAYER_2", "PLAYER_2"],
            &["hitch"],
        ];
        check(steps, how, &[(CART, HOST)], 1, CART_BOUNTY);
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 800.4d: triggers that the departed player would control are not
/// put on the stack, whoever owns their source. The links are reported all the same.
#[test]
fn req_fmt_003_cr_800_4d_departed_players_triggers_are_not_stacked() {
    for how in [Exit::Concedes, Exit::Loses] {
        for owner in ["PLAYER_2", "PLAYER_1"] {
            let steps: &[&[&str]] = &[
                &["watch", owner, "PLAYER_2"],
                &["host", "PLAYER_2", "PLAYER_2"],
                &["gear", "PLAYER_1", "PLAYER_1"],
                &["equip"],
            ];
            check(steps, how, &[(GEAR, HOST)], 0, 0);
        }
    }
}

/// REQ-EVENT-002, REQ-FMT-003, CR 702.26k: phased-out permanents that leave with their owner
/// report nothing and trigger nothing.
#[test]
fn req_fmt_003_cr_702_26k_phased_out_permanents_report_nothing() {
    for (host, gear) in [
        ("PLAYER_2", "PLAYER_1"),
        ("PLAYER_1", "PLAYER_2"),
        ("PLAYER_2", "PLAYER_2"),
    ] {
        let mut g = staged(&[
            WATCHED,
            &["host", host, host],
            &["gear", gear, gear],
            &["equip"],
            &["phase"],
        ]);
        for name in [HOST, GEAR] {
            let status = g.permanent(name)["status"].clone();
            assert_eq!(status["phasedOut"], true, "{name}");
        }
        let life = g.life(1);
        g.concede(P2);
        assert_eq!(endings(&g), [], "{host} {gear}");
        g.main_of(P3);
        assert_eq!(put_on_stack(&g), 0);
        assert_eq!(endings(&g), [], "{host} {gear}");
        assert_eq!(g.life(1), life);
    }
}

/// REQ-FMT-003: a departure that ends no link reports none; attachments between the remaining
/// players' permanents stay.
#[test]
fn req_fmt_003_cr_800_4a_other_links_stay() {
    let mut g = staged(&[
        WATCHED,
        &["host", "PLAYER_3", "PLAYER_3"],
        &["gear", "PLAYER_1", "PLAYER_1"],
        &["equip"],
        &["curse", "PLAYER_1", "PLAYER_1", "PLAYER_3"],
    ]);
    g.concede(P2);
    g.settle();
    assert_eq!(endings(&g), []);
    assert_eq!(g.permanent(GEAR)["attachedTo"], g.wire(HOST).as_str());
    assert_eq!(g.permanent(CURSE)["attachedTo"], "PLAYER_3");
}
