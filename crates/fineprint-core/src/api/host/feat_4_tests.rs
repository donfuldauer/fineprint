// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Linked exile, permissions for exiled cards, and events that something else replaces
//! (REQ-DSL-015, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::silent_shapes::silent;
use super::*;
use crate::actions::ActionHost;
use crate::casting::{CastKind, CastRequest, targeting_allows};
use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, Status};
use crate::effects::{FlowHost, Remembered};
use crate::events::Phase;
use fineprint_dsl::effect::{Instruction, MemoryStore};
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

const LINK: &str = "action.linked.exiled.shared";

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn exiled_with() -> Value {
    json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"LINKED","linkId":LINK})
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn free_creature(w: &mut World, id: ObjectId) {
    face(w, id).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
}

/// A new 2/2 creature card of `owner` in `zone`.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.rebuild_statics().unwrap();
    }
    id
}

/// A world in the first main phase of P1's turn, and P1's permanent, a 2/2 creature.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(6, 1);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.refresh_rules().unwrap();
    (w, source)
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let mut ctx = super::environment::context(P1, source);
    w.install_links(&mut ctx);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
    w.refresh_rules().unwrap();
}

fn until_end_of_turn(effects: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":effects})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn hand(w: &World, p: PlayerId) -> usize {
    w.zones.contents(ZoneId::Hand(p)).len()
}

fn exile(w: &World) -> usize {
    w.zones.contents(ZoneId::Exile).len()
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":n}})
}

fn draw(player: Value, n: i64) -> Value {
    json!({"op":"DRAW","player":player,"count":{"LITERAL":n}})
}

/// `step` on `w`, with the default answer to each question but one: a selection takes all it can.
fn answered(
    w: World,
    step: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
) -> World {
    let mut session = ChoiceSession::start(w, step).unwrap();
    while let Some(q) = session.pending().cloned() {
        let mut answer = q.default_on_timeout.clone();
        if let (
            ChoicePayload::SelectObjectsFromZone { candidates, .. },
            ChoiceResponse::SubmitObjectSelection { objects },
        ) = (&q.payload, &mut answer)
        {
            *objects = candidates[..usize::try_from(q.max).unwrap().min(candidates.len())].to_vec();
        }
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not finished")
    };
    state.clone()
}

/// REQ-DSL-010. CR 607.2a. The cards that a search exiles are the cards exiled with its source.
#[test]
fn req_dsl_010_search_exiles_linked_cards() {
    let search = |to: &str| {
        json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"zones":["LIBRARY"]},
            "count":{"LITERAL":2},"toZone":to,"linkId":LINK})
    };
    assert!(serde_json::from_value::<Instruction>(search("HAND")).is_err());
    let step = op(search("EXILE"));
    assert_eq!(
        serde_json::to_value(&step).unwrap()["linkId"],
        json!(LINK),
        "round trip"
    );
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Exile);
    let ctx = super::environment::context(P1, source);
    let mut w = answered(w, move |w, c| w.instruction(c, &ctx, &step));
    let found = exile(&w) - 1;
    assert!(found > 0);
    let before = hand(&w, P1);
    run(
        &mut w,
        source,
        json!({"op":"MOVE","objects":exiled_with(),"toZone":"HAND"}),
    );
    assert_eq!(hand(&w, P1), before + found);
    assert_eq!(exile(&w), 1, "the other card isn't exiled with it");
}

/// REQ-CAST-002. CR 601.3, 607.2a. A permission for the cards exiled with a permanent reaches cards
/// of other players, and no other card in exile.
#[test]
fn req_cast_002_cast_cards_of_others_exiled_with() {
    let (mut w, source) = main_phase();
    let linked = put(&mut w, P2, ZoneKind::Exile);
    let other = put(&mut w, P2, ZoneKind::Exile);
    free_creature(&mut w, linked);
    free_creature(&mut w, other);
    w.remember(
        Some(source),
        LINK,
        MemoryStore::Linked,
        Remembered::Objects(vec![linked]),
    )
    .unwrap();
    let offered = |w: &World, id| w.cast_candidates(P1).iter().any(|c| c.object == id);
    assert!(!offered(&w, linked));
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.play","effects":[
            {"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"EXILE",
                "players":me(),"objects":exiled_with()}]}]),
    );
    assert!(offered(&w, linked));
    assert!(!offered(&w, other));
    assert!(!w.cast_candidates(P2).iter().any(|c| c.object == linked));
}

