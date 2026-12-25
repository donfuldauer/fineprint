// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What exceeds a work limit is left out and the match goes on (docs/DECISIONS.md "#409 — What a
//! match does when a work limit is exceeded"). Synthetic definitions only.
use super::super::host_tests::{with_choices, world};
use super::super::undefined_x_tests::{Match, card, gain, may, number, spell, square, tokens};
use super::*;
use crate::api::test_support::{P1, P2};
use crate::api::{ForkOptions, IRulesEngine, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R};
use crate::effects::EffectHost;
use crate::events::DamageTarget;
use crate::interp::{InterpEnv, PlayerStat};
use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
use crate::view::Viewer;
use fineprint_base::ids::EffectId;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::SupportStatus;
use serde_json::{Value, json};

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}

/// `n` plain tokens.
fn things(n: Value) -> Value {
    json!({"op":"CREATE_TOKEN","count":n,"inline":{"name":"Thing","cardTypes":["Artifact"]}})
}

fn repeat(n: i64, body: Value) -> Value {
    json!({"op":"REPEAT","times":lit(n),"body":body})
}

fn draw(player: &str, n: i64) -> Value {
    json!({"op":"DRAW","player":{"ref":player},"count":lit(n)})
}

fn run(w: &mut World, c: &mut ChoiceContext<'_>, source: ObjectId, i: Value) {
    let i: Instruction = serde_json::from_value(i).expect("instruction");
    w.instruction(c, &environment::context(P1, source), &i)
        .expect("never refused");
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.player_stat(p, &PlayerStat::Life).expect("player")
}

fn made(w: &World) -> usize {
    w.permanents.ids().len() - 1
}

/// The details of every work-limit fault published in this world.
fn faults(w: &World) -> Vec<String> {
    let all = w.play.domain.iter().filter_map(|(_, e)| match e {
        OmniscientEvent::EngineFault { kind, details } => {
            assert_eq!(kind, WORK_LIMIT_EXCEEDED);
            Some(details.clone())
        }
        _ => None,
    });
    all.collect()
}

// ---------------------------------------------------------------------------------------------
// Instructions
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-CORE-006; CR 101.3: a token count above 4096 does nothing at all. It leaves no
/// token, definition or card id behind, so the state is the one before.
#[test]
fn req_dsl_010_left_out_instruction_leaves_no_trace() {
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        for i in [things(lit(4097)), tokens(lit((1 << 53) - 1))] {
            let (hash, defs) = (w.state_hash(), w.defs.len());
            let before = faults(w).len();
            run(w, c, source, i);
            assert_eq!((w.state_hash(), w.defs.len()), (hash, defs));
            assert_eq!(faults(w).len(), before + 1);
            assert!(w.play.hooks.current.is_none());
        }
        assert_eq!(
            faults(w)[0],
            format!(
                "token count 4097 is above the limit of 4096; instruction=CREATE_TOKEN \
                 count=4097 limit=4096 object={}",
                source.get()
            )
        );
    });
}

/// REQ-DSL-010; CR 608.2c, 609.3: what surrounds a left-out instruction goes on, and one
/// resolution reports one fault, whatever number of limits it exceeds.
#[test]
fn req_dsl_010_surrounding_instructions_go_on() {
    let bad = things(lit(5000));
    let one = gain(lit(1));
    let truth = json!({"pred":"COMPARE","cmp":"EQ","lhs":lit(1),"rhs":lit(1)});
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        run(
            w,
            c,
            source,
            json!({"op":"IF","cond":truth,"then":[
                one, bad, one, repeat(5000, json!([one])), repeat(3, json!([bad, one, draw("CONTROLLER", 1)])),
                {"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$p","body":[bad, one]}
            ]}),
        );
        assert_eq!(life(w, P1), 20 + 2 + 3 + 2);
        assert_eq!(w.library(P1).len(), 0);
        assert_eq!(made(w), 0);
        assert_eq!(faults(w).len(), 1);
    });
}

/// REQ-DSL-010, REQ-EVENT-002; CR 603.12: "if you do" sees an action that wasn't performed.
#[test]
fn req_event_002_left_out_action_is_not_performed() {
    for (n, count) in [(2, 2), (5000, 0)] {
        let (w, source) = world(3, 0);
        with_choices(w, |w, c| {
            run(
                w,
                c,
                source,
                json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[things(lit(n))],
                    "effect":[gain(lit(1))]}),
            );
            assert_eq!(w.play.waiting.len(), count, "{n}");
        });
    }
}

/// REQ-DSL-010; CR 609.3: a resolution creates at most 4096 objects in total. Exactly 4096 fit,
/// and only the instruction that would exceed them is left out.
#[test]
fn req_dsl_010_objects_of_a_resolution_are_limited() {
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        run(
            w,
            c,
            source,
            repeat(
                1,
                json!([
                    things(lit(4094)),
                    things(lit(3)),
                    things(lit(2)),
                    things(lit(1)),
                    gain(lit(1))
                ]),
            ),
        );
        assert_eq!(made(w), 4096);
        assert_eq!(life(w, P1), 21);
        assert_eq!(faults(w).len(), 1);
        assert!(
            faults(w)[0].starts_with(
                "more than 4096 objects created in one resolution; instruction=CREATE_TOKEN \
                 count=4097 limit=4096"
            ),
            "{:?}",
            faults(w)
        );
        // The next resolution starts afresh.
        run(w, c, source, things(lit(3)));
        assert_eq!(made(w), 4099);
        assert_eq!(faults(w).len(), 1);
    });
}

/// Runs `f` in a resolution that has room for `room` more objects.
fn with_room<T>(w: &mut World, room: usize, f: impl FnOnce(&mut World) -> T) -> T {
    w.work_scope(|w| {
        w.count_objects(MAX_CREATED_OBJECTS - room);
        f(w)
    })
}

/// The registry effect `id` replaces the event `kind` by `events`.
fn instead(id: u64, kind: BusEventKind, events: Vec<GameEvent>) -> ReplacementEffect {
    ReplacementEffect::new(
        EffectId::new(id),
        EventMatcher::new(kind),
        Action::Instead(events),
    )
}

/// A new card id with the definition of the others.
fn new_card(w: &mut World) -> CardId {
    let card = w.game.issue_card_id().expect("card");
    let def = w.defs.values().next().expect("definition").clone();
    Arc::make_mut(&mut w.defs).insert(card, def);
    card
}

fn token(w: &mut World, owner: PlayerId) -> GameEvent {
    GameEvent::CreateToken {
        owner,
        card: new_card(w),
        controller: None,
    }
}

