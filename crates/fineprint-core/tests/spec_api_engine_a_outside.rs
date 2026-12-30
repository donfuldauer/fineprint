// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Effects about cards that a player owns outside the game (REQ-ZONE-001, REQ-DSL-015,
//! REQ-CORE-004, REQ-CORE-006, REQ-API-004).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::choice::{AllowedValues, ChoiceValue};
use fineprint_core::view::Viewer;
use live::*;

const RELIC: &str = "test.side_relic";
const FOLIO: &str = "test.side_folio";
const FIELD: &str = "test.side_field";

/// Player 1 has a console with `abilities` on the battlefield, and four cards outside the game:
/// two relics (free artifacts), a folio (a free sorcery: gain 3 life) and a field (a land).
/// Player 2 has a relic there.
fn table(abilities: Vec<Value>) -> Table {
    table_with(abilities, false)
}
fn table_with(abilities: Vec<Value>, open: bool) -> Table {
    let cards = vec![
        console(abilities),
        card(RELIC, "Artifact", &[], "{0}", json!([])),
        sorcery(FOLIO, Value::Null, json!([gain(3)]), &[]),
        card(FIELD, "Land", &[], "", json!([])),
    ];
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.deck.max_sideboard = 10;
    config.format.starting_hand_size = 3;
    config.format.deck_lists_open |= open;
    config.starting_player = Some(P1);
    config.decks = [&[(RELIC, 2), (FOLIO, 1), (FIELD, 1)][..], &[(RELIC, 1)][..]]
        .map(|side| {
            let mut d = deck(&[(CONSOLE, 14)]);
            d.sideboard = deck(side).main;
            d
        })
        .to_vec();
    let session = start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    t.act(CONSOLE, None);
    t
}

fn take(params: Value) -> Value {
    json!([native("native.outside.take", params)])
}
fn of_kind(kind: &str) -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": kind}})
}
fn texts(t: &Table) -> Option<Vec<String>> {
    match t.request().payload {
        ChoicePayload::ChooseOptionOrValue {
            allowed: AllowedValues::Texts(texts),
            ..
        } => Some(texts),
        _ => None,
    }
}
/// Passes until a list of texts is offered.
fn offered(t: &mut Table) -> Vec<String> {
    for _ in 0..20 {
        if let Some(texts) = texts(t) {
            return texts;
        }
        t.step();
    }
    panic!("no list");
}
/// Chooses the entry about `name`.
fn choose(t: &mut Table, name: &str) {
    let list = offered(t);
    let text = list
        .iter()
        .find(|text| text.contains(name))
        .unwrap_or_else(|| panic!("{name}: {list:?}"));
    t.answer(R::SubmitChoiceValue {
        value: ChoiceValue::Text(text.clone()),
    });
}
/// What `viewer` sees, as text.
fn seen(t: &Table, viewer: Viewer) -> String {
    let view = t.engine.get_player_view(t.session, viewer).unwrap();
    serde_json::to_string(&view).unwrap()
}

/// REQ-ZONE-001, CR 400.11a: a matching card comes from outside the game into the hand, is shown
/// to everybody, and is no longer outside the game. Every copy of the match goes on alike.
#[test]
fn req_zone_001_a_revealed_card_leaves_the_sideboard() {
    let mut t = table(vec![button(
        "go",
        take(json!({"filter": of_kind("Artifact"), "reveal": true})),
    )]);
    open_action(&mut t, "go");
    let list = offered(&mut t);
    assert_eq!(
        list,
        [
            "Decline".to_owned(),
            format!("1. {RELIC} [{RELIC}]"),
            format!("2. {RELIC} [{RELIC}]")
        ]
    );
    let (_, counts) = outcome(&mut t, &|t: &mut Table| {
        choose(t, RELIC);
        settle(t);
        let after_one = (t.count("hands", RELIC), t.seen_in_hand(P2, P1, RELIC));
        open_action(t, "go");
        let left = offered(t).len();
        choose(t, RELIC);
        settle(t);
        // Nothing matches any more, so nothing is asked.
        open_action(t, "go");
        settle(t);
        (after_one, left, t.count("hands", RELIC))
    });
    assert_eq!(counts, ((1, 1), 2, 2));
}