/// REQ-CAST-002. CR 601.3. "You may play one of them": the first play uses up the permission.
#[test]
fn req_cast_002_permission_for_one_of_the_cards() {
    let (mut w, source) = main_phase();
    let cards = [
        put(&mut w, P1, ZoneKind::Exile),
        put(&mut w, P1, ZoneKind::Exile),
    ];
    for id in cards {
        free_creature(&mut w, id);
    }
    let grant = |limit: Value| {
        json!({"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"]},"who":me(),
            "duration":{"kind":"UNTIL_END_OF_TURN"},"limit":limit})
    };
    assert!(serde_json::from_value::<Instruction>(grant(json!(0))).is_err());
    run(&mut w, source, grant(json!(1)));
    let offered = |w: &World| {
        let all = w.cast_candidates(P1);
        cards.map(|id| all.iter().any(|c| c.object == id))
    };
    assert_eq!(offered(&w), [true, true]);
    let action = ChoiceResponse::InitiateCast {
        object: cards[0],
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let mut w = answered(w, move |w, c| w.try_take_action(P1, &action, c).map(|_| ()));
    assert_eq!(w.play.stack.len(), 1);
    assert!(w.play.hooks.grants.is_empty());
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(offered(&w), [false, false]);
}

/// REQ-CAST-001. CR 608.2h. A card revealed to pay a cost gives its numbers to the effect.
#[test]
fn req_cast_001_power_of_a_revealed_card() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"ACTIVATED","abilityId":"test.reveal",
            "cost":[{"cost":"REVEAL","selector":{"zones":["HAND"],"pred":"IS_CREATURE"}}],
            "effect":[{"op":"GAIN_LIFE","player":me(),
                "amount":{"MEMORY":"cost.object.revealed.power"}}]}]),
    );
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.reveal".into(),
    };
    let mut w = answered(w, move |w, c| w.try_take_action(P1, &action, c).map(|_| ()));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(life(&w, P1), 22);
}

/// REQ-DSL-005. CR 404.2. The place of a card in its graveyard, counted from the top, is a number.
#[test]
fn req_dsl_005_place_in_the_graveyard() {
    let (mut w, _) = main_phase();
    let cards = [(); 3].map(|()| put(&mut w, P1, ZoneKind::Graveyard));
    let place: ValueExpressionAST =
        serde_json::from_value(json!({"ATTR":{"ref":"SELF","attr":"ZONE_POSITION"}})).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for (i, id) in w
        .zones
        .contents(ZoneId::Graveyard(P1))
        .into_iter()
        .enumerate()
    {
        assert!(cards.contains(&id));
        let ctx = super::environment::context(P1, id);
        let view = crate::interp::InterpEnv::object(&w, id).unwrap();
        let n = crate::interp::eval_value(&w, &ctx, &place).unwrap();
        assert_eq!(n, i64::from(view.zone_position), "card {i}");
        seen.insert(n);
    }
    assert_eq!(seen, [0, 1, 2].into());
}

