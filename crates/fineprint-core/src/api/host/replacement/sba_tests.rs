// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Zone-change replacements of state-based moves in the live host. Synthetic cards only (R5).
use crate::api::GameOverReason;
use crate::api::host::host_tests::world;
use crate::api::host::*;
use crate::api::test_support::{P1, P2, defs};
use crate::choice::{ChoicePayload, ChoiceSession, PendingChoiceRequest, Status};
use crate::effects::EffectHost;
use crate::events::CounterTarget;
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

type Step = fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt>;

fn pass(w: &mut World, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    w.sba_pass(c)?;
    Ok(())
}

/// Runs `step` with `answers`; the questions asked and the final state.
fn run(w: World, step: Step, answers: &[ChoiceResponse]) -> (World, Vec<PendingChoiceRequest>) {
    let mut session = ChoiceSession::start(w, step).expect("starts");
    let mut asked = vec![];
    for answer in answers {
        let request = session.pending().expect("a question").clone();
        session
            .submit(request.request_id, answer.clone())
            .expect("answer");
        asked.push(request);
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question {:?}", session.pending())
    };
    (state.clone(), asked)
}

fn checked(w: World, answers: &[ChoiceResponse]) -> World {
    run(w, pass, answers).0
}

fn def(w: &mut World, id: ObjectId) -> &mut CardDefinitionDSL {
    let card = w.zones.object(id).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap()
}

/// A permanent of `p` with one card type and the given abilities; 2/2 if it is a creature.
fn permanent(w: &mut World, p: PlayerId, ty: &str, abilities: &[Value]) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
    let id = w
        .zones
        .create_object(&mut w.ids, card, p, MoveRequest::new(ZoneKind::Battlefield))
        .unwrap();
    w.permanents.enter(id, p, 1).unwrap();
    let f = &mut def(w, id).faces[0];
    f.name = format!("test.permanent_{}", card.get());
    f.supertypes.clear();
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    let stat = (ty == "Creature").then(|| serde_json::from_value(json!({"LITERAL":2})).unwrap());
    (f.power, f.toughness) = (stat.clone(), stat);
    f.abilities = abilities
        .iter()
        .map(|a| serde_json::from_value(a.clone()).unwrap())
        .collect();
    id
}

/// An otherwise empty board in player 1's turn, with cards to draw.
fn board() -> World {
    let (mut w, id) = world(5, 0);
    def(&mut w, id).faces[0].card_types = vec!["Land".into()];
    def(&mut w, id).faces[0].abilities.clear();
    w.game.set_active_player(Some(P1)).unwrap();
    w
}

fn rule(name: &str, affected: Value, op: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":name,
        "match":{"event":"ZONE_CHANGE","affected":affected,"filters":{"to":"GRAVEYARD"}},
        "replaceWith":[op]})
}
fn me() -> Value {
    json!({"ref":"SELF"})
}
fn others() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn set_to(zone: &str) -> Value {
    json!({"op":"MODIFY_EVENT","set":{"to":zone}})
}
fn exile_self() -> Value {
    json!({"op":"MOVE","objects":me(),"toZone":"EXILE"})
}
fn instead(body: &[Value]) -> Value {
    json!({"op":"INSTEAD","instructions":body})
}
fn draw() -> Value {
    json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}})
}
fn when(name: &str, event: &str, subject: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":name,
        "trigger":{"mode":"EVENT","event":{"kind":event,"subject":subject}},
        "effect":[draw()]})
}
fn both_forms() -> [Value; 2] {
    [set_to("EXILE"), instead(&[exile_self()])]
}

fn hurt(w: &mut World, id: ObjectId) {
    w.events.markers_mut().set_damage(id, 2);
}
fn card(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).unwrap().card
}
fn zone_of(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).unwrap();
    w.zones.object(id).unwrap().zone
}
fn waiting(w: &World) -> Vec<&str> {
    let mut names: Vec<_> = w
        .play
        .waiting
        .iter()
        .map(|(t, _)| t.ability_id.as_str())
        .collect();
    names.sort_unstable();
    names
}
fn pick(index: u32) -> ChoiceResponse {
    ChoiceResponse::SelectReplacement { index }
}
fn instruct(w: &mut World, source: ObjectId, i: Value) {
    let i: Instruction = serde_json::from_value(i).unwrap();
    w.instruction(
        &mut ChoiceContext::auto_default(),
        &environment::context(P1, source),
        &i,
    )
    .unwrap();
}