/// REQ-CORE-004: nobody else learns what is outside the game, what was offered, or which card
/// was taken if it was not revealed.
#[test]
fn req_core_004_an_unrevealed_card_stays_secret() {
    let mut t = table(vec![button("go", take(json!({"mandatory": true})))]);
    open_action(&mut t, "go");
    let list = offered(&mut t);
    assert_eq!(list.len(), 4, "every card and no way out: {list:?}");
    assert!(t.request().hidden);
    let silent = |t: &Table| {
        for viewer in [Viewer::Player(P2), Viewer::Spectator] {
            let text = seen(t, viewer);
            assert!(![RELIC, FOLIO, FIELD].iter().any(|n| text.contains(n)));
        }
    };
    silent(&t);
    choose(&mut t, FOLIO);
    settle(&mut t);
    assert_eq!(t.count("hands", FOLIO), 1);
    silent(&t);
    // A determinized fork of the opponent has no idea of these cards either.
    let fork = t.fork(Some(P2), &[(CONSOLE, 15)]);
    within(&mut t, fork, |t| {
        assert_eq!(t.count("hands", FOLIO), 0);
        open_action(t, "go");
        settle(t);
        assert!(texts(t).is_none());
    });
}

/// REQ-CORE-004, REQ-API-004: a player who knows the deck lists knows what the sideboard had, but
/// not what was taken from it. The forks for that player don't tell, and have a card that could
/// have been taken.
#[test]
fn req_api_004_forks_do_not_tell_an_unrevealed_sideboard_card() {
    let pool = [RELIC, FOLIO, FIELD];
    for to in ["HAND", "LIBRARY_TOP", "LIBRARY_SHUFFLED"] {
        let forks = |names: &[&str]| {
            let go = take(json!({"mandatory": true, "to": to}));
            let mut t = table_with(vec![button("go", go)], true);
            for name in names {
                open_action(&mut t, "go");
                choose(&mut t, name);
                settle(&mut t);
            }
            let counts =
                |t: &Table| pool.map(|name| t.count("hands", name) + t.count("libraries", name));
            assert_eq!(counts(&t).iter().sum::<usize>(), names.len());
            let mut all = Vec::new();
            for salt in 0..12 {
                let options = fineprint_core::api::ForkOptions {
                    determinize_for: Some(P2),
                    fork_salt: Some(salt),
                    ..Default::default()
                };
                let fork = t.engine.fork_match(t.session, options).unwrap();
                all.push(within(&mut t, fork, |t| counts(t)));
            }
            all
        };
        let one = forks(&[FOLIO]);
        assert_eq!(one, forks(&[FIELD]), "{to}");
        assert_eq!(one, forks(&[RELIC]), "{to}");
        assert!(one.iter().all(|n| n.iter().sum::<usize>() == 1), "{one:?}");
        let kinds: std::collections::BTreeSet<_> = one.iter().collect();
        assert!(kinds.len() > 1, "{one:?}");
        let two = forks(&[FOLIO, RELIC]);
        assert_eq!(two, forks(&[RELIC, FIELD]), "{to}");
        // There is one folio and one field.
        assert!(
            two.iter()
                .all(|n| n.iter().sum::<usize>() == 2 && n[1] < 2 && n[2] < 2)
        );
    }
}

/// REQ-ZONE-001, CR 401.4: onto the library, where only its owner knows it; and shuffled in.
#[test]
fn req_zone_001_a_card_goes_into_the_library() {
    let draw = json!([{"op": "DRAW", "player": you(), "count": lit(1)}]);
    let mut t = table(vec![
        button("top", take(json!({"to": "LIBRARY_TOP"}))),
        button(
            "mix",
            take(json!({"to": "LIBRARY_SHUFFLED", "count": lit(2)})),
        ),
        button("draw", draw),
    ]);
    open_action(&mut t, "top");
    choose(&mut t, FIELD);
    settle(&mut t);
    assert!(!seen(&t, Viewer::Player(P2)).contains(FIELD));
    let (_, drawn) = outcome(&mut t, &|t: &mut Table| {
        press(t, "draw", &[]);
        t.count("hands", FIELD)
    });
    assert_eq!(drawn, 1);
    let before = t.objects("libraries", CONSOLE).len();
    open_action(&mut t, "mix");
    choose(&mut t, RELIC);
    choose(&mut t, FOLIO);
    settle(&mut t);
    assert_eq!(t.count("libraries", RELIC), 1);
    assert_eq!(t.count("libraries", FOLIO), 1);
    assert_eq!(t.count("libraries", CONSOLE), before);
}

/// REQ-ZONE-001: a face-up card in exile can be chosen instead.
#[test]
fn req_zone_001_a_card_in_exile_can_be_chosen_instead() {
    let relics = json!({"zones": ["HAND"], "op": "AND", "conditions":
        [of_kind("Artifact"), {"pred": "OWNED_BY", "player": you()}]});
    let mut t = table(vec![
        button(
            "exile",
            json!([{"op": "MOVE", "toZone": "EXILE", "objects": relics}]),
        ),
        button(
            "go",
            take(json!({"filter": of_kind("Artifact"), "also": ["EXILE"]})),
        ),
    ]);
    press(&mut t, "exile", &[]);
    let exiled = t.count("exile", CONSOLE);
    assert!(exiled > 0);
    open_action(&mut t, "go");
    let list = offered(&mut t);
    assert_eq!(list.len(), 3 + exiled);
    assert!(list.last().unwrap().ends_with(" (exile)"));
    choose(&mut t, "(exile)");
    settle(&mut t);
    assert_eq!(t.count("hands", CONSOLE), 1);
    assert_eq!(t.count("exile", CONSOLE), exiled - 1);
}