/// REQ-EVENT-002. CR 603.2, 700.4, 701.21a. "Dies, if it wasn't sacrificed".
#[test]
fn req_event_002_dies_without_a_sacrifice() {
    for (step, want) in [
        (
            json!({"op":"SACRIFICE","player":{"ref":"EACH_OPPONENT"},"count":{"LITERAL":1},
                "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
            0,
        ),
        (
            json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
                "player":{"ref":"EACH_OPPONENT"}}}),
            1,
        ),
    ] {
        let (mut w, source) = main_phase();
        put(&mut w, P2, ZoneKind::Battlefield);
        set(
            &mut w,
            source,
            json!([{"kind":"TRIGGERED","abilityId":"test.dies",
                "trigger":{"mode":"EVENT","event":{"kind":"DIES","filters":{"notSacrificed":true}}},
                "effect":[gain(1)]}]),
        );
        run(&mut w, source, step);
        assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), 1);
        assert_eq!(w.play.waiting.len(), want);
    }
}

/// REQ-DSL-010. CR 701.59a. Evidence can be the price that a player has to pay if able.
#[test]
fn req_dsl_010_mandatory_evidence() {
    let step = json!({"op":"UNLESS","payer":me(),"mandatory":true,
        "cost":[{"cost":"COLLECT_EVIDENCE","n":{"LITERAL":1}}],"body":[],"ifPaid":[gain(3)]});
    assert!(serde_json::from_value::<Instruction>(step).is_ok());
}

/// REQ-CAST-002, REQ-ING-008. CR 601.3. "From your graveyard, but not from anywhere else".
#[test]
fn req_cast_002_cast_from_one_zone_only() {
    let only = |zone: &str| {
        json!({"kind":"STATIC","abilityId":"test.only","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
                "castOnlyFrom":zone}]})
    };
    assert!(silent(&only("BATTLEFIELD"), true).is_some());
    assert_eq!(silent(&only("GRAVEYARD"), true), None);
    let (mut w, _) = main_phase();
    let id = w.zones.contents(ZoneId::Hand(P1))[0];
    free_creature(&mut w, id);
    let offered = |w: &World| w.cast_candidates(P1).iter().any(|c| c.object == id);
    for (zone, want) in [("HAND", true), ("GRAVEYARD", false)] {
        set(&mut w, id, json!([only(zone)]));
        assert_eq!(offered(&w), want, "{zone}");
    }
}

/// REQ-LAYER-003. CR 113.6. An ability that is used from the graveyard is granted to cards there.
#[test]
fn req_layer_003_granted_graveyard_ability() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard);
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.grant","effects":[{"type":"CHAR",
            "layer":"6","affected":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":me()}]},
            "modification":{"op":"ADD_ABILITY","ability":{"kind":"ACTIVATED",
                "abilityId":"test.leave","functionsIn":["GRAVEYARD"],
                "cost":[{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":{"ref":"SELF"},
                    "count":{"LITERAL":1}}],
                "effect":[gain(2)]}}}]}]),
    );
    let offered = w
        .priority_actions(P1)
        .into_iter()
        .any(|a| matches!(a, ChoiceResponse::Activate { object, .. } if object == card));
    assert!(offered);
}

fn next_draw(affected: Value, uses: Value, body: Value) -> Value {
    json!([{"type":"RULE","kind":"DRAW_RULE","uses":uses,"ability":{"kind":"REPLACEMENT",
        "abilityId":"test.draw","match":{"event":"DRAWN","affected":affected},
        "replaceWith":[{"op":"INSTEAD","instructions":body}]}}])
}

/// REQ-EVENT-001. CR 121.6, 611.2a, 614.5, 614.11. Each effect replaces one draw, and its X is the
/// one of the effect.
#[test]
fn req_event_001_next_draw_is_replaced() {
    let (mut w, source) = main_phase();
    let x = json!([{"op":"GAIN_LIFE","player":me(),"amount":"X"}]);
    let mut ctx = super::environment::context(P1, source);
    ctx.x = Some(5);
    let step = op(until_end_of_turn(next_draw(me(), json!(1), x)));
    for _ in 0..2 {
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &step)
            .unwrap();
    }
    let before = hand(&w, P1);
    run(&mut w, source, draw(json!({"ref":"EACH_OPPONENT"}), 1));
    assert_eq!((life(&w, P1), hand(&w, P2)), (20, 1));
    run(&mut w, source, draw(me(), 1));
    assert_eq!((life(&w, P1), hand(&w, P1)), (25, before));
    run(&mut w, source, draw(me(), 2));
    assert_eq!((life(&w, P1), hand(&w, P1)), (30, before + 1));
}

