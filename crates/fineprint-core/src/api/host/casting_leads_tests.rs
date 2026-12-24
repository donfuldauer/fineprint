// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Casting and targeting regressions in the live host: targets that depend on X, permissions to
//! cast from the library, a warped card, a granted equip ability and a waterbend payment made
//! during a resolution. Synthetic definitions only.
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, Status};
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use crate::mana::{ManaType, ManaUnit};
use crate::resolve::ResolveState;
use fineprint_dsl::ability::{AbilityAST, Layer};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).expect("object").card;
    &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
}

/// The main phase of player 1's first turn.
fn main_phase(w: &mut World) {
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(1);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    w.play.rules = w.live_rules().expect("rules");
}

/// Makes the front face of `id` one of type `ty` with this cost and these abilities.
fn become_card(w: &mut World, id: ObjectId, ty: &str, cost: &str, abilities: Value) {
    let f = face_mut(w, id);
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    f.mana_cost = ManaCostDSL::parse(cost).ok();
    f.abilities = serde_json::from_value::<Vec<AbilityAST>>(abilities).expect("abilities");
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
}

/// A new card of `owner` in `zone`, a 2/2 creature until it is changed.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .expect("object");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).expect("enters");
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .expect("stamp");
    }
    id
}

fn add_mana(w: &mut World, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1)
            .add(ManaUnit::new(ManaType::Colorless, source));
    }
}

fn casts(w: &World, p: PlayerId, object: ObjectId) -> Vec<String> {
    w.priority_actions(p)
        .into_iter()
        .filter_map(|a| match a {
            ChoiceResponse::InitiateCast {
                object: o,
                cast_mode,
                ..
            } if o == object => Some(cast_mode),
            _ => None,
        })
        .collect()
}

fn cast(object: ObjectId, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: mode.into(),
    }
}

/// Performs `action` for player 1. The announced X is `x` and the alternative cost the first one
/// there is; every other question gets its default.
/// `seen` looks at the state and the player asked at every question.
fn act(
    w: World,
    action: ChoiceResponse,
    x: u64,
    mut seen: impl FnMut(&World, &ChoicePayload),
) -> World {
    let tap = Tap::default();
    let cell = tap.clone();
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let result = w.take_action(P1, &action, c);
        write_tap(&cell, Some(w.clone()));
        result
    })
    .expect("starts");
    while let Some(request) = session.pending().cloned() {
        seen(&read_tap(&tap).expect("state"), &request.payload);
        let mut answer = request.default_on_timeout.clone();
        if let ChoicePayload::ChooseCostsAndX {
            alternative_costs, ..
        } = &request.payload
            && let ChoiceResponse::ConfigureCosts {
                alternative,
                x: value,
                ..
            } = &mut answer
        {
            *alternative = (!alternative_costs.is_empty()).then_some(0);
            *value = value.map(|_| x);
        }
        session.submit(request.request_id, answer).expect("answer");
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not finished")
    };
    state.clone()
}

/// One target creature whose power is compared with X.
fn x_target(cmp: &str) -> Value {
    json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"POWER","cmp":cmp,"value":"X"}]}}])
}

fn destroy() -> Value {
    json!([{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}])
}

