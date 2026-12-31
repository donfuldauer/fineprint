// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Block requirements of many attackers, the summoning sickness that a team sees, and companions
//! in a determinized fork (REQ-TURN-002, REQ-NET-002, REQ-API-004, REQ-CORE-004; CR 103.2b,
//! 302.6, 509.1c, 702.111b, 702.139a, 805.4).
#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_core::choice::ChoiceType;
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::{DeckEntry, preset};
use fineprint_core::view::Viewer;
use live::hand::support::{GREEN_2_2, ID_GREEN_2_2, def, library, scripted_answer};
use live::*;
use std::collections::BTreeMap;

/// The default answer of player 2 to the attack of `n` creatures with menace, and of one that has
/// to be blocked if `lure`, with 25 possible blockers.
fn default_block(n: i64, lure: bool) -> (Vec<ObjectId>, R) {
    let keyword = |id: &str| json!({"kind":"KEYWORD","abilityId":id.to_lowercase(),"keyword":id});
    let make = |n: i64, abilities: Value, who: Value| {
        let mut inline = json!({"cardTypes":["Creature"],"subtypes":[],
            "colors":["blue"],"power":1,"toughness":1});
        if abilities != json!([]) {
            inline["compiledAbilities"] = abilities;
        }
        json!({"op":"CREATE_TOKEN","controller":who,"count":lit(n),"inline":inline})
    };
    let mut army = vec![
        make(n, json!([keyword("HASTE"), keyword("MENACE")]), you()),
        make(25, json!([]), json!({"ref":"EACH_OPPONENT"})),
    ];
    if lure {
        let must = json!({"kind":"STATIC","abilityId":"lure","effects":[{"type":"RULE",
            "kind":"BLOCK_REQUIREMENT","attackers":{"ref":"SELF"},"perAttacker":true}]});
        army.push(make(1, json!([keyword("HASTE"), must]), you()));
    }
    let s = sorcery("test.army", Value::Null, json!(army), &[]);
    let mut t = Table::new(&[(s, 9)], 2, 6);
    t.act("test.army", None);
    let mut attacking = vec![];
    for _ in 0..60 {
        match &t.request().payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                attacking = attackers.iter().map(|a| a.0).collect();
                let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
                t.answer(R::SubmitAttackers { attacks });
            }
            ChoicePayload::DeclareBlockers { blockers } => {
                assert_eq!(blockers.len(), 25);
                return (attacking, t.request().default_on_timeout);
            }
            _ => t.step(),
        }
    }
    panic!("no block declaration");
}

// The number of states was three to the power of the creatures with menace.
#[test]
fn many_attackers_with_menace_are_no_work_without_a_requirement() {
    let (attacking, default) = default_block(18, false);
    assert_eq!(attacking.len(), 18);
    assert_eq!(default, R::SubmitBlockers { blocks: vec![] });
}
#[test]
fn attackers_that_no_requirement_names_are_no_work() {
    let (attacking, default) = default_block(18, true);
    assert_eq!(attacking.len(), 19);
    let R::SubmitBlockers { blocks } = default else {
        panic!("{default:?}")
    };
    let [(_, blocked)] = &blocks[..] else {
        panic!("{blocks:?}")
    };
    assert_eq!(blocked, &vec![attacking[18]]);
}

#[test]
fn creatures_of_the_second_team_member_are_not_shown_sick() {
    let bear = card("test.bear", "Creature", &[], "{0}", json!([]));
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(vec![bear])
            .rejected
            .is_empty()
    );
    let mut f = preset("paired-teams").unwrap();
    f.banlist_ref = None;
    f.deck.min_main = 1;
    f.deck.max_copies = 200;
    f.deck.max_main = Some(200);
    let mut c = config_with(f, vec![deck(&[("test.bear", 40)]); 4]);
    c.starting_player = Some(P1);
    let session = start(&mut engine, c, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    for p in [P1, P2] {
        while t.request().chooser != p {
            t.step();
        }
        open_action(&mut t, "test.bear");
        settle(&mut t);
    }
    let sick = |v: Value| -> Vec<(String, Value, String)> {
        v["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                (
                    o["controllerId"].to_string(),
                    o["summoningSick"].clone(),
                    o["objectId"].as_str().unwrap().into(),
                )
            })
            .collect()
    };
    t.advance_to(3, "MAIN");
    for _ in 0..30 {
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
            assert_eq!(attackers.len(), 2);
            for v in [t.view(), t.hand_view(P2), t.hand_view(P3)] {
                let s = sick(v);
                assert!(
                    s.iter().all(|x| x.1 == false),
                    "shown sick, but can attack: {s:?}"
                );
            }
            return;
        }
        t.step();
    }
    panic!("no attack");
}