/// REQ-ING-008. A replacement of draws that play couldn't carry out as written is refused.
#[test]
fn req_ing_008_malformed_draw_rules() {
    let bad = |rule: Value| silent(&until_end_of_turn(rule), true).is_some();
    assert!(!bad(next_draw(me(), json!(1), json!([gain(1)]))));
    assert!(bad(next_draw(me(), json!(2), json!([gain(1)]))));
    let mut other = next_draw(me(), json!(1), json!([gain(1)]));
    other[0]["ability"]["match"]["event"] = json!("LIFE_GAINED");
    assert!(bad(other));
    let standing = json!({"kind":"STATIC","abilityId":"test.static",
        "effects":next_draw(me(), json!(1), json!([gain(1)]))});
    assert!(silent(&standing, true).is_some());
}

/// REQ-EVENT-001. CR 119.3, 120.3a, 614.1a. Damage leaves at least 1 life, and other losses don't.
#[test]
fn req_event_001_damage_leaves_one_life() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.floor","effects":[
            {"type":"RULE","kind":"LIFE_RULE","action":"DAMAGE_LEAVES_ONE","players":me()}]}]),
    );
    let hit = |n: i64| {
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
            "recipients":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":n}})
    };
    run(&mut w, source, hit(15));
    assert_eq!((life(&w, P1), life(&w, P2)), (5, 5));
    run(&mut w, source, hit(15));
    assert_eq!((life(&w, P1), life(&w, P2)), (1, -10));
    run(&mut w, source, hit(1));
    assert_eq!(life(&w, P1), 1);
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":me(),"amount":{"LITERAL":1}}),
    );
    assert_eq!(life(&w, P1), 0);
}

fn exile_and(more: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.exile",
        "match":{"event":"ZONE_CHANGE",
            "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
                "player":{"ref":"EACH_OPPONENT"}},
            "filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}},
            {"op":"INSTEAD","instructions":more}]})
}

/// REQ-EVENT-001, REQ-SBA-001. CR 614.1a, 614.6, 704.3. "Exile it instead" and what follows it,
/// for a move by an effect and for one by a state-based action, once for each object.
#[test]
fn req_event_001_exile_instead_and_do_more() {
    let moved = json!({"ref":"BOUND","var":"$replacedObject"});
    let ability = exile_and(json!([gain(2), {"op":"MOVE","objects":moved,"toZone":"HAND"}]));
    assert_eq!(silent(&ability, true), None);
    let (mut w, source) = main_phase();
    set(&mut w, source, json!([ability]));
    let victims = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield));
    let mut destroyed = w.clone();
    run(
        &mut destroyed,
        source,
        json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
            "player":{"ref":"EACH_OPPONENT"}}}),
    );
    for id in victims {
        w.events.markers_mut().set_damage(id, 2);
    }
    let lethal = answered(w, |w, c| {
        w.sba_pass(c)?;
        Ok(())
    });
    for (name, w) in [("effect", destroyed), ("state-based", lethal)] {
        assert_eq!(life(&w, P1), 24, "{name}");
        assert_eq!((hand(&w, P2), exile(&w)), (2, 0), "{name}");
        assert!(w.zones.is_empty(ZoneId::Graveyard(P2)), "{name}");
    }
}

/// REQ-ING-008. Only one change of the destination with one list of instructions is such a pair.
#[test]
fn req_ing_008_other_pairs_of_a_replaced_move() {
    let mut turned = exile_and(json!([gain(1)]));
    turned["replaceWith"].as_array_mut().unwrap().reverse();
    assert!(silent(&turned, true).is_some());
    let mut stays = exile_and(json!([gain(1)]));
    stays["replaceWith"][0]["set"]["to"] = json!("BATTLEFIELD");
    assert!(silent(&stays, true).is_some());
}