/// REQ-SBA-001, REQ-EVENT-001. CR 614.6, 700.4, 704.5f, 704.5g, 704.5h. Both printed forms
/// exile the creature, which leaves the battlefield without dying.
#[test]
fn req_sba_001_self_replacement_exiles_for_every_creature_death() {
    for form in both_forms() {
        for cause in 0..3 {
            let mut w = board();
            let id = permanent(
                &mut w,
                P1,
                "Creature",
                &[
                    rule("exile", me(), form.clone()),
                    when("dies", "DIES", me()),
                    when("leaves", "LEAVES_BATTLEFIELD", me()),
                ],
            );
            match cause {
                0 => hurt(&mut w, id),
                1 => {
                    w.events.markers_mut().set_damage(id, 1);
                    w.sba_env.deathtouch.insert(id);
                }
                _ => {
                    def(&mut w, id).faces[0].toughness =
                        serde_json::from_value(json!({"LITERAL":0})).unwrap()
                }
            }
            let c = card(&w, id);
            let effects = w.replacements.clone();
            let w = checked(w, &[]);
            assert_eq!(zone_of(&w, c), ZoneId::Exile);
            assert_eq!(waiting(&w), ["leaves"]);
            assert_eq!(w.replacements, effects, "nothing stays registered");
        }
    }
}

/// REQ-EVENT-001. CR 614.5, 701.8a. A DESTROY effect exiles the creature too, once.
#[test]
fn req_event_001_destroy_effect_still_exiles_once() {
    for form in [
        set_to("EXILE"),
        instead(&[exile_self()]),
        instead(&[exile_self(), draw()]),
    ] {
        let mut w = board();
        let draws = usize::from(form.to_string().contains("DRAW"));
        let id = permanent(&mut w, P1, "Creature", &[rule("exile", me(), form)]);
        let c = card(&w, id);
        instruct(&mut w, id, json!({"op":"DESTROY","objects":me()}));
        assert_eq!(zone_of(&w, c), ZoneId::Exile);
        assert_eq!(w.zones.len(ZoneId::Hand(P1)), draws);
    }
}

/// REQ-SBA-001, REQ-EVENT-001. CR 614.1, 704.5i, 704.5j, 704.5k, 704.5m, 704.5s, 704.5v.
/// Every other state-based move, replaced by an ability of the permanent itself or of another.
#[test]
fn req_sba_001_every_state_based_move_is_replaced() {
    for own in [false, true] {
        for case in ["legend", "loyalty", "world", "aura", "saga", "battle"] {
            let mut w = board();
            let everything = json!({"zones":["BATTLEFIELD"]});
            let exile = |affected| rule("exile", affected, set_to("EXILE"));
            let mine = if own { vec![exile(me())] } else { vec![] };
            if !own {
                permanent(&mut w, P2, "Artifact", &[exile(everything)]);
            }
            let ty = match case {
                "legend" => "Artifact",
                "loyalty" => "Luminary",
                "battle" => "Battle",
                _ => "Enchantment",
            };
            let id = permanent(&mut w, P1, ty, &mine);
            let mut answers = vec![];
            match case {
                "legend" => {
                    let other = permanent(&mut w, P1, ty, &[]);
                    for id in [id, other] {
                        let f = &mut def(&mut w, id).faces[0];
                        f.name = "test.legend".into();
                        f.supertypes = vec!["Legendary".into()];
                    }
                    answers.push(ChoiceResponse::SubmitObjectSelection {
                        objects: vec![other],
                    });
                }
                "world" => {
                    def(&mut w, id).faces[0].supertypes = vec!["World".into()];
                    w = checked(w, &[]);
                    let newer = permanent(&mut w, P1, ty, &[]);
                    def(&mut w, newer).faces[0].supertypes = vec!["World".into()];
                }
                "aura" => def(&mut w, id).faces[0].subtypes = vec!["Aura".into()],
                "saga" => {
                    let f = &mut def(&mut w, id).faces[0];
                    f.subtypes = vec!["Saga".into()];
                    f.abilities.push(
                        serde_json::from_value(json!({
                            "kind":"TRIGGERED","abilityId":"one",
                            "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT",
                                "subject":me(),"filters":{"chapter":1}}},
                            "effect":[draw()]
                        }))
                        .unwrap(),
                    );
                    w.execute_one(GameEvent::AddCounters {
                        target: CounterTarget::Object(id),
                        kind: "lore".into(),
                        amount: 1,
                    })
                    .unwrap();
                    w.play.waiting.clear();
                }
                _ => {}
            }
            let c = card(&w, id);
            let w = checked(w, &answers);
            assert_eq!(zone_of(&w, c), ZoneId::Exile, "{case}, own: {own}");
        }
    }
}