const SECRET: &str = "test.secret_friend";
const OWN: &str = "test.own_friend";
fn setup(starter: PlayerId) -> (RulesEngine, MatchSessionId) {
    let friend = |id: &str| {
        let mut d = def(GREEN_2_2);
        d.card_def_id = id.into();
        d.faces[0].name = id.into();
        d.faces[0].abilities = vec![
            serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"c","keyword":"COMPANION",
            "params":{"condition":"test.condition.even_mana_values"}}))
            .unwrap(),
        ];
        d.seal().unwrap()
    };
    let mut e = RulesEngine::new();
    let mut all = library();
    all.extend([friend(SECRET), friend(OWN)]);
    assert!(e.register_card_definitions(all).rejected.is_empty());
    let mut c = cfg();
    c.format.deck.max_sideboard = 1;
    c.format.deck.max_copies = 60;
    c.format.deck.max_main = None;
    c.decks = [OWN, SECRET]
        .map(|n| {
            let mut d = deck(&[(ID_GREEN_2_2, 20)]);
            d.sideboard = vec![DeckEntry {
                card_def_id: n.into(),
                count: 1,
            }];
            d
        })
        .to_vec();
    c.starting_player = Some(starter);
    let s = start(&mut e, c, 5);
    let q = pending(&e, s).unwrap();
    assert_eq!(
        (q.chooser, q.choice_type),
        (starter, ChoiceType::PregameAction)
    );
    (e, s)
}
fn fork(e: &mut RulesEngine, s: MatchSessionId) -> MatchSessionId {
    let list = BTreeMap::from([(ID_GREEN_2_2.to_owned(), 20)]);
    e.fork_match(
        s,
        ForkOptions {
            determinize_for: Some(P1),
            fork_salt: Some(1),
            unknown_card_prior: UnknownCardPrior {
                lists: BTreeMap::from([(P2, list)]),
            },
        },
    )
    .unwrap()
}
fn designations(e: &RulesEngine, s: MatchSessionId, p: PlayerId) -> Value {
    let v = json!(e.get_player_view(s, Viewer::Player(p)).unwrap());
    v["players"][(p.get() - 1) as usize]["designations"].clone()
}
/// Answers the companion question of `p`; `take` picks the offered card.
fn choose(e: &mut RulesEngine, s: MatchSessionId, p: PlayerId, take: bool) {
    let q = pending(e, s).unwrap();
    assert_eq!((q.chooser, q.choice_type), (p, ChoiceType::PregameAction));
    let ChoicePayload::PregameAction { eligible } = &q.payload else {
        panic!("{q:?}")
    };
    assert!(!take || eligible.len() == 1, "{eligible:?}");
    let objects = if take { eligible.clone() } else { vec![] };
    respond(e, s, p, q.request_id, R::SubmitPregame { objects }).unwrap();
}
fn begins(e: &mut RulesEngine, s: MatchSessionId) {
    for _ in 0..40 {
        let q = pending(e, s).unwrap();
        if q.choice_type == ChoiceType::PriorityAction {
            return;
        }
        assert_ne!(q.choice_type, ChoiceType::PregameAction);
        respond(e, s, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
    }
    panic!("the game doesn't begin");
}

#[test]
fn a_fork_hides_the_companion_that_an_opponent_is_still_to_be_asked_for() {
    let (mut e, s) = setup(P1);
    let child = fork(&mut e, s);
    assert_eq!(designations(&e, child, P2)["companionOptions"], Value::Null);
    assert!(designations(&e, child, P1).to_string().contains(OWN));
    choose(&mut e, child, P1, true);
    assert_eq!(
        pending(&e, child).unwrap().choice_type,
        ChoiceType::MulliganDecision
    );
    begins(&mut e, child);
}

#[test]
fn a_fork_offers_nothing_to_an_opponent_who_is_being_asked_for_a_companion() {
    let (mut e, s) = setup(P2);
    let child = fork(&mut e, s);
    assert_eq!(designations(&e, child, P2)["companionOptions"], Value::Null);
    let ChoicePayload::PregameAction { eligible } = pending(&e, child).unwrap().payload else {
        panic!()
    };
    assert_eq!(eligible, vec![]);
    choose(&mut e, child, P2, false);
    choose(&mut e, child, P1, true);
    begins(&mut e, child);
    // The match itself still offers the card.
    choose(&mut e, s, P2, true);
}

#[test]
fn a_fork_keeps_a_revealed_companion() {
    for take in [true, false] {
        let (mut e, s) = setup(P2);
        choose(&mut e, s, P2, take);
        let child = fork(&mut e, s);
        let seen = json!(e.get_player_view(child, Viewer::Player(P1)).unwrap()).to_string();
        assert_eq!(seen.contains(SECRET), take, "{seen}");
        choose(&mut e, child, P1, true);
        begins(&mut e, child);
        let seen = json!(e.get_player_view(child, Viewer::Player(P1)).unwrap()).to_string();
        assert_eq!(seen.contains(SECRET), take, "{seen}");
    }
}