/// REQ-DSL-010, REQ-EVENT-001; CR 614.6: tokens that a replacement effect adds count as well. The
/// instruction is undone then, its first draw included.
#[test]
fn req_event_001_tokens_added_by_a_replacement_count() {
    for (room, fits) in [(2, true), (1, false)] {
        let (mut w, source) = world(3, 0);
        let events = vec![token(&mut w, P2), token(&mut w, P2)];
        let mut effect = instead(1, BusEventKind::LifeChange, events);
        effect.matcher.affected_player = Some(P2);
        w.replacements.add(effect).expect("effect");
        with_choices(w, |w, c| {
            let hash = w.state_hash();
            with_room(w, room, |w| {
                run(
                    w,
                    c,
                    source,
                    json!({"op":"GAIN_LIFE","player":{"players":"ALL_PLAYERS"},"amount":lit(1)}),
                );
                assert_eq!((made(w), life(w, P2)), (if fits { 2 } else { 0 }, 20));
                assert_eq!(life(w, P1), 20 + i64::from(fits));
                assert_eq!(w.state_hash() == hash, !fits);
                run(w, c, source, gain(lit(1)));
                assert_eq!(life(w, P1), 21 + i64::from(fits));
            });
            assert_eq!(faults(w).len(), usize::from(!fits), "{:?}", faults(w));
        });
    }
}

/// REQ-DSL-010, REQ-CAST-003, REQ-FMT-004; CR 707.10, 702.40a: copies of spells and conjured cards
/// are new objects as well. The random generator stays where it was.
#[test]
fn req_dsl_010_copies_and_conjured_cards_count() {
    for (room, fits) in [(1, true), (0, false)] {
        let (mut w, source) = world(3, 0);
        let id = w.zones.object(source).expect("source").card;
        let def = w.defs[&id].clone();
        w.catalog = Arc::new([(def.card_def_id.clone(), def.clone())].into());
        w.format = Arc::new(crate::format::digital_1::preset());
        with_choices(w, |w, c| {
            let conjure = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,
                "params":{"kind":"CONJURE","definition":def.card_def_id}});
            let cards = w.defs.len();
            with_room(w, room, |w| run(w, c, source, conjure));
            assert_eq!(w.defs.len(), cards + usize::from(fits));
            assert_eq!(faults(w).len(), usize::from(!fits), "{:?}", faults(w));
        });
    }
}

// ---------------------------------------------------------------------------------------------
// DRAW
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010; CR 121.2, 121.4: a count above 4096 draws the whole library and once more, for
/// each player who can draw, and reports nothing. The result is the same as with any other count
/// above the size of the library.
#[test]
fn req_dsl_010_draw_above_the_limit_empties_the_library() {
    let state = |n: i64| {
        let (w, source) = world(3, 0);
        with_choices(w, |w, c| {
            let all = json!({"op":"DRAW","player":{"players":"ALL_PLAYERS"},"count":lit(n)});
            run(w, c, source, all);
            assert_eq!(faults(w), Vec::<String>::new());
            for p in [P1, P2] {
                assert_eq!((w.library(p).len(), w.zones.len(ZoneId::Hand(p))), (0, 3));
            }
            (w.state_hash(), w.events.log().len())
        })
    };
    let few = state(4);
    assert_eq!(state(4097), few);
    assert_eq!(state((1 << 53) - 1), few);
}

/// REQ-DSL-010; CR 121.6a, 101.2: above 4096, a replacement effect that could apply to a draw of
/// one player leaves out the instruction for all of them, whatever its condition is now. A player
/// who can't draw doesn't matter.
#[test]
fn req_dsl_010_draw_above_the_limit_with_a_replacement() {
    let ability = |who: Value, cond: Value| -> Vec<AbilityAST> {
        serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"r","condition":cond,
            "match":{"event":"DRAWN","affected":who},
            "replaceWith":[{"op":"INSTEAD","instructions":[gain(lit(1))]}]
        }]))
        .expect("ability")
    };
    let empty = json!({"pred":"COMPARE","cmp":"EQ","rhs":lit(0),
        "lhs":{"COUNT":{"zones":["LIBRARY"]}}});
    let controller = json!({"ref":"CONTROLLER"});
    for (asked, left_out) in [
        (json!({"ref":"CONTROLLER"}), true),
        (json!({"ref":"EACH_OPPONENT"}), false),
        (json!({"players":"ALL_PLAYERS"}), true),
    ] {
        let (mut w, source) = world(3, 0);
        let card = w.zones.object(source).expect("source").card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0]
            .abilities = ability(controller.clone(), empty.clone());
        with_choices(w, |w, c| {
            let hash = w.state_hash();
            run(
                w,
                c,
                source,
                json!({"op":"DRAW","player":asked,"count":lit(5000)}),
            );
            assert_eq!(w.state_hash() == hash, left_out, "{asked}");
            assert_eq!(w.library(P1).len(), 3);
            assert_eq!(w.library(P2).len(), if left_out { 3 } else { 0 });
            assert_eq!(faults(w).len(), usize::from(left_out));
            if left_out {
                assert!(faults(w)[0].starts_with("DRAW count 5000 is above the limit 4096;"));
            }
        });
    }
}

/// REQ-DSL-010; CR 101.2: nobody who can't draw makes the instruction exceed the limit.
#[test]
fn req_dsl_010_draw_above_the_limit_by_a_player_who_cannot() {
    let (mut w, source) = world(3, 0);
    let card = w.zones.object(source).expect("source").card;
    Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
        .abilities = serde_json::from_value(json!([{"kind":"STATIC","abilityId":"s","effects":[
            {"type":"RULE","kind":"DRAW_RULE","action":"CANT_DRAW","players":{"ref":"CONTROLLER"}}]}]))
    .expect("ability");
    // A replacement of draws of this player, who has none.
    let mut effect = instead(1, BusEventKind::Draw, vec![]);
    effect.matcher.affected_player = Some(P1);
    w.replacements.add(effect).expect("effect");
    with_choices(w, |w, c| {
        assert!(w.draw_prohibited(P1));
        let all = json!({"op":"DRAW","player":{"players":"ALL_PLAYERS"},"count":lit(5000)});
        run(w, c, source, all);
        assert_eq!((w.library(P1).len(), w.library(P2).len()), (3, 0));
        assert_eq!(faults(w), Vec::<String>::new());
    });
}

