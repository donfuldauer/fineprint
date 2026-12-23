// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork and the cards with a secretly chosen name (REQ-API-004, SRS 13.4;
//! CR 702.106, CR 905.4).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::{CardDefinitionDSL, ColorBitmask, LayoutBehavior};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const P3: PlayerId = PlayerId::new(3);
const HIDDEN: &str = "test.agenda_hidden";
const DOUBLE: &str = "test.agenda_double";
const SPELL: &str = "test.discard_instant";
const KEYS: [&str; 2] = ["chosenName", "chosenName2"];

fn agenda(id: &str, keyword: &str) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    d.layout = LayoutBehavior::Intrigue;
    d.color_identity = ColorBitmask::NONE;
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec!["Intrigue".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = None;
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"agenda","keyword":keyword}))
            .unwrap(),
    ];
    d.seal().unwrap()
}

/// A free instant that asks its controller for a private choice while it resolves.
fn spell() -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = SPELL.into();
    let f = &mut d.faces[0];
    f.name = SPELL.into();
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":[
            {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}))
        .unwrap(),
    ];
    d.seal().unwrap()
}

/// Three players; seat `i` puts the cards `agendas[i]` into the command zone.
fn game(
    open: bool,
    starting: Option<PlayerId>,
    agendas: [&[&str]; 3],
) -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    let mut all = library();
    all.extend([
        agenda(HIDDEN, "HIDDEN_AGENDA"),
        agenda(DOUBLE, "DOUBLE_AGENDA"),
        spell(),
    ]);
    let r = e.register_card_definitions(all);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format = preset("intrigue").unwrap();
    c.format.deck.min_main = 15;
    c.format.deck_lists_open = open;
    c.decks = agendas
        .iter()
        .map(|cards| {
            let mut d = deck(&[(ID_GREEN_2_2, 8), (SPELL, 7)]);
            let list: Vec<_> = cards.iter().map(|&id| (id, 1)).collect();
            d.sideboard = deck(&list).main;
            d
        })
        .collect();
    c.starting_player = starting;
    let s = start(&mut e, c, 3);
    (e, s)
}