fn x_spell() -> Value {
    json!([{"kind":"SPELL","abilityId":"run","targets":x_target("LE"),"effect":destroy()}])
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 601.2c, 107.3a: a spell whose target depends on X is
/// offered exactly while one payable X gives it a legal target; choosing another X reverses it.
#[test]
fn req_cast_001_spell_with_a_target_that_depends_on_x() {
    let (mut w, own) = world(1, 1);
    become_card(&mut w, own, "Artifact", "{0}", json!([]));
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).expect("card").card;
    become_card(&mut w, object, "Instant", "{X}{1}", x_spell());
    let victim = put(&mut w, P2, ZoneKind::Battlefield);
    let victim_card = w.zones.object(victim).expect("victim").card;
    main_phase(&mut w);
    add_mana(&mut w, 2);
    // X can be at most 1 here, and the creature has power 2.
    assert!(casts(&w, P1, object).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);

    let failed = act(w.clone(), cast(object, "NORMAL"), 1, |_, _| {});
    assert!(failed.play.reversed);
    let back = failed.zones.object_of_card(card).expect("card");
    assert_eq!(
        failed.zones.object(back).expect("card").zone,
        ZoneId::Hand(P1)
    );
    assert_eq!(failed.mana_pool(P1).len(), 3);

    let done = act(w, cast(object, "NORMAL"), 2, |_, _| {});
    assert!(!done.play.reversed);
    let spell = done.play.stack.last().expect("spell").id;
    assert_eq!(done.play.stack[0].targets.len(), 1);
    // CR 608.2b: the target is judged again with the announced X.
    for grows in [false, true] {
        let mut w = done.clone();
        if grows {
            let f = face_mut(&mut w, victim);
            f.power = Some(fineprint_dsl::card::ValueExpressionAST::Literal(3));
        }
        let mut c = ChoiceContext::auto_default();
        assert_eq!(w.stack_top(), Some(spell));
        w.resolve_top(&mut c).expect("resolves");
        let id = w.zones.object_of_card(victim_card).expect("card");
        let alive = w.zones.object(id).expect("card").zone == ZoneId::Battlefield;
        assert_eq!(alive, grows);
    }
}

/// REQ-CAST-001, REQ-API-002; CR 602.2b, 601.2c, 107.3k: the same for an activated ability.
#[test]
fn req_cast_001_ability_with_a_target_that_depends_on_x() {
    let (mut w, source) = world(1, 0);
    let ability = json!([{"kind":"ACTIVATED","abilityId":"zap",
        "cost":[{"cost":"PAY_MANA","mana":"{X}"}],"targets":x_target("EQ"),"effect":destroy()}]);
    become_card(&mut w, source, "Artifact", "{0}", ability);
    let victim = put(&mut w, P2, ZoneKind::Battlefield);
    main_phase(&mut w);
    let zap = ChoiceResponse::Activate {
        object: source,
        ability_id: "zap".into(),
    };
    add_mana(&mut w, 1);
    assert!(!w.priority_actions(P1).contains(&zap));
    add_mana(&mut w, 2);
    assert!(w.priority_actions(P1).contains(&zap));
    assert!(act(w.clone(), zap.clone(), 3, |_, _| {}).play.reversed);
    let mut w = act(w, zap, 2, |_, _| {});
    assert!(!w.play.reversed);
    assert_eq!(w.mana_pool(P1).len(), 1);
    w.resolve_top(&mut ChoiceContext::auto_default())
        .expect("resolves");
    assert!(w.permanents.get(victim).is_none());
}