/// REQ-DSL-010; CR 121.2: a library of 4096 cards needs more draws than the limit, so the
/// instruction does nothing.
#[test]
fn req_dsl_010_draw_above_the_limit_from_a_large_library() {
    for (cards, left) in [(4095, 0), (4096, 4096)] {
        let (w, source) = world(cards, 0);
        // Only the numbers matter, so a real draw of 4095 cards isn't needed.
        with_choices(w, |w, c| {
            let i: Instruction = serde_json::from_value(draw("CONTROLLER", 5000)).expect("draw");
            if left == 0 {
                assert!(!w.draw_could_be_replaced(P1));
                assert_eq!(w.library(P1).len() + 1, 4096);
                return;
            }
            w.instruction(c, &environment::context(P1, source), &i)
                .expect("goes on");
            assert_eq!(w.library(P1).len(), left);
            assert_eq!(faults(w).len(), 1);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Loops and the instruction budget
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-LOOP-001; SRS 14.4.5: completed iterations stay, the loop ends with a fault and
/// later instructions run.
#[test]
fn req_dsl_010_repeat_while_past_its_maximum_ends() {
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        let truth = json!({"pred":"COMPARE","cmp":"EQ","lhs":lit(1),"rhs":lit(1)});
        let endless = |max: i64, body: Value| json!({"op":"REPEAT_WHILE","cond":truth,"maxIter":max,"body":body});
        let one = gain(lit(1));
        run(
            w,
            c,
            source,
            repeat(1, json!([endless(5, json!([one])), one])),
        );
        assert_eq!(life(w, P1), 26);
        assert_eq!(faults(w).len(), 1);
        assert!(faults(w)[0].starts_with("engine fault: REPEAT_WHILE exceeded maxIter 5;"));
    });
}

/// REQ-LOOP-001, REQ-DSL-010; SRS 12.1: once the budget is used up, no further instruction is
/// carried out, every loop stops, and nothing pauses. Three nested loops of 4096 would otherwise
/// go around 6.9e10 times.
#[test]
fn req_loop_001_nested_budget_ends_every_loop() {
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        c.loops = Some(crate::loops::LoopDetector::new(
            crate::loops::LoopConfig::new(50).expect("budget"),
        ));
        let one = gain(lit(1));
        let players = json!({"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$p",
            "body":[one]});
        let inner = repeat(4096, json!([repeat(4096, json!([players]))]));
        run(
            w,
            c,
            source,
            repeat(1, json!([one, repeat(4096, json!([inner])), one])),
        );
        // 1 + 1 + 1 + 1 + 1 instructions around, then FOR_EACH with two gains each.
        assert_eq!(life(w, P1), 20 + 1 + 30);
        assert_eq!(faults(w).len(), 1);
        assert!(
            faults(w)[0].contains("count=51 limit=50"),
            "{:?}",
            faults(w)
        );
        assert!(!w.play.loop_paused && !c.loop_halted);
        // A new scope has a new budget.
        run(w, c, source, one);
        assert_eq!(life(w, P1), 52);
    });
}