/// REQ-DSL-015, CR 608.2d: exactly two cards with different names or none; an opponent then
/// chooses in public which one the player gets. The other one stays outside the game.
#[test]
fn req_dsl_015_an_opponent_chooses_from_the_shown_cards() {
    let mut t = table(vec![button(
        "go",
        take(
            json!({"count": lit(2), "exactly": true, "differentNames": true,
            "opponentChooses": 1}),
        ),
    )]);
    open_action(&mut t, "go");
    choose(&mut t, RELIC);
    let list = offered(&mut t);
    assert!(
        !list
            .iter()
            .any(|text| text.contains(RELIC) || text == "Decline"),
        "{list:?}"
    );
    choose(&mut t, FOLIO);
    let q = t.request();
    assert_eq!((q.chooser, q.hidden), (P2, false));
    let (_, hands) = outcome(&mut t, &|t: &mut Table| {
        choose(t, FOLIO);
        settle(t);
        (t.count("hands", FOLIO), t.count("hands", RELIC))
    });
    assert_eq!(hands, (1, 0));
    open_action(&mut t, "go");
    let relics = offered(&mut t);
    assert_eq!(relics.iter().filter(|text| text.contains(RELIC)).count(), 2);
}

/// REQ-DSL-015, CR 601.2, 305.1: the permission plays one card; declining keeps it, and it ends
/// with the turn.
#[test]
fn req_dsl_015_one_card_may_be_played_from_outside_the_game() {
    let mut t = table(vec![button(
        "go",
        json!([native("native.outside.permit", json!({}))]),
    )]);
    let using = |t: &Table| match t.request().payload {
        ChoicePayload::PriorityAction { actions, .. } => actions
            .into_iter()
            .find(|a| matches!(a, R::SpecialAction { kind, .. } if kind == "PLAY_FROM_OUTSIDE")),
        _ => None,
    };
    assert!(using(&t).is_none());
    press(&mut t, "go", &[]);
    let action = using(&t).expect("offered");
    // Declining changes nothing.
    t.answer(action.clone());
    assert_eq!(offered(&mut t).len(), 5);
    choose(&mut t, "Decline");
    assert_eq!(using(&t), Some(action.clone()));
    let play = |name: &'static str| {
        let action = action.clone();
        move |t: &mut Table| {
            t.answer(action.clone());
            choose(t, name);
            settle(t);
            assert!(using(t).is_none(), "used up");
            (
                t.life(1),
                t.count("battlefield", name),
                t.count("graveyards", name),
            )
        }
    };
    let land = plain_fork(&mut t);
    let kept = plain_fork(&mut t);
    let start = t.life(1);
    let (_, spell) = outcome(&mut t, &play(FOLIO));
    assert_eq!(spell, (start + 3, 0, 1));
    assert_eq!(within(&mut t, land, play(FIELD)), (start, 1, 0));
    within(&mut t, kept, |t| {
        t.advance_to(3, "MAIN");
        assert!(using(t).is_none(), "the permission ended with its turn");
    });
}

/// REQ-DSL-015, CR 608.2g: any number of matching cards are cast one after another without
/// paying; what is not cast stays outside the game.
#[test]
fn req_dsl_015_any_number_of_cards_is_cast_from_outside_the_game() {
    let go = json!([native(
        "native.outside.cast",
        json!({"filter": of_kind("Artifact")})
    )]);
    let mut t = table(vec![button("go", go)]);
    open_action(&mut t, "go");
    choose(&mut t, RELIC);
    let (_, relics) = outcome(&mut t, &|t: &mut Table| {
        choose(t, RELIC);
        settle(t);
        (t.count("battlefield", RELIC), t.count("exile", RELIC))
    });
    assert_eq!(relics, (2, 0));
}

/// REQ-DSL-015: a misspelled parameter is an error of the definition, not a silent effect.
#[test]
fn req_dsl_015_unknown_parameters_are_refused() {
    let mut engine = RulesEngine::new();
    let bad = [json!({"reveals": true}), json!({"to": "GRAVEYARD"})];
    for (n, params) in bad.into_iter().enumerate() {
        let id = format!("test.bad_{n}");
        let spell = sorcery(&id, Value::Null, take(params), &[]);
        engine.register_card_definitions(vec![spell]);
    }
    let faulty = engine
        .get_card_support_report()
        .into_iter()
        .filter(|r| !r.faults.is_empty())
        .count();
    assert_eq!(faulty, 2);
}