/// REQ-EVENT-001. CR 611.2c, 614.1a. "If a creature would die this turn, exile it instead" covers
/// a creature that enters later.
#[test]
fn req_event_001_later_creatures_are_exiled_too() {
    let rule = |objects: Value| {
        until_end_of_turn(json!([
            {"type":"RULE","kind":"ZONE_RULE","action":"DIES_TO_EXILE","objects":objects}]))
    };
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    assert_eq!(silent(&rule(creatures.clone()), true), None);
    assert!(silent(&rule(json!({"ref":"SELF"})), true).is_some());
    let (mut w, source) = main_phase();
    run(&mut w, source, rule(creatures.clone()));
    let late = put(&mut w, P2, ZoneKind::Battlefield);
    let thing = put(&mut w, P2, ZoneKind::Battlefield);
    let artifact = face(&mut w, thing);
    artifact.card_types = vec!["Artifact".into()];
    artifact.subtypes.clear();
    (artifact.power, artifact.toughness) = (None, None);
    let destroy = json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
        "player":{"ref":"EACH_OPPONENT"}}});
    run(&mut w, source, destroy.clone());
    assert!(w.permanents.get(late).is_none());
    assert_eq!(exile(&w), 1);
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), 1);
    w.end_of_turn_cleanup().unwrap();
    put(&mut w, P2, ZoneKind::Battlefield);
    run(&mut w, source, destroy);
    assert_eq!(exile(&w), 1);
}

/// REQ-SBA-001, REQ-EVENT-001. CR 614.1a, 614.6, 704.3, 704.5a. Something else happens instead of a
/// loss, both for a state-based action and for an effect.
#[test]
fn req_sba_001_losing_is_replaced() {
    let ability = |ops: Value| {
        json!({"kind":"REPLACEMENT","abilityId":"test.saved",
            "match":{"event":"PLAYER_LOST","affected":me()},"replaceWith":ops})
    };
    let saved = json!([{"op":"INSTEAD","instructions":[
        {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}, gain(8)]}]);
    assert_eq!(silent(&ability(saved.clone()), true), None);
    assert!(silent(&ability(json!([{"op":"SKIP"}])), true).is_some());
    let check = |w: &mut World| {
        w.sba_pass(&mut ChoiceContext::auto_default())
            .unwrap()
            .performed
    };
    let (mut w, source) = main_phase();
    set(&mut w, source, json!([ability(saved)]));
    w.game.player_mut(P1).unwrap().set_life(0);
    assert!(check(&mut w));
    assert!(!w.has_lost(P1) && w.game_over.is_none());
    assert_eq!((life(&w, P1), exile(&w)), (8, 1));
    assert!(!check(&mut w));
    w.game.player_mut(P1).unwrap().set_life(0);
    assert!(check(&mut w));
    assert!(w.has_lost(P1));

    let (mut w, source) = main_phase();
    let body = json!([{"op":"INSTEAD","instructions":[gain(1)]}]);
    set(&mut w, source, json!([ability(body)]));
    let lose = |who: Value| {
        json!({"op":"NATIVE_EFFECT","id":"native.game.result","version":1,
            "params":{"outcome":"LOSE","player":who}})
    };
    run(&mut w, source, lose(me()));
    assert_eq!(life(&w, P1), 21);
    assert!(w.game_over.is_none());
    run(&mut w, source, lose(json!({"ref":"EACH_OPPONENT"})));
    assert!(w.has_lost(P2));
}

/// Whether an ability of P1's `source` can target `target`.
fn targets(w: &World, source: ObjectId, target: ChoiceTarget) -> bool {
    let req = CastRequest {
        caster: P1,
        object: source,
        kind: CastKind::Ability {
            ability_id: "ability".into(),
        },
    };
    targeting_allows(w, &req, source, target)
}