/// REQ-LOOP-001, REQ-DSL-010; SRS 12.1, CR 608.2d, 701.38a: when the budget is used up inside
/// FOR_EACH or CHOOSE_MODE, the elements, modes and deciding players that are left are passed
/// over, nobody is asked to vote any more and the resolution ends with one fault.
#[test]
fn req_loop_001_budget_used_up_inside_for_each_and_choose_mode() {
    let one = gain(lit(1));
    let each = json!({"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$p",
        "body":[one, one]});
    let mode = |id: &str| json!({"id":id,"effect":[one, one]});
    let modes = json!({"op":"CHOOSE_MODE","chooser":{"players":"ALL_PLAYERS"},"min":3,"max":3,
        "modes":[mode("a"), mode("b"), mode("c")]});
    let vote = json!({"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"store":"votes",
        "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"YES_NO"}});
    // What the whole instruction gains, and the instructions it takes without the vote.
    for (body, all) in [(&each, 4), (&modes, 12)] {
        // The surrounding REPEAT and the instruction itself count too.
        for gained in 0..all {
            let (w, source) = world(3, 0);
            with_choices(w, |w, c| {
                let budget = u64::try_from(2 + gained).expect("small");
                let config = crate::loops::LoopConfig::new(budget).expect("budget");
                c.loops = Some(crate::loops::LoopDetector::new(config));
                // `run` fails if the vote asks anything.
                run(w, c, source, repeat(5, json!([body, vote, one])));
                assert_eq!(life(w, P1), 20 + gained, "{body} {budget}");
                assert_eq!(life(w, P2), 20);
                let reported = faults(w);
                assert_eq!(reported.len(), 1, "{reported:?}");
                let text = format!("instruction=GAIN_LIFE count={} limit={budget}", budget + 1);
                assert!(reported[0].contains(&text), "{reported:?}");
                assert!(!w.play.loop_paused && !c.loop_halted);
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The replacement bus
// ---------------------------------------------------------------------------------------------

/// An effect that replaces each life change of `p` by two of them, again and again.
fn runaway(id: u64, p: PlayerId, delta: i64) -> ReplacementEffect {
    let event = GameEvent::LifeChange { player: p, delta };
    let mut effect = instead(id, BusEventKind::LifeChange, vec![event; 2]);
    effect.matcher.affected_player = Some(p);
    effect.with_overrides_614_5(true)
}

/// REQ-EVENT-001; CR 614.5, 614.6: an effect that never stops replacing is left out of the batch,
/// in and outside a resolution, and stays registered.
#[test]
fn req_event_001_runaway_effect_is_left_out_of_an_emitted_batch() {
    let (mut w, source) = world(3, 0);
    w.replacements.add(runaway(7, P1, 1)).expect("effect");
    with_choices(w, |w, c| {
        run(w, c, source, repeat(3, json!([gain(lit(2))])));
        assert_eq!(life(w, P1), 26);
        assert_eq!(faults(w).len(), 1);
        assert!(faults(w)[0].ends_with("effect=7"), "{:?}", faults(w));
        let event = GameEvent::LifeChange {
            player: P1,
            delta: 1,
        };
        for n in 2..4 {
            w.emit(c, EventBatch::from_events(vec![event.clone()]))
                .expect("goes on");
            assert_eq!(faults(w).len(), n, "once for each batch");
        }
        assert_eq!(life(w, P1), 28);
        assert_eq!(w.replacements.ids().len(), 1);
    });
}

/// REQ-EVENT-001, REQ-TURN-002; CR 510.2, 120.3: the same during combat damage, both for the damage
/// and for its results, here the life gained by lifelink.
#[test]
fn req_event_001_runaway_effect_during_combat_damage() {
    let (mut w, source) = world(3, 0);
    let card = w.zones.object(source).expect("source").card;
    Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
        .abilities = vec![crate::layers::keyword_counter_ability("Lifelink")];
    let damage = GameEvent::Damage {
        source: Some(source),
        source_controller: Some(P1),
        target: DamageTarget::Player(P2),
        amount: 2,
        combat: true,
    };
    let mut again = instead(3, BusEventKind::Damage, vec![damage; 2]);
    again = again.with_overrides_614_5(true);
    w.replacements.add(again).expect("effect");
    w.replacements.add(runaway(4, P1, 1)).expect("effect");
    with_choices(w, |w, c| {
        let hit = crate::combat::CombatDamage {
            source,
            target: DamageTarget::Player(P2),
            amount: 2,
        };
        w.apply_combat_damage(&[hit], c).expect("goes on");
        assert_eq!((life(w, P1), life(w, P2)), (22, 18));
        assert_eq!(faults(w).len(), 1);
        assert!(faults(w)[0].ends_with("effect=3"), "{:?}", faults(w));
    });
}

/// REQ-EVENT-001, REQ-SBA-001; CR 704.3: the same for a state-based action.
#[test]
fn req_event_001_runaway_effect_during_a_state_based_action() {
    let (mut w, source) = world(3, 0);
    let mut effect = instead(
        9,
        BusEventKind::ZoneChange,
        vec![
            GameEvent::ZoneChange {
                object: source,
                request: MoveRequest::new(ZoneKind::Exile),
                cause: ZoneChangeCause::Other,
            };
            2
        ],
    );
    effect = effect.with_overrides_614_5(true);
    w.replacements.add(effect).expect("effect");
    w.execute_one(GameEvent::Damage {
        source: None,
        source_controller: None,
        target: DamageTarget::Object(source),
        amount: 9,
        combat: false,
    })
    .expect("damage");
    with_choices(w, |w, c| {
        assert!(w.sba_pass(c).expect("goes on").performed);
        assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
        assert_eq!(faults(w).len(), 1);
        assert!(faults(w)[0].ends_with("effect=9"), "{:?}", faults(w));
        assert!(!w.sba_pass(c).expect("nothing left").performed);
    });
}

/// REQ-EVENT-001, REQ-SBA-001; CR 704.3, 704.5g: actions on more than 4096 permanents always fit:
/// all of them are dealt damage at once, are destroyed by one state-based action or by one
/// instruction, and nothing is reported.
#[test]
fn req_event_001_actions_on_more_than_4096_permanents_fit() {
    let all = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let creatures = json!({"op":"CREATE_TOKEN","count":lit(2100),
        "inline":{"name":"Thing","cardTypes":["Creature"],"power":1,"toughness":1}});
    let damage = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":lit(1),
        "recipients":all});
    for by_damage in [true, false] {
        let (w, source) = world(3, 0);
        with_choices(w, |w, c| {
            // Two resolutions, because one creates at most 4096 objects.
            run(w, c, source, creatures.clone());
            run(w, c, source, creatures.clone());
            assert_eq!(made(w), 4200);
            if by_damage {
                run(w, c, source, damage.clone());
                assert_eq!(made(w), 4200);
                assert!(w.sba_pass(c).expect("fits").performed);
            } else {
                run(w, c, source, json!({"op":"DESTROY","objects":all}));
            }
            let left = w.zones.contents(ZoneId::Battlefield).len();
            assert!(left <= 1, "{left}");
            assert_eq!(faults(w), Vec::<String>::new());
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Waiting triggers
// ---------------------------------------------------------------------------------------------

/// Two watchers of life gained by player 1, and one of a phase.
fn watched() -> (World, ObjectId) {
    let (mut w, source) = world(3, 0);
    for id in ["a", "b"] {
        w.play.injected.push(crate::triggers::TriggerRegistration {
            source,
            controller: P1,
            ability: serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":id,
                "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED"}},
                "effect":[gain(lit(1))]}))
            .expect("trigger"),
        });
    }
    (w, source)
}

/// REQ-EVENT-002; CR 603.3: a batch that would make more than 4096 triggers wait adds none. The
/// earlier ones stay in order; a batch that adds none never faults.
#[test]
fn req_event_002_trigger_overflow_drops_only_its_batch() {
    let (w, source) = watched();
    with_choices(w, |w, c| {
        run(w, c, source, gain(lit(1)));
        let found = w.play.waiting.clone();
        assert_eq!(found.len(), 2);
        for (earlier, after, reported) in [(4094, 4096, 0), (4095, 4095, 1), (4096, 4096, 1)] {
            w.play.domain.clear();
            w.play.waiting = found.iter().cycle().take(earlier).cloned().collect();
            let before = life(w, P1);
            run(w, c, source, gain(lit(1)));
            assert_eq!(w.play.waiting.len(), after);
            let ids = |w: &World| -> Vec<String> {
                w.play
                    .waiting
                    .iter()
                    .map(|(t, _)| t.ability_id.clone())
                    .collect()
            };
            let expected = ["a", "b"].iter().cycle().take(after);
            assert!(ids(w).iter().eq(expected), "{earlier}");
            assert_eq!(life(w, P1), before + 1, "the event itself stays");
            assert_eq!(faults(w).len(), reported);
            if reported > 0 {
                assert!(faults(w)[0].contains("trigger limit exceeded"));
            }
        }
        // Already above the limit, by triggers that no batch added.
        w.play.domain.clear();
        w.play.waiting = found.iter().cycle().take(5000).cloned().collect();
        run(
            w,
            c,
            source,
            json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}),
        );
        assert_eq!(w.play.waiting.len(), 5000);
        assert_eq!(faults(w), Vec::<String>::new());
    });
}

/// REQ-EVENT-002; CR 603.7b: a one-shot delayed trigger of a dropped batch did trigger, so it is
/// used up.
#[test]
fn req_event_002_dropped_delayed_trigger_stays_used() {
    let (w, source) = watched();
    with_choices(w, |w, c| {
        run(w, c, source, gain(lit(1)));
        let one = w.play.waiting[0].clone();
        run(
            w,
            c,
            source,
            json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"effect":[gain(lit(1))],
                "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED"}}}),
        );
        w.play.waiting = vec![one; 4096];
        run(w, c, source, gain(lit(1)));
        assert_eq!((w.play.waiting.len(), faults(w).len()), (4096, 1));
        w.play.waiting.clear();
        run(w, c, source, gain(lit(1)));
        assert_eq!(w.play.waiting.len(), 2, "only the two watchers");
    });
}

// ---------------------------------------------------------------------------------------------
// Costs
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001; CR 734.1: a limit that reaches the action reverses it. What was drawn at random
/// is not drawn again and a fault that is already published stays.
#[test]
fn req_cast_001_action_that_exceeds_a_limit_is_reversed() {
    let (w, _) = world(3, 0);
    with_choices(w, |w, _| {
        w.game.set_priority_player(Some(P1)).expect("player");
        let hash = w.game.state_hash();
        let limit = WorkLimit::new(WorkLimitKind::BusEvents, 5000, 4096);
        w.reversing(|w| {
            w.execute_one(GameEvent::LifeChange {
                player: P1,
                delta: -5,
            })?;
            Err(limit.clone().into())
        })
        .expect("not refused");
        assert_eq!(life(w, P1), 20);
        assert_eq!(w.game.state_hash(), hash);
        assert_eq!(w.game.turn().priority_player(), Some(P1));
        assert!(w.play.reversed);
        assert_eq!(faults(w), [limit.details()]);
        // The random generator doesn't go back.
        let mut copy = w.game.prng().clone();
        let _ = copy.next_u64();
        w.reversing(|w| {
            let _ = w.game.prng_mut().next_u64();
            Err(limit.clone().into())
        })
        .expect("not refused");
        assert_eq!(w.game.prng(), &copy);
        assert_eq!(faults(w).len(), 2);
        // Any other error is still one.
        assert!(w.reversing(|_| Err(failure("other".into()))).is_err());
    });
}