/// Answers every request until `stop`. Player 2 chooses the names of `secret` in turn, the
/// others choose the last names there are.
fn advance(
    e: &mut RulesEngine,
    s: MatchSessionId,
    secret: &[&str],
    stop: impl Fn(&fineprint_core::choice::PendingChoiceRequest) -> bool,
) {
    let mut secret = secret.iter();
    let mut own = [ID_RED_3_1, ID_WHITE_1_1].into_iter().cycle();
    for _ in 0..60 {
        let q = pending(e, s).unwrap();
        if stop(&q) {
            return;
        }
        let answer = match q.choice_type {
            ChoiceType::ChooseCardName => ChoiceResponse::SubmitCardName {
                name: if q.chooser == P2 {
                    (*secret.next().unwrap()).into()
                } else {
                    own.next().unwrap().into()
                },
            },
            _ => scripted_answer(&q),
        };
        respond(e, s, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("not reached");
}

fn priority(q: &fineprint_core::choice::PendingChoiceRequest) -> bool {
    q.choice_type == ChoiceType::PriorityAction
}

/// The prior describes the whole hidden set of each opponent.
fn prior(agendas: &[(&str, u32)]) -> UnknownCardPrior {
    let mut list = BTreeMap::from([(ID_GREEN_2_2.to_owned(), 8), (SPELL.to_owned(), 7)]);
    list.extend(agendas.iter().map(|&(id, n)| (id.to_owned(), n)));
    UnknownCardPrior {
        lists: BTreeMap::from([(P2, list.clone()), (P3, list)]),
    }
}

fn options(salt: u64) -> ForkOptions {
    ForkOptions {
        determinize_for: Some(P1),
        fork_salt: Some(salt),
        unknown_card_prior: prior(&[(HIDDEN, 1), (DOUBLE, 1)]),
    }
}

fn fork(e: &mut RulesEngine, s: MatchSessionId, salt: u64) -> MatchSessionId {
    e.fork_match(s, options(salt)).expect("fork")
}

/// The command objects of `player`, as the engine knows them.
fn command(e: &RulesEngine, s: MatchSessionId, player: &str) -> Vec<Value> {
    let v = e.get_omniscient_state(s).unwrap();
    let mine = v.zones.command.iter().filter(|o| o.owner_id == player);
    mine.map(|o| json!(o)).collect()
}

fn names(object: &Value) -> Vec<String> {
    KEYS.iter()
        .filter_map(|&key| object["memory"][key]["value"].as_str().map(str::to_owned))
        .collect()
}

/// REQ-API-004, SRS 13.4, CR 702.106b: two games that differ only in the name player 2 chose
/// secretly fork to the same bytes, at a decision boundary and inside an action.
#[test]
fn req_api_004_fork_does_not_carry_a_secret_name() {
    for inside in [false, true] {
        let forks = [ID_BLUE_1_3, ID_WHITE_1_1].map(|name| {
            let (mut e, s) = game(true, Some(P1), [&[HIDDEN], &[HIDDEN], &[]]);
            advance(&mut e, s, &[name], priority);
            if inside {
                let q = pending(&e, s).unwrap();
                let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
                    panic!("{q:?}")
                };
                let cast = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                    .expect("a free instant")
                    .clone();
                respond(&mut e, s, P1, q.request_id, cast).unwrap();
                advance(&mut e, s, &[], |q| {
                    q.choice_type == ChoiceType::SelectObjectsFromZone
                });
            }
            assert_eq!(names(&command(&e, s, "PLAYER_2")[0]), [name]);
            let parent = bytes(&e, s);
            let mut out = vec![];
            for salt in 0..4 {
                let child = fork(&mut e, s, salt);
                assert_eq!(
                    pending(&e, child).unwrap().choice_type,
                    pending(&e, s).unwrap().choice_type
                );
                // What player 1 chose is preserved.
                assert_eq!(command(&e, child, "PLAYER_1"), command(&e, s, "PLAYER_1"));
                let theirs = command(&e, child, "PLAYER_2");
                assert_eq!(names(&theirs[0]).len(), 1);
                out.push((theirs, bytes(&e, child)));
                advance(&mut e, child, &[], |q| q.chooser == P2 && priority(q));
                out.push((command(&e, child, "PLAYER_2"), bytes(&e, child)));
            }
            assert_eq!(bytes(&e, s), parent);
            out
        });
        assert_eq!(forks[0], forks[1], "inside an action: {inside}");
    }
}

/// REQ-API-004, CR 702.106f: the fork does not tell how many names were chosen. Their number
/// is that of the sampled card.
#[test]
fn req_api_004_fork_hides_how_many_names_were_chosen() {
    let forks = [HIDDEN, DOUBLE].map(|card| {
        let (mut e, s) = game(false, Some(P1), [&[], &[card], &[]]);
        advance(&mut e, s, &[ID_BLUE_1_3, ID_RED_3_1], priority);
        (0..12)
            .map(|salt| {
                let child = fork(&mut e, s, salt);
                let object = command(&e, child, "PLAYER_2").remove(0);
                let chosen = names(&object);
                assert_eq!(chosen.len(), 1 + usize::from(object["cardDefId"] == DOUBLE));
                assert!(chosen.len() < 2 || chosen[0] != chosen[1]);
                (object["cardDefId"].clone(), chosen)
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(forks[0], forks[1]);
    for card in [HIDDEN, DOUBLE] {
        assert!(forks[0].iter().any(|(id, _)| id == card), "{forks:?}");
    }
}

/// REQ-API-004, CR 905.4, CR 905.4a: a face-down command object is always such a card, and
/// these cards are never in a hand or a library. The owner can still turn it face up.
#[test]
fn req_api_004_fork_keeps_agendas_apart_from_the_deck() {
    for open in [true, false] {
        let (mut e, s) = game(open, Some(P1), [&[], &[HIDDEN], &[DOUBLE]]);
        advance(&mut e, s, &[ID_BLUE_1_3], priority);
        for salt in 0..8 {
            let child = fork(&mut e, s, salt);
            let v = e.get_omniscient_state(child).unwrap();
            for p in ["PLAYER_2", "PLAYER_3"] {
                let card = command(&e, child, p)[0]["cardDefId"].clone();
                assert!(card == HIDDEN || card == DOUBLE, "{card}");
                let mut deck = v.zones.hands[p].iter().chain(&v.zones.libraries[p]);
                assert!(deck.all(|o| {
                    let id = o.card_def_id.as_deref();
                    id == Some(ID_GREEN_2_2) || id == Some(SPELL)
                }));
            }
            advance(&mut e, child, &[], |q| q.chooser == P2 && priority(q));
            let hidden = command(&e, child, "PLAYER_2").remove(0);
            let q = pending(&e, child).unwrap();
            let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
                panic!("{q:?}")
            };
            let turn = actions
                .iter()
                .find(|a| {
                    matches!(a, ChoiceResponse::SpecialAction { kind, .. }
                        if kind == "TURN_INTRIGUE_FACE_UP")
                })
                .expect("the card can be turned face up")
                .clone();
            respond(&mut e, child, P2, q.request_id, turn).unwrap();
            let v = e.get_player_view(child, Viewer::Player(P1)).unwrap();
            let shown = v.zones.command.iter().find(|o| o.owner_id == "PLAYER_2");
            let shown = json!(shown.unwrap());
            assert_eq!(shown["cardDefId"], hidden["cardDefId"]);
            assert_eq!(names(&shown), names(&hidden));
        }
    }
}

/// REQ-API-004: a prior that holds no such card can't explain a face-down command object.
#[test]
fn req_api_004_prior_without_agendas_is_too_small() {
    let (mut e, s) = game(false, Some(P1), [&[], &[HIDDEN], &[]]);
    advance(&mut e, s, &[ID_BLUE_1_3], priority);
    let parent = bytes(&e, s);
    let mut opts = options(0);
    opts.unknown_card_prior = prior(&[]);
    let list = opts.unknown_card_prior.lists.get_mut(&P2).unwrap();
    list.insert(ID_GREEN_2_2.into(), 60);
    assert!(e.fork_match(s, opts).is_err());
    assert_eq!(bytes(&e, s), parent);
}

/// REQ-API-004, CR 905.4, CR 702.106a: a fork taken while a name is being chosen waits for the
/// same choice, keeps the viewer's names and the starting player, and plays on after a save.
#[test]
fn req_api_004_fork_resumes_at_a_secret_name_choice() {
    let seats: [[&[&str]; 3]; 4] = [
        [&[HIDDEN], &[], &[]],
        [&[HIDDEN], &[HIDDEN], &[HIDDEN]],
        [&[DOUBLE, HIDDEN], &[DOUBLE, HIDDEN], &[HIDDEN]],
        [&[], &[HIDDEN, DOUBLE], &[DOUBLE]],
    ];
    let decision = |q: &fineprint_core::choice::PendingChoiceRequest| {
        (q.chooser, q.choice_type, q.reason.source)
    };
    for agendas in seats {
        for (open, starting) in [(true, None), (true, Some(P3)), (false, None)] {
            let (mut e, s) = game(open, starting, agendas);
            for salt in 0..20 {
                let q = pending(&e, s).unwrap();
                if q.choice_type != ChoiceType::ChooseCardName {
                    break;
                }
                let child = fork(&mut e, s, salt);
                let r = pending(&e, child).unwrap();
                assert_eq!(decision(&r), decision(&q), "{agendas:?} {open}");
                let saved = bytes(&e, child);
                let child = e.deserialize_state(&saved).unwrap();
                assert_eq!(bytes(&e, child), saved);
                let own = |e: &RulesEngine, s| {
                    let cards = command(e, s, "PLAYER_1");
                    cards.iter().map(names).collect::<Vec<_>>()
                };
                assert_eq!(own(&e, child), own(&e, s));
                let again = fork(&mut e, child, salt);
                assert_eq!(decision(&pending(&e, again).unwrap()), decision(&q));
                run_until(&mut e, child, |q| {
                    q.choice_type == ChoiceType::MulliganDecision
                });
                let v = e.get_omniscient_state(child).unwrap();
                assert!(v.zones.hands.values().all(|hand| hand.len() == 7));
                assert!(command(&e, child, "PLAYER_1").len() == agendas[0].len());
                let free = [ID_RED_3_1, ID_WHITE_1_1, ID_BLUE_1_3]
                    .into_iter()
                    .find(|&n| !names_in_progress(&e, s, &q).contains(&n.to_owned()))
                    .unwrap();
                let answer = ChoiceResponse::SubmitCardName { name: free.into() };
                respond(&mut e, s, q.chooser, q.request_id, answer).unwrap();
            }
            // The first mulligan decision belongs to the starting player.
            assert_eq!(
                pending(&e, s).unwrap().choice_type,
                ChoiceType::MulliganDecision
            );
        }
    }
}

/// The names already chosen for the card that asks.
fn names_in_progress(
    e: &RulesEngine,
    s: MatchSessionId,
    q: &fineprint_core::choice::PendingChoiceRequest,
) -> Vec<String> {
    let id = format!("OBJ_{}", q.reason.source.unwrap().get());
    let v = e.get_omniscient_state(s).unwrap();
    let object = v.zones.command.iter().find(|o| o.object_id == id);
    object.map(|o| names(&json!(o))).unwrap_or_default()
}

/// REQ-API-004, CR 103.1: the fork keeps the starting player drawn before the names.
#[test]
fn req_api_004_fork_during_the_names_keeps_the_starting_player() {
    let (mut e, s) = game(true, None, [&[HIDDEN], &[], &[]]);
    let children: Vec<_> = (0..6).map(|salt| fork(&mut e, s, salt)).collect();
    let mulligan = |e: &mut RulesEngine, s| {
        run_until(e, s, |q| q.choice_type == ChoiceType::MulliganDecision);
        pending(e, s).unwrap().chooser
    };
    let first = mulligan(&mut e, s);
    for child in children {
        assert_eq!(mulligan(&mut e, child), first);
    }
}