/// REQ-SBA-001. CR 111.6, 603.10a, 604.2, 614.4, 700.4, 704.3, 704.8. The source, a token and a
/// creature of the other player leave in one event; the source's ability applies to all, and
/// each leaving creature sees the others.
#[test]
fn req_sba_001_wipe_is_one_event_with_look_back() {
    let mut w = board();
    let watch = || when("sees", "LEAVES_BATTLEFIELD", others());
    let source = permanent(
        &mut w,
        P1,
        "Creature",
        &[
            rule("exile", others(), set_to("EXILE")),
            watch(),
            when("dies", "DIES", others()),
        ],
    );
    let token = permanent(&mut w, P1, "Creature", &[]);
    let other = permanent(&mut w, P2, "Creature", &[watch()]);
    let marked = card(&w, token);
    w.events.markers_mut().mark_token(marked);
    for id in [source, token, other] {
        hurt(&mut w, id);
    }
    let cards = [source, token, other].map(|id| card(&w, id));
    let mark = w.events.log().len();
    let w = checked(w, &[]);
    let batches = w.events.log().batches_since(mark as u64);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].events.len(), 3);
    for c in cards {
        assert_eq!(zone_of(&w, c), ZoneId::Exile);
    }
    assert_eq!(waiting(&w), ["sees"; 6]);
    // CR 704.5d. The token ceases to exist at the next check.
    let w = checked(w, &[]);
    assert!(w.zones.object_of_card(marked).is_none());
}

/// REQ-SBA-001. CR 614.4, 614.6. An "instead" body that moves its own source does so in the one
/// event, also when the source dies with the creature the ability is about.
#[test]
fn req_sba_001_instead_joins_the_event() {
    let mut w = board();
    let source = permanent(
        &mut w,
        P1,
        "Creature",
        &[rule("swap", others(), instead(&[exile_self()]))],
    );
    let other = permanent(&mut w, P1, "Creature", &[]);
    for id in [source, other] {
        hurt(&mut w, id);
    }
    let cards = [source, other].map(|id| card(&w, id));
    let mark = w.events.log().len();
    let w = checked(w, &[]);
    assert_eq!(w.events.log().len(), mark + 1);
    assert_eq!(zone_of(&w, cards[0]), ZoneId::Exile);
    // The other creature's death was replaced: it stays, still damaged.
    assert_eq!(zone_of(&w, cards[1]), ZoneId::Battlefield);
}

/// REQ-EVENT-001. CR 101.4, 616.1, 616.1f. The controller of each creature orders the abilities,
/// the active player first, then ascending ids. The one not chosen no longer applies.
#[test]
fn req_event_001_order_is_chosen_in_apnap_order() {
    let mut w = board();
    let abilities = [
        rule("exile", me(), set_to("EXILE")),
        rule("hand", me(), set_to("HAND")),
    ];
    w.game.set_active_player(Some(P2)).unwrap();
    let ids = [P1, P2, P2].map(|p| permanent(&mut w, p, "Creature", &abilities));
    for id in ids {
        hurt(&mut w, id);
    }
    let cards = ids.map(|id| card(&w, id));
    let before = w.clone();
    let session = ChoiceSession::start(w, pass as Step).unwrap();
    assert!(session.pending().is_some());
    let (w, asked) = run(before, pass, &[pick(0), pick(1), pick(1)]);
    let choosers: Vec<_> = asked.iter().map(|r| r.chooser).collect();
    assert_eq!(choosers, [P2, P2, P1]);
    let ChoicePayload::ChooseReplacementEffect { effects, .. } = &asked[0].payload else {
        panic!("{:?}", asked[0].payload)
    };
    let id = ids[1].get();
    assert_eq!(*effects, [format!("{id}:exile"), format!("{id}:hand")]);
    assert_eq!(zone_of(&w, cards[1]), ZoneId::Exile);
    assert_eq!(zone_of(&w, cards[2]), ZoneId::Hand(P2));
    assert_eq!(zone_of(&w, cards[0]), ZoneId::Hand(P1));
}