/// REQ-CAST-001, REQ-API-002; CR 107.3b, 107.3f, 601.2b: without paying the mana cost X is only 0
/// for a spell with an {X} in it, and any number for a spell without one.
#[test]
fn req_cast_001_x_is_zero_when_the_mana_cost_is_not_paid() {
    for (cmp, cost, offered, range) in [
        ("GE", "{X}", true, (0, 0)),
        ("LE", "{X}", false, (0, 0)),
        ("GE", "{1}", true, (0, 255)),
    ] {
        let (mut w, own) = world(1, 1);
        become_card(&mut w, own, "Artifact", "{0}", json!([]));
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let run = json!([{"kind":"SPELL","abilityId":"run","targets":x_target(cmp),
            "effect":destroy()}]);
        become_card(&mut w, object, "Instant", cost, run);
        put(&mut w, P2, ZoneKind::Battlefield);
        main_phase(&mut w);
        add_mana(&mut w, 5);
        assert_eq!(casts(&w, P1, object), ["NORMAL"]);
        let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.cast_nested(c, P1, object, Some(vec![]))
        })
        .expect("starts");
        let mut ranges = vec![];
        let mut session = session;
        while let Some(request) = session.pending().cloned() {
            if let ChoicePayload::ChooseCostsAndX { x_range, .. } = &request.payload {
                ranges.push(*x_range);
            }
            session
                .submit_default(request.request_id)
                .expect("answered");
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("not finished")
        };
        assert_eq!(state.play.stack.len(), usize::from(offered), "{cmp} {cost}");
        assert!(ranges.iter().all(|r| *r == Some(range)), "{ranges:?}");
    }
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 700.2a: a mode whose target depends on X counts as
/// legal with the X that makes it so, if its own cost is payable with that X.
#[test]
fn req_cast_001_modes_with_targets_that_depend_on_x() {
    for (mana, offered) in [(2, false), (3, true)] {
        let (mut w, own) = world(1, 1);
        become_card(&mut w, own, "Artifact", "{0}", json!([]));
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let mut dead = x_target("LE");
        dead[0]["selector"]["conditions"][1] =
            json!({"pred":"POWER","cmp":"LT","value":{"LITERAL":0}});
        let run = json!([{"kind":"SPELL","abilityId":"run","effect":[],"modes":{"min":1,"max":1,
            "modes":[{"id":"free","targets":dead,"effect":destroy()},
                {"id":"taxed","targets":x_target("LE"),"effect":destroy(),
                 "cost":[{"cost":"PAY_MANA","mana":"{1}"}]}]}}]);
        become_card(&mut w, object, "Instant", "{X}", run);
        put(&mut w, P2, ZoneKind::Battlefield);
        main_phase(&mut w);
        add_mana(&mut w, mana);
        assert_eq!(!casts(&w, P1, object).is_empty(), offered, "{mana}");
    }
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 734.1: a range of more than 4096 values is not searched
/// (CR-014). The spell is offered while it is payable at all; the announcement decides.
#[test]
fn req_cast_001_x_range_over_the_budget_is_offered() {
    let (mut w, own) = world(1, 1);
    become_card(&mut w, own, "Artifact", "{0}", json!([]));
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    become_card(&mut w, object, "Instant", "{X}", x_spell());
    main_phase(&mut w);
    // No creature at all: no X helps.
    add_mana(&mut w, 4095);
    assert!(casts(&w, P1, object).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    face_mut(&mut w, object).mana_cost = ManaCostDSL::parse("{X}{G}").ok();
    assert!(casts(&w, P1, object).is_empty());
}

/// The state as it is when a player receives priority (CR 117.5).
fn settle(w: &mut World) {
    let placed = w.place_triggers(&[P1, P2], &mut ChoiceContext::auto_default());
    assert_eq!(placed.expect("placed").stacked.len(), 0);
}

fn library_rules(what: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"top","effects":what}])
}

fn cast_rule() -> Value {
    json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"LIBRARY"})
}

fn land_rule() -> Value {
    json!({"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":"LIBRARY"})
}

/// What `viewer` sees of the library of player 1, and whether anything they see names `def`.
fn seen_library(w: &World, viewer: crate::view::Viewer, def: &str) -> (Value, bool) {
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
    let view = crate::view::project_view(&source, viewer).expect("view");
    let json = serde_json::to_value(&view).expect("json");
    let names = json.to_string().contains(def);
    let known = &view.zones.libraries["PLAYER_1"].known_positions;
    (serde_json::to_value(known).expect("json"), names)
}