/// Player 1's main phase, with priority. Returns the world, an artifact of player 1 and a spell in
/// hand, which costs 2 life and an artifact.
fn costly_spell() -> (World, ObjectId, ObjectId) {
    let (mut w, artifact) = world(3, 1);
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(1);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    let spell = w.zones.contents(ZoneId::Hand(P1))[0];
    let cost = json!([{"kind":"STATIC","abilityId":"extra","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"EXTRA","optional":false,"cost":[
            {"cost":"PAY_LIFE","amount":lit(2)},
            {"cost":"SACRIFICE","count":lit(1),"selector":{"zones":["BATTLEFIELD"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]}]}]);
    for (id, kind, abilities) in [(artifact, "Artifact", json!([])), (spell, "Sorcery", cost)] {
        let card = w.zones.object(id).expect("object").card;
        let defs = Arc::make_mut(&mut w.defs);
        let face = &mut defs.get_mut(&card).expect("definition").faces[0];
        face.card_types = vec![kind.into()];
        face.subtypes.clear();
        face.mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
        face.abilities = serde_json::from_value(abilities).expect("abilities");
    }
    w.play.rules = w.live_rules().expect("rules");
    w.game.set_priority_player(Some(P1)).expect("player");
    (w, artifact, spell)
}

/// `events` instead of the sacrifice of `object`.
fn instead_of_sacrifice(object: ObjectId, events: Vec<GameEvent>) -> ReplacementEffect {
    let mut effect = instead(8, BusEventKind::ZoneChange, events);
    effect.matcher.affected_object = Some(object);
    effect
}

/// What every viewer gets of the faults in this world.
pub(in crate::api::host) fn redacted_faults(w: &World) -> Vec<Value> {
    let all: Vec<_> = w.play.domain.iter().map(|(_, e)| e.clone()).collect();
    let source = crate::view::ViewSource::new(
        &w.game,
        &w.zones,
        &w.permanents,
        &w.memories,
        &w.play.knowledge,
        &w.defs,
    )
    .with_stack(w.stack_entries())
    .with_events(&w.events)
    .with_control(&w.play.control);
    let mut seen = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator].map(|viewer| {
        let events = json!(crate::view::redact_events(&source, &all, viewer).expect("events"));
        let mut events = events.as_array().expect("list").clone();
        events.retain(|e| e["type"] == "EngineFaultEvent");
        events
    });
    assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
    std::mem::take(&mut seen[0])
}

/// REQ-CAST-001, REQ-EVENT-001; CR 614.6, 601.2h: a runaway replacement of a cost is left out of its
/// batch like any other, so the cost is paid and the spell is cast.
#[test]
fn req_cast_001_runaway_replacement_of_a_cost_is_left_out() {
    let (mut w, artifact, spell) = costly_spell();
    let sacrifice = GameEvent::ZoneChange {
        object: artifact,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Sacrifice,
    };
    let endless = instead_of_sacrifice(artifact, vec![sacrifice; 2]).with_overrides_614_5(true);
    w.replacements.add(endless).expect("effect");
    with_choices(w, |w, c| {
        let action = R::InitiateCast {
            object: spell,
            face_index: 0,
            cast_mode: "NORMAL".into(),
        };
        w.perform(P1, &action, c).expect("not refused");
        assert!(!w.play.reversed);
        assert_eq!((w.play.stack.len(), life(w, P1)), (1, 18));
        assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
        assert_eq!(faults(w).len(), 1);
        assert!(faults(w)[0].ends_with("effect=8"), "{:?}", faults(w));
        let public = json!({"type":"EngineFaultEvent","kind":WORK_LIMIT_EXCEEDED,"details":null});
        assert_eq!(redacted_faults(w), [public]);
    });
}