/// REQ-EVENT-001. CR 614.5, 616.1f. An optional ability is asked once and may be declined; a
/// second ability then still applies to the event.
#[test]
fn req_event_001_optional_replacement_may_be_declined() {
    for (yes, second, zone) in [
        (true, false, ZoneId::Exile),
        (false, false, ZoneId::Graveyard(P1)),
        (false, true, ZoneId::Hand(P1)),
    ] {
        let mut w = board();
        let mut optional = rule("may", me(), set_to("EXILE"));
        optional["optional"] = json!(true);
        let mut abilities = vec![optional];
        let mut answers = vec![if yes {
            ChoiceResponse::Yes
        } else {
            ChoiceResponse::No
        }];
        if second {
            abilities.push(rule("hand", me(), set_to("HAND")));
            answers.insert(0, pick(0));
        }
        let id = permanent(&mut w, P1, "Creature", &abilities);
        hurt(&mut w, id);
        let c = card(&w, id);
        assert_eq!(zone_of(&checked(w, &answers), c), zone);
    }
}

/// REQ-EVENT-001, REQ-API-001. CR 121.7, 400.7j, 608.2h, 614.6. What a body does besides the
/// move follows the event, once for each creature, wherever the move stands in the body.
#[test]
fn req_event_001_extra_actions_follow_the_event_once() {
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}});
    for body in [
        [exile_self(), draw(), gain.clone()],
        [draw(), exile_self(), gain],
    ] {
        let mut w = board();
        let ability = rule("exile", me(), instead(&body));
        let ids =
            [P1, P1].map(|p| permanent(&mut w, p, "Creature", std::slice::from_ref(&ability)));
        for id in ids {
            hurt(&mut w, id);
        }
        let cards = ids.map(|id| card(&w, id));
        let mark = w.events.log().len();
        let w = checked(w, &[]);
        assert_eq!(w.events.log().batches()[mark].events.len(), 2);
        for c in cards {
            assert_eq!(zone_of(&w, c), ZoneId::Exile);
        }
        assert_eq!(w.zones.len(ZoneId::Hand(P1)), 2);
        assert_eq!(w.game.player(P1).unwrap().life(), 22);
        let w = checked(w, &[]);
        assert_eq!(w.zones.len(ZoneId::Hand(P1)), 2);
    }
}

/// REQ-EVENT-001. CR 400.7j. After the move the body finds the card in exile.
#[test]
fn req_event_001_extra_actions_find_the_moved_source() {
    let mark = json!({"op":"PUT_COUNTERS","objects":me(),"kind":"time","count":{"LITERAL":2}});
    for (body, counters) in [([exile_self(), mark.clone()], 2), ([mark, exile_self()], 0)] {
        let mut w = board();
        let id = permanent(
            &mut w,
            P1,
            "Creature",
            &[rule("exile", me(), instead(&body))],
        );
        hurt(&mut w, id);
        let c = card(&w, id);
        let w = checked(w, &[]);
        assert_eq!(zone_of(&w, c), ZoneId::Exile);
        let id = w.zones.object_of_card(c).unwrap();
        assert_eq!(w.events.markers().counter(id, "time"), counters);
    }
}

/// REQ-API-001, REQ-CORE-001. A choice inside a body leaves the whole pass undone while it is
/// open, and the pass gives the same result when it runs again.
#[test]
fn req_api_001_pending_body_choice_restores_the_pass() {
    let body = [
        exile_self(),
        json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[draw()]}),
    ];
    let mut w = board();
    let id = permanent(
        &mut w,
        P1,
        "Creature",
        &[rule("exile", me(), instead(&body))],
    );
    hurt(&mut w, id);
    let c = card(&w, id);
    let seen = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&seen);
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let result = pass(w, c);
        if result.is_err() {
            *sink.lock().unwrap() = Some(w.clone());
        }
        result
    })
    .unwrap();
    let request = session.pending().expect("the MAY").request_id;
    let open = seen.lock().unwrap().clone().expect("interrupted");
    assert_eq!(open.zones.object_of_card(c), Some(id));
    assert_eq!(open.events.markers().damage(id), 2);
    assert!(open.play.hooks.replacing.is_empty());
    session.submit(request, ChoiceResponse::Yes).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("one question")
    };
    assert_eq!(zone_of(state, c), ZoneId::Exile);
    assert_eq!(state.zones.len(ZoneId::Hand(P1)), 1);
}

/// REQ-SBA-001. CR 104.4b, 614.5, 704.3. A replaced action that changes nothing is performed
/// again and again: the mandatory loop is a draw.
#[test]
fn req_sba_001_endless_replacement_is_a_draw() {
    let tap = json!({"op":"TAP_OR_UNTAP","objects":me(),"action":"TAP"});
    for op in [json!({"op":"SKIP"}), instead(&[tap])] {
        let mut w = board();
        let id = permanent(&mut w, P1, "Creature", &[]);
        let fineprint_dsl::ability::AbilityAST::Replacement(stay) =
            serde_json::from_value(rule("stay", me(), op)).unwrap()
        else {
            unreachable!()
        };
        w.play.injected_replacements.push((id, P1, stay));
        hurt(&mut w, id);
        let (w, _) = run(
            w,
            |w, c| crate::turn::settle_before_priority(w, c).map(|_| ()),
            &[],
        );
        assert!(w.permanents.get(id).is_some());
        assert_eq!(w.game_over.unwrap().reason, GameOverReason::Draw);
    }
}