/// Player 1's main phase with a source of `rules` and a library of `n` cards named
/// "test.top.0" (the top), "test.top.1" and so on. Every one is an instant for {1}.
fn library_world(rules: Value, n: u32) -> (World, ObjectId, Vec<ObjectId>) {
    let (mut w, source) = world(n, 0);
    become_card(&mut w, source, "Artifact", "{0}", rules);
    let library = w.library(P1);
    for (i, &id) in library.iter().enumerate() {
        let run = json!([{"kind":"SPELL","abilityId":"run","effect":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]);
        become_card(&mut w, id, "Instant", "{1}", run);
        let card = w.zones.object(id).expect("card").card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("card");
        def.card_def_id = format!("test.top.{i}");
    }
    main_phase(&mut w);
    settle(&mut w);
    (w, source, library)
}

/// REQ-DSL-010, REQ-CORE-004, REQ-NET-001; CR 601.3, 401.2, 401.5: a permission covers the top
/// card of the player's own library, which that player alone sees. The next card stays unknown
/// until the cast is finished.
#[test]
fn req_dsl_010_cast_the_top_card_of_the_library() {
    use crate::view::Viewer;
    let (mut w, source, library) = library_world(library_rules(json!([cast_rule()])), 3);
    assert_eq!(casts(&w, P1, library[0]), Vec::<String>::new());
    add_mana(&mut w, 2);
    assert_eq!(casts(&w, P1, library[0]), ["NORMAL"]);
    for &other in w.library(P2).iter().chain(&library[1..]) {
        assert!(casts(&w, P1, other).is_empty());
    }
    assert!(casts(&w, P2, library[0]).is_empty());
    assert!(casts(&w, P2, w.library(P2)[0]).is_empty());
    let own = seen_library(&w, Viewer::Player(P1), "test.top.1");
    assert_eq!(own, (json!({"0":"test.top.0"}), false));
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        assert_eq!(seen_library(&w, viewer, "test.top"), (Value::Null, false));
    }
    let mut asked = 0;
    let mut w = act(w, cast(library[0], "NORMAL"), 0, |w, _| {
        asked += 1;
        assert!(!seen_library(w, Viewer::Player(P1), "test.top.1").1);
    });
    assert!(asked > 0);
    assert_eq!(w.library(P1), &library[1..]);
    assert!(!seen_library(&w, Viewer::Player(P1), "test.top.1").1);
    assert!(casts(&w, P1, library[1]).is_empty());
    settle(&mut w);
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({"0":"test.top.1"}), false));
    assert_eq!(casts(&w, P1, library[1]), ["NORMAL"]);
    // Without the permission nothing is offered. The card was seen, so it stays known until the
    // library changes; the next one is not.
    w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .expect("moved");
    settle(&mut w);
    assert!(casts(&w, P1, library[1]).is_empty());
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({"0":"test.top.1"}), false));
    w.execute_one(GameEvent::Draw { player: P1 }).expect("draw");
    settle(&mut w);
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({}), false));
}

/// REQ-DSL-010, REQ-CORE-004; CR 734.1, 601.2: a reversed cast puts the card back on top, also
/// when a mana ability drew cards meanwhile and is not reversed.
#[test]
fn req_dsl_010_reversed_cast_from_the_library() {
    let (mut w, _, library) = library_world(library_rules(json!([cast_rule()])), 3);
    let device = put(&mut w, P1, ZoneKind::Battlefield);
    let make = json!([{"kind":"ACTIVATED","abilityId":"make","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
        "id":"native.mana.reveal_top","version":1,"params":{"mana":"{G}","life":0}}]}]);
    become_card(&mut w, device, "Artifact", "{0}", make);
    settle(&mut w);
    let top = library[0];
    let card = w.zones.object(top).expect("card").card;
    for draw in [false, true] {
        let mut w = w.clone();
        if !draw {
            add_mana(&mut w, 1);
        }
        assert_eq!(casts(&w, P1, top), ["NORMAL"]);
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.take_action(P1, &cast(top, "NORMAL"), c)
            })
            .expect("starts");
        let mut used = !draw;
        while let Some(request) = session.pending().cloned() {
            let answer = if let ChoicePayload::PayManaAndCosts { .. } = &request.payload {
                if std::mem::replace(&mut used, true) {
                    ChoiceResponse::CancelAndRollback
                } else {
                    ChoiceResponse::PayCosts {
                        mana_abilities: vec![(device, "make".into())],
                        methods: vec![],
                        auto_pay: false,
                    }
                }
            } else {
                request.default_on_timeout.clone()
            };
            session.submit(request.request_id, answer).expect("answer");
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("not finished")
        };
        assert!(state.play.reversed);
        let now = state.library(P1);
        assert_eq!(now[0], top, "draw {draw}");
        assert_eq!(state.zones.object(top).expect("card").card, card);
        assert_eq!(now.len(), if draw { 2 } else { 3 });
        let hand = state.zones.contents(ZoneId::Hand(P1));
        assert_eq!(hand.len(), usize::from(draw));
        let mut state = state.clone();
        settle(&mut state);
        let known = state.play.knowledge.position_known(&state.zones, P1, P1);
        assert_eq!(known.get(&0), Some(&top));
    }
}