/// REQ-CAST-001. CR 702.11b, 702.11e, 702.18a. "As though it didn't have" hexproof or shroud, for
/// objects and players, from a static ability and from a resolved effect.
#[test]
fn req_cast_001_as_though_without_hexproof_or_shroud() {
    let theirs = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
        "player":{"ref":"EACH_OPPONENT"}});
    let seats = json!({"ref":"EACH_OPPONENT"});
    for keyword in ["HEXPROOF", "SHROUD"] {
        let rule = |effect: &str, key: &str, whom: &Value| {
            let mut rule = json!({"type":"RULE","kind":"TARGETING_RULE","keyword":keyword,
                "effect":effect,"players":me()});
            rule[key] = whom.clone();
            rule
        };
        let mut bans = [
            rule("PROHIBIT", "objects", &theirs),
            rule("PROHIBIT", "target_player", &seats),
        ];
        for ban in &mut bans {
            ban.as_object_mut().unwrap().remove("players");
        }
        let ignore = format!("IGNORE_{keyword}");
        let permits = [
            rule(&ignore, "objects", &theirs),
            rule(&ignore, "target_player", &seats),
        ];
        let standing =
            |id: &str, effects: Value| json!({"kind":"STATIC","abilityId":id,"effects":effects});
        let (mut w, source) = main_phase();
        let victim = put(&mut w, P2, ZoneKind::Battlefield);
        let free = |w: &World| {
            [ChoiceTarget::Object(victim), ChoiceTarget::Player(P2)].map(|t| targets(w, source, t))
        };
        assert_eq!(free(&w), [true, true]);
        set(&mut w, source, json!([standing("test.bans", json!(bans))]));
        assert_eq!(free(&w), [false, false], "{keyword}");
        let mut resolved = w.clone();
        run(&mut resolved, source, until_end_of_turn(json!(permits)));
        assert_eq!(free(&resolved), [true, true], "{keyword}, resolved");
        set(
            &mut w,
            source,
            json!([
                standing("test.bans", json!(bans)),
                standing("test.permits", json!(permits))
            ]),
        );
        assert_eq!(free(&w), [true, true], "{keyword}, static");
    }
    let odd = json!([{"type":"RULE","kind":"TARGETING_RULE","keyword":"SHROUD",
        "effect":"IGNORE_EVERYTHING","objects":theirs}]);
    assert!(silent(&until_end_of_turn(odd), true).is_some());
}

/// REQ-EVENT-001, REQ-ING-008. CR 119.3, 119.9, 614.1a, 616.1. A gain becomes a loss, which other
/// abilities change and see as a loss.
#[test]
fn req_event_001_gain_becomes_a_loss() {
    let change = |event: &str, id: &str, n: i64| {
        json!({"kind":"REPLACEMENT","abilityId":id,
            "match":{"event":event,"affected":{"ref":"EACH_OPPONENT"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":n}}]})
    };
    let turned = change("LIFE_GAINED", "test.turned", -1);
    assert_eq!(silent(&turned, true), None);
    assert!(silent(&change("LIFE_LOST", "test.bad", -1), true).is_some());
    assert!(silent(&change("LIFE_GAINED", "test.bad", -2), true).is_some());
    let lost = json!({"kind":"TRIGGERED","abilityId":"test.lost",
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST","subject":{"ref":"EACH_OPPONENT"}}},
        "effect":[gain(1)]});
    let all = json!({"op":"GAIN_LIFE","player":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":3}});
    for (abilities, want) in [
        (json!([turned, lost]), 17),
        (
            json!([turned, lost, change("LIFE_LOST", "test.double", 2)]),
            14,
        ),
    ] {
        let (mut w, source) = main_phase();
        set(&mut w, source, abilities);
        run(&mut w, source, all.clone());
        assert_eq!((life(&w, P1), life(&w, P2)), (23, want));
        assert_eq!(w.play.waiting.len(), 1);
    }
}