/// Attaches an Aura with umbra armor to `host`.
fn attach_armor(w: &mut World, host: ObjectId) -> ObjectId {
    let umbra = json!({"kind":"KEYWORD","abilityId":"armor","keyword":"UMBRA_ARMOR"});
    let enchant = json!({"kind":"KEYWORD","abilityId":"enchant","keyword":"ENCHANT",
        "params":{"object":{"pred":"IS_CREATURE","zones":["BATTLEFIELD"]}}});
    let aura = permanent(w, P1, "Enchantment", &[umbra, enchant]);
    def(w, aura).faces[0].subtypes = vec!["Aura".into()];
    w.execute_one(GameEvent::Attach {
        attachment: aura,
        target: AttachTarget::Permanent(host),
    })
    .unwrap();
    aura
}
/// The three forms of a redirect, the last one injected; a body also draws a card.
fn redirected(w: &mut World, form: usize) -> ObjectId {
    let ops = [
        set_to("EXILE"),
        instead(&[exile_self(), draw()]),
        json!({"op":"SKIP"}),
    ];
    let ability = rule("away", me(), ops[form].clone());
    if form < 2 {
        return permanent(w, P1, "Creature", &[ability]);
    }
    let id = permanent(w, P1, "Creature", &[]);
    let fineprint_dsl::ability::AbilityAST::Replacement(skip) =
        serde_json::from_value(ability).unwrap()
    else {
        unreachable!()
    };
    w.play.injected_replacements.push((id, P1, skip));
    id
}
/// REQ-CORE-001, REQ-DSL-010. CR 506.4, 509.1h. Ordinary removal
/// retains marked damage, tap state and the attacker's blocked status.
#[test]
fn req_dsl_010_withdraw_preserves_damage_and_tap_status() {
    use crate::permanent::{AttackState, AttackTarget};
    let mut w = board();
    let attacker = permanent(&mut w, P1, "Creature", &[]);
    let blocker = permanent(&mut w, P2, "Creature", &[]);
    w.permanents
        .set_attack(
            attacker,
            AttackState::Attacking(Some(AttackTarget::Player(P2))),
        )
        .unwrap();
    w.permanents.set_blocking(blocker, &[attacker]).unwrap();
    w.permanents.set_blocked(attacker, true).unwrap();
    for id in [blocker, attacker] {
        w.permanents.set_tapped(id, true).unwrap();
        w.events.markers_mut().set_damage(id, 1);
        instruct(
            &mut w,
            id,
            json!({"op":"REMOVE_FROM_COMBAT","objects":me()}),
        );
        let permanent = w.permanents.get(id).unwrap();
        assert_eq!(permanent.combat().attack, AttackState::NotAttacking);
        assert!(permanent.combat().blocking.is_empty());
        assert!(permanent.combat().removed_from_combat);
        assert_eq!(w.events.markers().damage(id), 1);
        assert!(permanent.status().tapped);
        if id == blocker {
            assert!(w.permanents.get(attacker).unwrap().combat().blocked);
        }
    }
}

fn regenerate(w: &mut World, id: ObjectId) {
    instruct(w, id, json!({"op":"REGENERATE","objects":me()}));
}
fn destroy() -> Value {
    json!({"op":"DESTROY","objects":me()})
}