/// REQ-DSL-010; CR 601.3b, 601.3e, 702.8a, 118.9: the filter describes the spell as it would be
/// cast, the timing is that of the card, and an alternative cost not bound to a zone may be paid.
#[test]
fn req_dsl_010_library_permission_filter_timing_and_costs() {
    let only = |kind: &str| {
        let mut rule = cast_rule();
        rule["objects"] = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":kind}});
        library_rules(json!([rule]))
    };
    let mana = |s: &str| json!({"cost":[{"cost":"PAY_MANA","mana":s}]});
    let keyword = |k: &str, params: Value| json!([{"kind":"KEYWORD","abilityId":"k","keyword":k,"params":params}]);
    let morph = keyword("MORPH", json!({"cost":{"cost":"PAY_MANA","mana":"{1}"}}));
    for (filter, ty, abilities, own_turn, offered) in [
        ("Creature", "Creature", json!([]), true, vec!["NORMAL"]),
        ("Creature", "Creature", json!([]), false, vec![]),
        (
            "Creature",
            "Creature",
            keyword("FLASH", json!({})),
            false,
            vec!["NORMAL"],
        ),
        ("Instant", "Creature", json!([]), true, vec![]),
        // Face down it is a creature spell, whatever the card is.
        ("Creature", "Enchantment", morph, true, vec!["MORPH"]),
        // Bestowed it is not.
        (
            "Creature",
            "Creature",
            keyword("BESTOW", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
        (
            "Creature",
            "Creature",
            keyword("DASH", mana("{1}")),
            true,
            vec!["DASH", "NORMAL"],
        ),
        // These costs are bound to the hand and to the graveyard.
        (
            "Creature",
            "Creature",
            keyword("WARP", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
        (
            "Creature",
            "Creature",
            keyword("FLASHBACK", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
    ] {
        let (mut w, _, library) = library_world(only(filter), 2);
        become_card(&mut w, library[0], ty, "{2}", abilities.clone());
        put(&mut w, P2, ZoneKind::Battlefield);
        add_mana(&mut w, 5);
        if !own_turn {
            w.game.set_active_player(Some(P2)).expect("player");
        }
        settle(&mut w);
        assert_eq!(
            casts(&w, P1, library[0]),
            offered,
            "{filter} {ty} {abilities} {own_turn}"
        );
    }
}

/// REQ-DSL-010, REQ-CORE-004; CR 116.2a, 305.2, 401.5: a land is played from the top at the
/// normal time and within the normal number; the new top card is known only afterwards.
#[test]
fn req_dsl_010_play_the_top_land_of_the_library() {
    let (mut w, _, library) = library_world(library_rules(json!([land_rule()])), 3);
    let plays = |w: &World, id| {
        w.priority_actions(P1)
            .iter()
            .any(|a| matches!(a, ChoiceResponse::PlayLand { object, .. } if *object == id))
    };
    assert!(!plays(&w, library[0]));
    for &id in &library {
        become_card(&mut w, id, "Land", "{0}", json!([]));
    }
    assert!(plays(&w, library[0]) && !plays(&w, library[1]));
    w.game.set_active_player(Some(P2)).expect("player");
    assert!(!plays(&w, library[0]));
    w.game.set_active_player(Some(P1)).expect("player");
    let play = ChoiceResponse::PlayLand {
        object: library[0],
        face_index: 0,
    };
    let mut w = act(w, play, 0, |_, _| {});
    assert!(w.play.knowledge.position_known(&w.zones, P1, P1).is_empty());
    settle(&mut w);
    assert_eq!(
        w.play
            .knowledge
            .position_known(&w.zones, P1, P1)
            .get(&0)
            .copied(),
        Some(library[1])
    );
    assert!(!plays(&w, library[1]));
    w.play.lands.clear();
    assert!(plays(&w, library[1]));
}

/// REQ-DSL-010, REQ-CORE-006; CR 601.3: a permission that names no zone does not reach the
/// library, and without one for the library nothing is recorded.
#[test]
fn req_dsl_010_permission_without_the_library() {
    for zone in [None, Some("EXILE")] {
        let mut rule = cast_rule();
        let map = rule.as_object_mut().expect("rule");
        map.remove("zone");
        if let Some(zone) = zone {
            map.insert("zone".into(), zone.into());
        }
        let (mut w, _, library) = library_world(library_rules(json!([rule])), 2);
        let before = w.state_hash();
        settle(&mut w);
        assert_eq!(w.state_hash(), before);
        add_mana(&mut w, 1);
        assert!(casts(&w, P1, library[0]).is_empty());
        assert!(w.play.knowledge.position_known(&w.zones, P1, P1).is_empty());
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.185a, 118.9, 118.9a: a warped card in exile is cast for its
/// mana cost or an alternative cost that is not bound to a zone, never for its warp cost. A
/// permission with a cost of its own offers nothing else.
#[test]
fn req_dsl_014_warped_card_offers_its_other_costs() {
    let mana = |s: &str| json!({"cost":[{"cost":"PAY_MANA","mana":s}]});
    for (kind, ago, mana_pool, offered) in [
        ("WARPED", 1, 5, vec!["DASH", "WARPED"]),
        ("WARPED", 1, 1, vec!["DASH"]),
        ("WARPED", 0, 5, vec![]),
        ("PLOT", 1, 5, vec!["PLOT"]),
        ("FORETELL", 1, 5, vec!["FORETELL"]),
        ("AIRBEND", 1, 5, vec!["AIRBEND"]),
    ] {
        let (mut w, _) = world(1, 0);
        let object = put(&mut w, P1, ZoneKind::Exile);
        let keyword = |id: &str, k: &str, cost: &str| json!({"kind":"KEYWORD","abilityId":id,"keyword":k,"params":mana(cost)});
        let list = json!([
            keyword("a", "WARP", "{0}"),
            keyword("b", "DASH", "{1}"),
            keyword("c", "FLASHBACK", "{0}"),
            keyword("d", "FORETELL", "{2}")
        ]);
        become_card(&mut w, object, "Creature", "{3}", list);
        main_phase(&mut w);
        let turn = w.game.turn().turn_number() - ago;
        w.play.exiled.insert(object, (P1, turn, kind.into()));
        add_mana(&mut w, mana_pool);
        assert_eq!(casts(&w, P1, object), offered, "{kind} {ago} {mana_pool}");
        if offered.contains(&"DASH") {
            let done = act(w, cast(object, "DASH"), 0, |_, _| {});
            assert!(!done.play.reversed);
            assert_eq!(done.mana_pool(P1).len(), mana_pool - 1);
        }
    }
}

fn equip(id: &str, luminary: bool) -> Value {
    json!({"kind":"KEYWORD","abilityId":id,"keyword":"EQUIP","params":
        {"cost":[{"cost":"PAY_MANA","mana":"{0}"}],"luminary":luminary}})
}

fn change_abilities(w: &mut World, id: ObjectId, modification: LayerModification) {
    let timestamp = w.game.stamp_resolved_effect().expect("timestamp");
    w.game
        .register_effect(
            ContinuousEffect {
                source: None,
                controller: P2,
                timestamp,
                layer: Layer::L6,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects([id].into()),
                modification,
            },
            None,
        )
        .expect("effect");
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.6d, 702.6e, 113.2c, 602.2a, 704.5n: the ability that is
/// activated, printed or granted, decides whether it attaches to a luminary, and keeps that when
/// its source loses it. The attachment then follows the ordinary rules.
#[test]
fn req_dsl_014_equip_luminary_follows_the_activated_ability() {
    // The printed equip abilities, whether they are lost, the granted one, the activated id, and
    // whether that one is an "equip luminary".
    for (printed, lost, granted, id, special) in [
        (json!([equip("e", true)]), false, None, "e.k0", true),
        (json!([]), false, Some(equip("g", true)), "g.k0", true),
        (
            json!([equip("e", false)]),
            false,
            Some(equip("g", true)),
            "g.k0",
            true,
        ),
        (
            json!([equip("e", false)]),
            false,
            Some(equip("e", true)),
            "e.k0.instance.1",
            true,
        ),
        (
            json!([equip("e", true)]),
            false,
            Some(equip("e", false)),
            "e.k0.instance.1",
            false,
        ),
        (
            json!([equip("e", true)]),
            true,
            Some(equip("e", false)),
            "e.k0",
            false,
        ),
    ] {
        let (mut w, equipment) = world(1, 0);
        become_card(&mut w, equipment, "Artifact", "{0}", printed.clone());
        face_mut(&mut w, equipment).subtypes = vec!["Equipment".into()];
        let luminary = put(&mut w, P1, ZoneKind::Battlefield);
        become_card(&mut w, luminary, "Luminary", "{0}", json!([]));
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Object(luminary),
            kind: "loyalty".into(),
            amount: 3,
        })
        .expect("loyalty");
        let creature = put(&mut w, P1, ZoneKind::Battlefield);
        main_phase(&mut w);
        if lost {
            change_abilities(&mut w, equipment, LayerModification::RemoveAllAbilities);
        }
        if let Some(ability) = &granted {
            let ability = serde_json::from_value(ability.clone()).expect("ability");
            change_abilities(&mut w, equipment, LayerModification::AddAbility(ability));
        }
        let label = format!("{printed} {lost} {granted:?}");
        let activate = ChoiceResponse::Activate {
            object: equipment,
            ability_id: id.into(),
        };
        assert!(w.priority_actions(P1).contains(&activate), "{label}");
        let mut w = act(w, activate, 0, |_, _| {});
        let targets: Vec<_> = w.play.stack[0].targets.iter().map(|t| t.target).collect();
        let host = if special { luminary } else { creature };
        assert_eq!(targets, [ChoiceTarget::Object(host)], "{label}");
        // Losing every ability now changes nothing.
        change_abilities(&mut w, equipment, LayerModification::RemoveAllAbilities);
        let mut c = ChoiceContext::auto_default();
        w.resolve_top(&mut c).expect("resolves");
        let attached = |w: &World| w.permanents.attached_to(equipment);
        let expected = Some(crate::permanent::AttachTarget::Permanent(host));
        assert_eq!(attached(&w), expected, "{label}");
        assert!(w.play.equip_luminaries.is_empty());
        // CR 704.5n. The exception does not outlast the ability.
        w.sba_pass(&mut c).expect("checked");
        assert_eq!(attached(&w).is_none(), special, "{label}");
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 118.12, 118.12a, 106.6, 701.67a, 701.67c: what is paid while
/// something resolves is spent neither on casting a spell nor on activating an ability. The
/// generic part of a waterbend cost can still be paid by tapping, and paying it waterbends.
#[test]
fn req_cast_001_payments_on_resolution_have_a_neutral_purpose() {
    use crate::mana::ManaRestriction;
    let water = |mana: &str| json!({"cost":"WATERBEND","mana":mana});
    let plain = json!({"cost":"PAY_MANA","mana":"{1}"});
    let watcher = json!([{"kind":"TRIGGERED","abilityId":"saw","trigger":{"mode":"EVENT",
        "event":{"kind":"WATERBEND"}},"effect":[]}]);
    // The cost, the tag each mana unit may be spent on, the permanents that can be tapped, whether
    // it can be paid, and how often it waterbends.
    let cases = [
        (json!([plain]), vec![Some("spell")], 0, false, 0),
        (json!([plain]), vec![Some("ability")], 0, false, 0),
        (json!([plain]), vec![None], 0, true, 0),
        (json!([plain]), vec![Some("other")], 0, true, 0),
        (json!([water("{1}")]), vec![Some("spell")], 0, false, 0),
        (json!([water("{1}")]), vec![Some("ability")], 0, false, 0),
        (json!([water("{1}")]), vec![None], 0, true, 1),
        (json!([water("{2}")]), vec![Some("ability")], 2, true, 1),
        (json!([water("{2}")]), vec![None], 1, true, 1),
        (json!([water("{C}")]), vec![Some("ability")], 2, false, 0),
        (json!([plain, water("{1}")]), vec![None, None], 0, true, 1),
        (
            json!([plain, water("{1}")]),
            vec![None, Some("ability")],
            0,
            false,
            0,
        ),
        (
            json!([{"cost":"COMPOSITE","costs":[water("{1}"),
                {"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}]),
            vec![None],
            0,
            true,
            1,
        ),
    ];
    for (cost, mana, tappers, payable, waterbends) in cases {
        let (mut w, source) = world(1, 0);
        become_card(&mut w, source, "Enchantment", "{0}", watcher.clone());
        let mut untapped = vec![];
        for i in 0..tappers {
            let id = put(&mut w, P1, ZoneKind::Battlefield);
            if i == 0 {
                become_card(&mut w, id, "Artifact", "{0}", json!([]));
            }
            untapped.push(id);
        }
        main_phase(&mut w);
        for tag in &mana {
            let mut unit = ManaUnit::new(ManaType::Colorless, source);
            if let Some(tag) = tag {
                unit = unit.restricted(ManaRestriction::only_for([*tag]));
            }
            w.mana_pool_mut(P1).add(unit);
        }
        let label = format!("{cost} {mana:?} {tappers}");
        let run: fineprint_dsl::effect::Instruction = serde_json::from_value(json!({
            "op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
            "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}}]
        }))
        .expect("instruction");
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.instruction(c, &environment::context(P1, source), &run)
            })
            .expect("starts");
        while let Some(request) = session.pending().cloned() {
            let ChoicePayload::PayManaAndCosts { auto_pay, .. } = request.payload else {
                panic!("unexpected question")
            };
            assert_eq!(auto_pay, payable, "{label}");
            let pay = ChoiceResponse::PayCosts {
                auto_pay,
                methods: vec![],
                mana_abilities: vec![],
            };
            session.submit(request.request_id, pay).expect("answer");
        }
        let Status::Done { state: w, .. } = session.status() else {
            panic!("not finished")
        };
        let life = w.game.player(P1).expect("player").life();
        assert_eq!(life < 16, !payable, "{label}");
        assert_eq!(w.play.waiting.len(), waterbends, "{label}");
        let tapped = |id: &ObjectId| w.permanents.get(*id).is_some_and(|p| p.status().tapped);
        let all = payable && tappers > 0;
        assert!(untapped.iter().all(|id| tapped(id) == all), "{label}");
        assert_eq!(
            w.mana_pool(P1).len(),
            if payable && !(tappers == 2) {
                0
            } else {
                mana.len()
            },
            "{label}"
        );
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 701.67c, 602.2b: a waterbend cost of an activated ability
/// waterbends too, once, and only when the activation is not reversed.
#[test]
fn req_cast_001_a_waterbend_activation_cost_waterbends() {
    for (mana, waterbends) in [(1, 1), (0, 0)] {
        let (mut w, source) = world(1, 0);
        let abilities = json!([
            {"kind":"TRIGGERED","abilityId":"saw","trigger":{"mode":"EVENT",
                "event":{"kind":"WATERBEND"}},"effect":[]},
            {"kind":"ACTIVATED","abilityId":"bend","cost":[{"cost":"WATERBEND","mana":"{1}"}],
                "effect":[]}
        ]);
        become_card(&mut w, source, "Enchantment", "{0}", abilities);
        main_phase(&mut w);
        add_mana(&mut w, mana);
        let activate = ChoiceResponse::Activate {
            object: source,
            ability_id: "bend".into(),
        };
        let w = act(w, activate, 0, |_, _| {});
        assert_eq!(w.play.reversed, mana == 0);
        assert_eq!(w.play.waiting.len(), waterbends);
    }
}
