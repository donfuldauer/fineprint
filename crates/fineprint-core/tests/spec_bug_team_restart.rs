// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A restarted game keeps its teams and who left; multiplayer starting life (REQ-TURN-003,
//! REQ-FMT-001, REQ-FMT-002, REQ-FMT-003; CR 103.4, 728.1, 728.2, 800.4a, 903.12).
#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_core::format::preset;
use live::hand::support::{COLORLESS_2_2, def};
use live::*;

const RESTART: &str = "test.restart";

fn game(format: &str, seats: usize, starter: PlayerId) -> Table {
    let mut engine = RulesEngine::new();
    let mut lead = card("test.lead", "Creature", &[], "{0}", json!([]));
    lead.faces[0].supertypes = vec!["Legendary".into()];
    lead.color_identity = def(COLORLESS_2_2).color_identity;
    let mut rock = card("test.rock", "Artifact", &[], "{9}", json!([]));
    rock.color_identity = def(COLORLESS_2_2).color_identity;
    let mut again = sorcery(
        RESTART,
        Value::Null,
        json!([turn("restart_game", json!({}))]),
        &[],
    );
    again.color_identity = def(COLORLESS_2_2).color_identity;
    let mut cards = vec![lead, rock, again];
    let mut schemes = vec![];
    for i in 0..10 {
        let mut d = def(include_str!(
            "../../../tests/fixtures/cards/layouts/scheme_once.json"
        ));
        d.card_def_id = format!("test.scheme_{i}");
        d.faces[0].name = d.card_def_id.clone();
        schemes.extend([d.card_def_id.clone(), d.card_def_id.clone()]);
        cards.push(d);
    }
    let cards = cards.into_iter().map(|c| c.seal().unwrap()).collect();
    let r = engine.register_card_definitions(cards);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut f = preset(format).unwrap();
    f.banlist_ref = None;
    f.deck.min_main = 1;
    f.deck.max_copies = 200;
    f.deck.max_main = Some(200);
    let mut d = deck(&[(RESTART, 20), ("test.rock", 20), ("test.lead", 1)]);
    if format == "short-leader" {
        d.command_zone = vec!["test.lead".into()];
    }
    let mut decks = vec![d; seats];
    if format == "raid-boss" {
        decks[0].command_zone = schemes;
    }
    let mut config = config_with(f, decks);
    config.starting_player = Some(starter);
    let session = start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    t
}
fn restart(t: &mut Table) {
    t.begin(RESTART, None);
    for _ in 0..30 {
        let v = t.view();
        if has_priority(t) && v["zones"]["battlefield"] == json!([]) && t.stack_len() == 0 {
            break;
        }
        t.step();
    }
    t.advance_to(1, "MAIN");
}
/// The active player of turns 1 to 4, on a copy.
fn turns(t: &mut Table) -> Vec<String> {
    let copy = t.restored();
    within(t, copy, |t| {
        (1..=4)
            .map(|n| {
                t.advance_to(n, "MAIN");
                t.view()["turnInfo"]["activePlayerId"].to_string()
            })
            .collect()
    })
}
fn sees_partner(t: &Table) -> bool {
    t.hand_view(P1)["zones"]["hands"]["PLAYER_2"]
        .to_string()
        .contains("test.")
}

#[test]
fn paired_teams_survive_a_restart() {
    let mut t = game("paired-teams", 4, P1);
    let before = (turns(&mut t), sees_partner(&t));
    restart(&mut t);
    let after = (turns(&mut t), sees_partner(&t));
    assert_eq!(after, before, "teams after the restart");
    let over = t.engine.concede(t.session, P2).unwrap().game_over.unwrap();
    assert_eq!(over.losers, [P1, P2]);
}
#[test]
fn raid_boss_teams_survive_a_restart() {
    let mut t = game("raid-boss", 3, P1);
    let before = turns(&mut t);
    restart(&mut t);
    assert_eq!(turns(&mut t), before, "teams after the restart");
}
#[test]
fn a_restart_does_not_bring_back_who_left() {
    let mut t = game("multiplayer", 3, P1);
    t.engine.concede(t.session, P3).unwrap();
    let seat = |t: &Table| t.view()["players"][2].clone();
    assert_eq!(seat(&t)["inGame"], false, "setup {}", seat(&t));
    t.begin(RESTART, None);
    let mut told = vec![];
    for _ in 0..12 {
        let q = t.request();
        let a = live::hand::support::scripted_answer(&q);
        let r = respond(&mut t.engine, t.session, q.chooser, q.request_id, a).unwrap();
        told.extend(r.events.iter().map(|e| format!("{e:?}")));
        told.extend(r.domain_events.iter().map(|e| format!("{e:?}")));
    }
    let p3: Vec<_> = told
        .iter()
        .filter(|e| {
            e.contains("Draw { player: PlayerId(3)")
                || e.contains("PlayerLeft") && e.contains("PLAYER_3")
        })
        .collect();
    assert!(p3.is_empty(), "P3, who had left, plays again: {p3:#?}");
    assert_eq!(seat(&t)["inGame"], false);
    t.advance_to(1, "MAIN");
    assert_eq!(
        turns(&mut t),
        [
            "\"PLAYER_1\"",
            "\"PLAYER_2\"",
            "\"PLAYER_1\"",
            "\"PLAYER_2\""
        ]
    );
}
#[test]
fn short_leader_starts_at_30_with_more_than_two() {
    let two = lives(&game("short-leader", 2, P1));
    assert_eq!(two, [25, 25], "control");
    let three = lives(&game("short-leader", 3, P1));
    assert_eq!(three, [30, 30, 30], "multiplayer starting life");
}