/// REQ-EVENT-001. CR 614.8, 616.1g, 701.8a, 701.8c. A DESTROY effect: the shield, the Aura or the
/// shield counter is used once, the creature stays and no body runs. The next one is redirected.
#[test]
fn req_event_001_replaced_destruction_by_an_effect_is_not_redirected() {
    for form in 0..3 {
        for saver in ["regeneration", "armor", "counter"] {
            let mut w = board();
            let id = redirected(&mut w, form);
            let c = card(&w, id);
            let mut aura = None;
            match saver {
                "regeneration" => regenerate(&mut w, id),
                "armor" => {
                    let a = attach_armor(&mut w, id);
                    aura = Some(card(&w, a));
                }
                _ => instruct(
                    &mut w,
                    id,
                    json!({"op":"PUT_COUNTERS","objects":me(),"kind":"shield","count":{"LITERAL":1}}),
                ),
            }
            w.events.markers_mut().set_damage(id, 1);
            instruct(&mut w, id, destroy());
            let p = w.permanents.get(id).expect("stays");
            assert_eq!(p.status().tapped, saver == "regeneration", "{form} {saver}");
            assert_eq!(w.events.markers().damage(id), i64::from(saver == "counter"));
            assert_eq!(w.events.markers().counter(id, "shield"), 0);
            assert_eq!(w.zones.len(ZoneId::Hand(P1)), 0);
            if let Some(aura) = aura {
                assert_eq!(zone_of(&w, aura), ZoneId::Graveyard(P1));
            }
            instruct(&mut w, id, destroy());
            let zone = if form == 2 {
                ZoneId::Battlefield
            } else {
                ZoneId::Exile
            };
            assert_eq!(zone_of(&w, c), zone, "{form} {saver}");
            assert_eq!(w.zones.len(ZoneId::Hand(P1)), usize::from(form == 1));
        }
    }
}

/// REQ-EVENT-001. CR 614.5, 701.8b, 701.19c, 704.5f. What the shield does not replace is still
/// redirected, once: a destruction without regeneration, another object's shield, and moves that
/// destroy nothing.
#[test]
fn req_event_001_only_a_replaced_destruction_keeps_the_redirect_away() {
    for form in 0..2 {
        for case in ["cannot", "other", "sacrifice", "toughness"] {
            let mut w = board();
            let id = redirected(&mut w, form);
            let other = permanent(&mut w, P1, "Creature", &[]);
            let c = card(&w, id);
            regenerate(&mut w, if case == "other" { other } else { id });
            match case {
                "cannot" => instruct(
                    &mut w,
                    id,
                    json!({"op":"DESTROY","objects":me(),"noRegeneration":true}),
                ),
                "other" => instruct(&mut w, id, destroy()),
                "sacrifice" => w
                    .emit(
                        &mut ChoiceContext::auto_default(),
                        EventBatch::from_events(vec![GameEvent::ZoneChange {
                            object: id,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause: ZoneChangeCause::Sacrifice,
                        }]),
                    )
                    .map(|_| ())
                    .unwrap(),
                _ => {
                    def(&mut w, id).faces[0].toughness =
                        serde_json::from_value(json!({"LITERAL":0})).unwrap();
                    w = checked(w, &[]);
                }
            }
            assert_eq!(zone_of(&w, c), ZoneId::Exile, "{form} {case}");
            assert_eq!(w.zones.len(ZoneId::Hand(P1)), form);
            assert!(!w.permanents.get(other).unwrap().status().tapped);
        }
    }
}

/// REQ-EVENT-001. CR 608.2f, 614.6, 616.1g. Several creatures destroyed at once: each one is
/// saved or redirected on its own.
#[test]
fn req_event_001_each_destroyed_creature_is_judged_on_its_own() {
    for form in 0..2 {
        let mut w = board();
        let ids = [0; 4].map(|_| redirected(&mut w, form));
        regenerate(&mut w, ids[1]);
        attach_armor(&mut w, ids[2]);
        let cards = ids.map(|id| card(&w, id));
        instruct(&mut w, ids[0], json!({"op":"DESTROY","objects":others()}));
        let zones = cards.map(|c| zone_of(&w, c));
        assert_eq!(
            zones,
            [
                ZoneId::Exile,
                ZoneId::Battlefield,
                ZoneId::Battlefield,
                ZoneId::Exile
            ]
        );
        assert_eq!(w.zones.len(ZoneId::Hand(P1)), 2 * form);
    }
}

/// REQ-EVENT-001. CR 614.5, 616.1. A one-use effect that could cover either of two destroyed
/// creatures keeps no redirect away: which one it covers is only known in the bus.
#[test]
fn req_event_001_a_shared_shield_suppresses_no_redirect() {
    use crate::replacement::{
        Action, BusEventKind, EventMatcher, ReplacementEffect, Shield as Limit,
    };
    let mut w = board();
    let ids = [0; 2].map(|_| redirected(&mut w, 1));
    let matcher = EventMatcher {
        cause: Some(ZoneChangeCause::Destroy),
        ..EventMatcher::new(BusEventKind::ZoneChange)
    };
    let shared = ReplacementEffect::new(w.game.issue_effect_id().unwrap(), matcher, Action::Skip)
        .with_shield(Limit::Uses(1));
    w.replacements.add(shared).unwrap();
    let cards = ids.map(|id| card(&w, id));
    instruct(&mut w, ids[0], json!({"op":"DESTROY","objects":others()}));
    assert_eq!(cards.map(|c| zone_of(&w, c)), [ZoneId::Exile; 2]);
}