/// REQ-CAST-001, REQ-NET-004, REQ-CORE-004; CR 734.1, 601.2h: a limit that a payment itself exceeds
/// reverses the spell and everything paid for it, with one public fault. Here a spell is cast
/// during a resolution that has room for one more object, and two are created instead of the
/// sacrifice. The resolution goes on and nobody else gets priority.
#[test]
fn req_cast_001_payment_that_exceeds_a_limit_is_reversed() {
    for (room, fits) in [(2, true), (1, false)] {
        let (mut w, artifact, spell) = costly_spell();
        let events = vec![token(&mut w, P1), token(&mut w, P1)];
        let effect = instead_of_sacrifice(artifact, events);
        w.replacements.add(effect).expect("effect");
        with_choices(w, |w, c| {
            let (hash, zones) = (w.state_hash(), w.zones.clone());
            with_room(w, room, |w| {
                let cast: Instruction =
                    serde_json::from_value(json!({"op":"CAST_FROM","objects":{"ref":"SELF"}}))
                        .expect("instruction");
                w.instruction(c, &environment::context(P1, spell), &cast)
                    .expect("not refused");
                // Only the nested action is reversed, not the one that resolves.
                assert!(!w.play.reversed);
                assert_eq!(w.play.stack.len(), usize::from(fits));
                assert_eq!(made(w), if fits { 2 } else { 0 });
                assert_eq!(life(w, P1), if fits { 18 } else { 20 });
                // The sacrifice was replaced or reversed.
                assert!(w.permanents.get(artifact).is_some());
                assert_eq!(w.zones.object(spell).is_some(), !fits);
                assert_eq!(w.game.turn().priority_player(), Some(P1));
                if !fits {
                    assert_eq!(w.zones, zones);
                    assert_eq!(w.state_hash(), hash);
                }
                run(w, c, artifact, gain(lit(1)));
                assert_eq!(life(w, P1), if fits { 19 } else { 21 });
            });
            let reported = faults(w);
            assert_eq!(reported.len(), usize::from(!fits), "{reported:?}");
            let public =
                json!({"type":"EngineFaultEvent","kind":WORK_LIMIT_EXCEEDED,"details":null});
            assert_eq!(redacted_faults(w), vec![public; reported.len()]);
            if !fits {
                assert!(
                    reported[0].contains("count=4097 limit=4096"),
                    "{reported:?}"
                );
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Whole matches
// ---------------------------------------------------------------------------------------------

/// How many work-limit faults the latest accepted call reported. Every viewer gets the same ones,
/// without details.
fn public_faults(m: &Match) -> usize {
    let mut counts = vec![];
    for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
        let events = json!(m.e.get_domain_events(m.id, viewer).expect("events"));
        let events = events.as_array().expect("list").iter();
        let found: Vec<_> = events.filter(|e| e["type"] == "EngineFaultEvent").collect();
        for fault in &found {
            assert_eq!(fault["kind"], WORK_LIMIT_EXCEEDED);
            assert_eq!(fault["details"], Value::Null);
        }
        counts.push(found.len());
    }
    assert!(counts.iter().all(|n| *n == counts[0]), "{counts:?}");
    counts[0]
}

/// Answers with `option` where it fits and else with the default until the stack is empty at a
/// priority decision of player 1. Returns the number of faults reported on the way.
fn finish(m: &mut Match, option: &R) -> usize {
    let mut total = 0;
    for _ in 0..60 {
        let q = m.question();
        if q.validate(option).is_ok() {
            m.answer(option.clone());
        } else if matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && q.chooser == P1
            && m.view()["zones"]["stack"] == json!([])
        {
            return total;
        } else {
            m.default();
        }
        total += public_faults(m);
    }
    panic!("the stack does not empty: {:?}", m.question());
}

/// REQ-API-002, REQ-DSL-010, REQ-NET-004, REQ-CORE-004; CR 608.2c, 608.2n: decision test 1. The
/// instruction does nothing, the next one is carried out, the spell leaves the stack, one public
/// fault is reported and the match goes on. Decision test 9: the total number of objects.
#[test]
fn req_api_002_limited_spell_finishes_resolving() {
    let one = gain(lit(1));
    let each = json!({"op":"REPEAT","times":"X","body":[things(json!("X"))]});
    for (effect, made) in [(things(square()), 0), (each, 16 * 255)] {
        let after = card(
            "test.after",
            "Sorcery",
            "{0}",
            json!([
            {"kind":"SPELL","abilityId":"run","effect":[one]}]),
        );
        let limited = spell(json!([effect, one]));
        let mut m = Match::with_policy(&[limited, after], true);
        m.cast("test.spell");
        m.until_x().expect("asked");
        m.choose(255).expect("accepted");
        let reported = public_faults(&m) + finish(&mut m, &R::No);
        assert_eq!((m.count("Thing"), m.life(P1), reported), (made, 21, 1));
        let v = m.view();
        assert_eq!(v["zones"]["stack"], json!([]));
        assert!(v["zones"]["graveyards"].to_string().contains("test.spell"));
        m.cast("test.after");
        assert_eq!(finish(&mut m, &R::No), 0);
        assert_eq!(m.life(P1), 22);
    }
}

/// REQ-API-002, REQ-CAST-002; CR 107.3f, 603.3: decision test 2. A triggered ability exceeds the
/// limit on two turns, and each resolution reports it once.
#[test]
fn req_api_002_limited_trigger_on_two_turns() {
    // The end step of the first turn and the upkeep of the second.
    let at = |id: &str, step: &str| {
        json!({"kind":"TRIGGERED","abilityId":id,
            "trigger":{"mode":"PHASE_STEP","step":step,"whose":{"ref":"ACTIVE_PLAYER"}},
            "effect":[things(square()), gain(lit(1))]})
    };
    let abilities = json!([at("end", "END"), at("upkeep", "UPKEEP")]);
    let d = card("test.device", "Artifact", "{0}", abilities);
    let mut m = Match::with_policy(&[d], true);
    m.cast("test.device");
    let mut reported = 0;
    for turn in 1..=2 {
        let mut asked = false;
        for _ in 0..80 {
            let q = m.question();
            if q.reason.cr == super::super::undefined_x::UNDEFINED_X_RULE {
                m.answer(number(255));
                asked = true;
            } else {
                m.default();
            }
            reported += public_faults(&m);
            if asked && m.life(P1) == 20 + turn {
                break;
            }
        }
        assert_eq!((m.life(P1), reported), (20 + turn, turn as usize));
        assert_eq!(m.count("Thing"), 0);
    }
}

/// REQ-CORE-006, REQ-API-002, REQ-API-005, REQ-API-003, REQ-NET-004: decision test 3 and
/// everything the engine keeps about the work of a resolution is derived. A choice in the middle
/// of a limited resolution gives the same state, checkpoint, tokens and faults after a save, a
/// fork and a replay, also with a sandbox command while the question is open.
#[test]
fn req_core_006_limited_resolution_survives_save_fork_and_replay() {
    use crate::sandbox::{SandboxCommand, SandboxRequest};
    // A limit is hit before the question and another one after it. The match shows the state before the whole resolution as long
    // as a question of it is open, so the fault is reported with the answer.
    let d = spell(json!([
        draw("CONTROLLER", 1),
        things(lit(3)),
        things(lit(5000)),
        may(gain(lit(1))),
        things(lit(4094)),
        things(lit(2)),
        gain(lit(1))
    ]));
    // With two cards left in the library, and the spell in hand.
    let mut m = (0..)
        .map(|seed| Match::with_library(std::slice::from_ref(&d), true, 2, seed))
        .find(|m| m.offers("test.spell").is_some())
        .expect("some seed");
    m.cast("test.spell");
    let mut reported = 0;
    while !matches!(
        m.question().payload,
        ChoicePayload::ChooseOptionalTrigger { .. }
    ) {
        m.default();
        reported += public_faults(&m);
    }
    assert_eq!(reported, 0, "not before the resolution goes on");
    let hand = |m: &Match| {
        m.view()["zones"]["hands"]["PLAYER_1"]
            .as_array()
            .map(Vec::len)
    };
    let held = hand(&m);
    let saved = m.e.serialize_state(m.id).expect("saved");
    let direct = m.id;
    for sandboxed in [false, true] {
        let mut ids = vec![
            m.e.deserialize_state(&saved).expect("restored"),
            m.e.deserialize_state(&saved).expect("restored"),
        ];
        let start = if sandboxed { ids[0] } else { direct };
        ids.push(
            m.e.fork_match(start, ForkOptions::default())
                .expect("forked"),
        );
        if !sandboxed {
            ids.push(direct);
        }
        let mut seen = vec![];
        for id in ids {
            m.id = id;
            if sandboxed {
                let request = SandboxRequest {
                    command: SandboxCommand::MutatePlayer {
                        player: P1,
                        mutations: vec![crate::sandbox::PlayerMutation::SetLife(33)],
                    },
                    run_sba_and_triggers_after: false,
                };
                m.e.execute_sandbox_command(id, &request).expect("command");
                assert_eq!(public_faults(&m), 0);
            }
            m.answer(R::Yes);
            let now = public_faults(&m);
            assert_eq!(now + finish(&mut m, &R::Yes), 1, "once");
            assert_eq!(m.count("Thing"), 5);
            assert_eq!(m.life(P1), if sandboxed { 35 } else { 22 });
            assert_eq!(hand(&m), held.map(|n| n + 1), "the draw stays");
            let checkpoint = m.e.replay_checkpoint(id).expect("session");
            seen.push((m.hash(), checkpoint));
        }
        assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
        if sandboxed {
            continue;
        }
        let log = m.e.export_replay_log(direct).expect("log");
        let mut other = RulesEngine::new();
        // The log pins the inline definition of the tokens too.
        let (w, source) = world(3, 0);
        let token = with_choices(w, |w, c| {
            run(w, c, source, things(lit(1)));
            let token = *w.permanents.ids().last().expect("token");
            let card = w.zones.object(token).expect("token").card;
            w.defs[&card].clone()
        });
        let mut cards = vec![token];
        for id in ["test.spell", "test.filler"] {
            cards.push(m.e.card_definition(id).expect("registered").clone());
        }
        let loaded = other.load_replay_log(&log, &cards, None).expect("loads");
        let loaded = loaded
            .session
            .unwrap_or_else(|| panic!("{:?}", loaded.drift));
        let state = json!(other.get_omniscient_state(loaded).expect("state"));
        assert_eq!(state["stateHash"], seen[0].0);
        assert_eq!(other.replay_checkpoint(loaded).expect("session"), seen[0].1);
    }
}

/// REQ-CORE-006, REQ-DSL-010: the objects made before a question count after it, because the
/// resolution runs again from its start with the answer.
#[test]
fn req_core_006_object_count_survives_a_question() {
    use crate::choice::{ChoiceSession, Status};
    let (w, source) = world(3, 0);
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        with_room(w, 5, |w| {
            for i in [
                things(lit(3)),
                may(gain(lit(1))),
                things(lit(3)),
                things(lit(2)),
                things(lit(1)),
            ] {
                let i: Instruction = serde_json::from_value(i).expect("instruction");
                w.instruction(c, &environment::context(P1, source), &i)?;
            }
            Ok(())
        })
    })
    .expect("starts");
    let request = session.pending().expect("asked").request_id;
    session.submit(request, R::Yes).expect("accepted");
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished")
    };
    assert_eq!((made(state), life(state, P1)), (5, 21));
    assert_eq!(faults(state).len(), 1);
}

/// REQ-API-002: decision test 8. A timeout gets past the limit as an answer does.
#[test]
fn req_api_002_timeout_gets_past_a_limit() {
    let d = spell(json!([may(gain(lit(1))), things(lit(5000)), gain(lit(1))]));
    let mut m = Match::with_policy(&[d], true);
    m.cast("test.spell");
    while !matches!(
        m.question().payload,
        ChoicePayload::ChooseOptionalTrigger { .. }
    ) {
        m.default();
    }
    m.e.submit_timeout(m.id, P1).expect("goes on");
    assert_eq!(public_faults(&m), 1);
    finish(&mut m, &R::No);
    assert_eq!((m.count("Thing"), m.life(P1)), (0, 21));
}

/// REQ-ING-008, REQ-ING-010: registration still refuses a definition that hits a limit, with the
/// text of the limit as its fault.
#[test]
fn req_ing_008_limits_are_refused_at_registration() {
    let faults = |effect: &Value| {
        let mut e = RulesEngine::new();
        e.register_card_definitions(vec![spell(json!([effect]))]);
        let found = e.card_definition("test.spell").expect("card");
        let refused = found.support_status == SupportStatus::Unsupported;
        let faults = e.get_card_support_report()[0].faults.clone();
        assert_eq!(refused, !faults.is_empty());
        faults
    };
    let truth = json!({"pred":"COMPARE","cmp":"EQ","lhs":lit(1),"rhs":lit(1)});
    let endless = json!({"op":"REPEAT_WHILE","cond":truth,"maxIter":3,"body":[gain(lit(1))]});
    let each = json!({"op":"REPEAT","times":"X","body":[things(json!("X"))]});
    for (effect, text) in [
        (
            things(lit(4097)),
            "token count 4097 is above the limit of 4096",
        ),
        (endless, "REPEAT_WHILE exceeded maxIter 3"),
        (repeat(4097, json!([gain(lit(1))])), "REPEAT count 4097"),
        (things(square()), "with X = 255: "),
        (each, "with X = 255: more than 4096 objects created"),
    ] {
        let faults = faults(&effect);
        assert!(
            faults.iter().any(|f| f.contains(text)),
            "{effect}: {faults:?}"
        );
    }
    assert_eq!(faults(&things(lit(3))), Vec::<String>::new());
}

// ---------------------------------------------------------------------------------------------
// The state-based actions of ending the turn or the combat phase
// ---------------------------------------------------------------------------------------------

/// Player 1 has a 2/2 that never goes to the graveyard: `instead` happens. Player 1 then casts a
/// spell that deals 2 damage to it and ends the turn or the combat phase (unless `end` is
/// [`ENDS_NOTHING`]), and both players pass.
/// Returns the match before the last pass.
fn undying(instead: Value, end: &str) -> Match {
    let creature = card(
        "test.undying",
        "Creature",
        "{0}",
        json!([
        {"kind":"REPLACEMENT","abilityId":"stay",
            "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[instead]}]}]),
    );
    let mut effect = json!([
        {"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":lit(2),
            "recipients":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},
        {"op":"NATIVE_EFFECT","id":end,"version":1,"params":{}},
        gain(lit(100))]);
    if end == ENDS_NOTHING {
        effect.as_array_mut().expect("list").truncate(1);
    }
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":effect}]);
    let mut m = Match::with_policy(&[creature, card("test.end", "Instant", "{0}", run)], false);
    // The first priority is in the upkeep, where only the instant is offered.
    while m.offers("test.undying").is_none() {
        m.default();
    }
    m.cast("test.undying");
    assert_eq!(m.until_x(), None);
    if end == "native.turn.end_combat" {
        for _ in 0..40 {
            if m.view()["turnInfo"]["phase"] == "COMBAT" && m.offers("test.end").is_some() {
                break;
            }
            m.default();
        }
    }
    m.cast("test.end");
    while !(m.question().chooser == P2
        && matches!(m.question().payload, ChoicePayload::PriorityAction { .. }))
    {
        m.default();
    }
    m
}

const ENDS: [&str; 2] = ["native.turn.end_turn", "native.turn.end_combat"];
/// For [`undying`]: the spell only deals its damage, so the heartbeat makes the checks.
const ENDS_NOTHING: &str = "";

/// REQ-LOOP-001, REQ-TURN-003, REQ-API-002; CR 104.4b, 725.1c, 725.2c: a position that repeats
/// while the turn or the combat phase ends is a mandatory loop, so the game is a draw.
#[test]
fn req_loop_001_ending_the_turn_in_a_loop_is_a_draw() {
    for end in ENDS {
        let mut m = undying(gain(lit(0)), end);
        let over = m.try_answer(R::PassPriority).expect("accepted");
        let over = over.expect("drawn");
        assert_eq!(over.reason, crate::api::GameOverReason::Draw, "{end}");
        assert_eq!(m.life(P1), 20);
    }
}

/// REQ-LOOP-001, REQ-TURN-003, REQ-API-002, REQ-CORE-006; CR 104.4b, 725.1c, 725.2c: a chain in
/// which only a number that nothing reads grows is a draw as well, after a few checks. A match
/// that was saved, forked or left to a timeout ends the same way with the same state.
#[test]
fn req_loop_001_ending_the_turn_while_a_number_grows_is_a_draw() {
    for end in ENDS {
        for instead in [
            gain(lit(1)),
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":lit(1)}),
        ] {
            let mut m = undying(instead, end);
            let saved = m.e.serialize_state(m.id).expect("saved");
            let restored = m.e.deserialize_state(&saved).expect("restored");
            let late = m.e.deserialize_state(&saved).expect("restored");
            let forked =
                m.e.fork_match(m.id, ForkOptions::default())
                    .expect("forked");
            let mut seen = vec![];
            for id in [m.id, restored, forked, late] {
                m.id = id;
                let over = if id == late {
                    m.e.submit_timeout(id, P2).expect("accepted").game_over
                } else {
                    m.try_answer(R::PassPriority).expect("accepted")
                };
                let over = over.expect("drawn");
                assert_eq!(over.reason, crate::api::GameOverReason::Draw, "{end}");
                assert!(over.winners.is_empty() && over.losers.is_empty());
                assert!(m.life(P1) < 25, "{}", m.life(P1));
                assert_eq!(public_faults(&m), 0);
                seen.push(m.hash());
            }
            assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
        }
    }
}

/// REQ-LOOP-001, REQ-TURN-002, REQ-TURN-003, REQ-API-002, REQ-CORE-006; CR 725.1c, 725.2c: a chain
/// of state-based actions that never repeats pauses the match, with one fault, and nothing more is
/// done. The answer is accepted, a timeout and a restored match do the same.
#[test]
fn req_loop_001_ending_the_turn_in_an_endless_chain_pauses() {
    RUN_LIMITS.set(Some((12, 500)));
    for end in ENDS {
        // The amount reads the life total, so nothing shows that the chain never ends.
        let one = json!({"MATH":{"op":"MIN","lhs":lit(1),
            "rhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}}});
        let mut m = undying(gain(one), end);
        let saved = m.e.serialize_state(m.id).expect("saved");
        let restored = m.e.deserialize_state(&saved).expect("restored");
        let late = m.e.deserialize_state(&saved).expect("restored");
        let mut seen = vec![];
        for id in [m.id, restored, late] {
            m.id = id;
            if id == late {
                m.e.submit_timeout(id, P2).expect("accepted");
            } else {
                assert_eq!(m.try_answer(R::PassPriority).expect("accepted"), None);
            }
            assert_eq!(m.e.get_pending_choice(id).expect("session"), None);
            let events = json!(
                m.e.get_domain_events(id, Viewer::Spectator)
                    .expect("events")
            );
            let events = events.as_array().expect("list").iter();
            let kinds: Vec<_> = events
                .filter(|e| e["type"] == "EngineFaultEvent")
                .map(|e| e["kind"].clone())
                .collect();
            assert_eq!(kinds, [crate::loops::STEP_BUDGET_EXCEEDED], "{end}");
            assert_eq!(
                m.life(P1),
                20 + 12,
                "one for each check, nothing afterwards"
            );
            seen.push((m.hash(), m.e.replay_checkpoint(id).expect("session")));
            // The paused match can be saved again.
            let again = m.e.serialize_state(id).expect("saved");
            let again = m.e.deserialize_state(&again).expect("restored");
            assert_eq!(m.e.get_pending_choice(again).expect("session"), None);
            m.id = again;
            assert_eq!(m.hash(), seen[0].0);
        }
        assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
    }
    RUN_LIMITS.set(None);
}

/// REQ-TURN-003, REQ-LOOP-001; CR 725.1c, 725.2c, 704.5a: a chain that ends by itself, here
/// because the player has no life left, ends the game as usual.
#[test]
fn req_turn_003_ending_the_turn_in_a_finite_chain_loses() {
    let lose = json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)});
    for end in ENDS {
        let mut m = undying(lose.clone(), end);
        let over = m.try_answer(R::PassPriority).expect("accepted");
        let over = over.expect("lost");
        assert_eq!((over.losers, over.winners), (vec![P1], vec![P2]), "{end}");
        assert_eq!(m.life(P1), 0);
    }
}

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003, REQ-API-002, REQ-CORE-001, REQ-CORE-006; SRS 12.1 item
/// 5; CR 704.3, 725.1c, 725.2c: a match pauses exactly at a limit of the run, in the heartbeat and
/// while the turn or the combat phase ends. An answer, a timeout and a restored match give the same
/// state. A match saved during the pause has the same hash, asks nothing and goes on: a player can
/// concede, which ends it as in the original.
#[test]
fn req_loop_001_a_paused_run_can_be_saved_and_goes_on() {
    // The amount reads the life total, so nothing shows that the chain never ends.
    let reads = json!({"MATH":{"op":"MIN","lhs":lit(1),
        "rhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}}});
    // The limits, then the life total and the number of tokens at the pause.
    for (instead, limits, expected) in [
        (gain(reads), (6, 500), (26, 0)),
        (things(lit(1)), (100, 4), (20, 4)),
    ] {
        RUN_LIMITS.set(Some(limits));
        for end in [ENDS_NOTHING, ENDS[0], ENDS[1]] {
            let mut m = undying(instead.clone(), end);
            let saved = m.e.serialize_state(m.id).expect("saved");
            let restored = m.e.deserialize_state(&saved).expect("restored");
            let late = m.e.deserialize_state(&saved).expect("restored");
            let mut seen = vec![];
            for id in [m.id, restored, late] {
                m.id = id;
                if id == late {
                    m.e.submit_timeout(id, P2).expect("accepted");
                } else {
                    assert_eq!(m.try_answer(R::PassPriority).expect("accepted"), None);
                }
                assert_eq!((m.life(P1), m.count("Thing")), expected, "{end}");
                let paused = (m.hash(), m.e.replay_checkpoint(id).expect("session"));
                let copy = m.e.serialize_state(id).expect("saved");
                let copy = m.e.deserialize_state(&copy).expect("restored");
                let mut ended = vec![];
                for id in [id, copy] {
                    m.id = id;
                    assert_eq!(m.e.get_pending_choice(id).expect("session"), None);
                    assert_eq!(m.hash(), paused.0);
                    assert_eq!(m.e.replay_checkpoint(id).expect("session"), paused.1);
                    let over = m.e.concede(id, P1).expect("accepted").game_over;
                    let over = over.expect("over");
                    assert_eq!((over.winners, over.losers), (vec![P2], vec![P1]));
                    ended.push(m.hash());
                }
                assert_eq!(ended[0], ended[1]);
                seen.push((paused, ended));
            }
            assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
        }
    }
    RUN_LIMITS.set(None);
}