/// REQ-EVENT-001. CR 614.8, 616.1g, 701.8a, 701.8c. A replaced destruction contains no move, so
/// the move's replacement, extra actions included, does nothing.
#[test]
fn req_event_001_destruction_replacement_comes_first() {
    for form in [set_to("EXILE"), instead(&[exile_self(), draw()])] {
        for armor in [false, true] {
            let mut w = board();
            let id = permanent(&mut w, P1, "Creature", &[rule("exile", me(), form.clone())]);
            let mut aura = None;
            if armor {
                let a = attach_armor(&mut w, id);
                aura = Some(card(&w, a));
            } else {
                regenerate(&mut w, id);
            }
            hurt(&mut w, id);
            let w = checked(w, &[]);
            assert!(w.permanents.get(id).is_some(), "armor: {armor}");
            assert_eq!(w.events.markers().damage(id), 0);
            assert_eq!(w.zones.len(ZoneId::Hand(P1)), 0);
            if let Some(aura) = aura {
                assert_eq!(zone_of(&w, aura), ZoneId::Graveyard(P1));
            }
        }
    }
}

/// REQ-EVENT-001, REQ-FMT-002. CR 903.9a, 903.9b. A leader redirected to exile can return at the
/// next check; one redirected to its owner's hand can go to the command zone instead.
#[test]
fn req_fmt_002_redirected_leader_returns() {
    for (to, zone) in [("EXILE", ZoneId::Exile), ("HAND", ZoneId::Command)] {
        let mut w = board();
        let id = permanent(&mut w, P1, "Creature", &[rule("away", me(), set_to(to))]);
        let c = card(&w, id);
        w.format = Arc::new(crate::format::leader());
        w.play.command.leaders.insert(c, P1);
        hurt(&mut w, id);
        let answers = vec![ChoiceResponse::Yes; usize::from(to == "HAND")];
        let w = checked(w, &answers);
        assert_eq!(zone_of(&w, c), zone);
        if to == "EXILE" {
            assert_eq!(
                zone_of(&checked(w, &[ChoiceResponse::Yes]), c),
                ZoneId::Command
            );
        }
    }
}

/// REQ-EVENT-001, REQ-FMT-002. CR 903.9b, 903.9c. Each leader that is a component of a merged
/// permanent is offered its own return from a state-based move.
#[test]
fn req_fmt_002_merged_leader_returns_from_state_based_move() {
    for yes in [false, true] {
        let (mut w, _) = world(5, 1);
        let id = permanent(
            &mut w,
            P1,
            "Creature",
            &[rule("away", me(), set_to("HAND"))],
        );
        let other = w.zones.contents(ZoneId::Hand(P1))[0];
        let (a, b) = (card(&w, id), card(&w, other));
        w.zones.fold_component(other).unwrap();
        w.permanents.get_mut(id).unwrap().components = vec![a, b];
        w.play.command.leaders.insert(b, P1);
        w.format = Arc::new(crate::format::leader());
        hurt(&mut w, id);
        let answer = if yes {
            ChoiceResponse::Yes
        } else {
            ChoiceResponse::No
        };
        let w = checked(w, &[answer]);
        let returned = if yes {
            ZoneId::Command
        } else {
            ZoneId::Hand(P1)
        };
        assert_eq!(
            (zone_of(&w, a), zone_of(&w, b)),
            (ZoneId::Hand(P1), returned)
        );
    }
}

/// REQ-CORE-001, REQ-SBA-001. Without a matching ability nothing changes: no question, no
/// effect left behind, and an idle pass is not performed.
#[test]
fn req_core_001_unrelated_abilities_change_nothing() {
    let mut w = board();
    let library = json!({"zones":["LIBRARY"]});
    permanent(
        &mut w,
        P1,
        "Creature",
        &[rule("exile", library, set_to("EXILE"))],
    );
    let id = permanent(&mut w, P1, "Creature", &[]);
    let c = card(&w, id);
    let mut idle = w.clone();
    let out = idle.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
    assert!(!out.performed);
    assert_eq!(idle.replacements, w.replacements);
    hurt(&mut w, id);
    let w = checked(w, &[]);
    assert_eq!(zone_of(&w, c), ZoneId::Graveyard(P1));
}

/// REQ-DSL-009, REQ-CAST-002, REQ-SBA-001. CR 112.1, 614.6, 704.5g. A state-based move isn't sent to the
/// stack, neither by a changed destination nor by an instruction instead of the move. The fault of
/// the first names the zone.
#[test]
fn req_dsl_009_state_based_moves_never_go_to_the_stack() {
    use crate::api::host::host_tests::faults;
    for zone in ["STACK", "ANTE", "OUTSIDE_GAME"] {
        let mut w = board();
        let id = permanent(&mut w, P1, "Creature", &[rule("away", me(), set_to(zone))]);
        let c = card(&w, id);
        hurt(&mut w, id);
        let w = checked(w, &[]);
        assert_eq!(zone_of(&w, c), ZoneId::Graveyard(P1), "{zone}");
        let all = faults(&w);
        let part = format!("MODIFY_EVENT to {zone}");
        assert!(all.len() == 1 && all[0].1.contains(&part), "{all:?}");
        // The same body as an instruction: the move is replaced and the instruction is left out.
        let away = json!({"op":"MOVE","objects":me(),"toZone":zone});
        let mut w = board();
        let id = permanent(
            &mut w,
            P1,
            "Creature",
            &[rule("away", me(), instead(&[away]))],
        );
        let c = card(&w, id);
        instruct(&mut w, id, destroy());
        assert_eq!(zone_of(&w, c), ZoneId::Battlefield, "{zone}");
        let all = faults(&w);
        assert!(all.len() == 1 && all[0].1.contains("MOVE to "), "{all:?}");
    }
}

/// REQ-EVENT-001, REQ-SBA-001. CR 400.7, 614.1. Both ordinary and
/// state-based moves read the current source and the same damage event.
#[test]
fn req_event_001_damage_redirect_checks_incarnation_and_attachment() {
    use crate::permanent::AttachTarget;
    for attached in [false, true] {
        let mut w = board();
        w.game.set_turn_number(2);
        let mut ability = rule("redirect", others(), set_to("EXILE"));
        ability["match"]["filters"]["from"] = json!("BATTLEFIELD");
        ability["match"]["filters"]["damagedBySourceThisTurn"] = if attached {
            json!("ATTACHED")
        } else {
            json!(true)
        };
        let source = permanent(&mut w, P1, "Artifact", &[ability]);
        let bearer = permanent(&mut w, P1, "Creature", &[]);
        let victim = permanent(&mut w, P2, "Creature", &[]);
        let key = card(&w, victim);
        if attached {
            def(&mut w, source).faces[0].subtypes = vec!["Equipment".into()];
            w.permanents
                .attach(source, AttachTarget::Permanent(bearer))
                .unwrap();
        }
        w.execute_one(GameEvent::Damage {
            source: Some(if attached { bearer } else { source }),
            source_controller: Some(P1),
            amount: 2,
            combat: false,
            target: crate::events::DamageTarget::Object(victim),
        })
        .unwrap();
        let mut expired = w.clone();
        expired.game.set_turn_number(3);
        assert_eq!(zone_of(&checked(expired, &[]), key), ZoneId::Graveyard(P2));
        if attached {
            let mut detached = w.clone();
            detached.permanents.detach(source).unwrap();
            assert_eq!(zone_of(&checked(detached, &[]), key), ZoneId::Graveyard(P2));
        }
        assert_eq!(zone_of(&checked(w.clone(), &[]), key), ZoneId::Exile);
        w.emit(
            &mut ChoiceContext::auto_default(),
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: victim,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            }]),
        )
        .unwrap();
        assert_eq!(zone_of(&w, key), ZoneId::Exile);
    }
}

/// REQ-SBA-001, REQ-EVENT-001. CR 701.24. A controlled permanent
/// goes to its owner's library, even as part of a lethal damage pass.
#[test]
fn req_event_001_reveal_shuffle_captures_owner_before_death() {
    let mut w = board();
    let ability = rule(
        "shuffle",
        me(),
        json!({"op":"MODIFY_EVENT","set":{"to":"LIBRARY","revealAndShuffle":true}}),
    );
    let subject = permanent(&mut w, P1, "Creature", &[ability]);
    let key = card(&w, subject);
    w.permanents.set_controller(subject, P2, 2).unwrap();
    let other = w.library(P2);
    let before = w.game.prng().clone();
    hurt(&mut w, subject);
    let w = checked(w, &[]);
    assert_ne!(w.game.prng(), &before);
    assert_eq!(zone_of(&w, key), ZoneId::Library(P1));
    assert_eq!(w.library(P2), other);
    assert!(w.play.knowledge.position_known(&w.zones, P2, P1).is_empty());
}
