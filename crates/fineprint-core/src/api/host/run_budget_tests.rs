// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The budget of a run of state-based-action checks in a live world (docs/DECISIONS.md "#436 — A
//! budget for a run of state-based-action checks"). Synthetic definitions only.
use super::*;
use crate::api::host::work_limits::RUN_LIMITS;
use crate::events::GameEvent;

/// Settles `w` with these limits of a run, as a live match does.
fn limited(mut w: World, checks: u64, creating: u64) -> World {
    RUN_LIMITS.set(Some((checks, creating)));
    settle_before_priority(&mut w, &mut ChoiceContext::auto_default()).expect("settles");
    RUN_LIMITS.set(None);
    w
}

/// The faults of a pause.
fn pauses(w: &World) -> Vec<(String, String)> {
    let faults = crate::api::host::host_tests::faults(w);
    assert_eq!(w.play.loop_paused, !faults.is_empty());
    assert!(!w.play.loop_paused || w.game_over.is_none());
    faults
}

fn token() -> Value {
    json!({"op":"CREATE_TOKEN","count":lit(1),
        "inline":{"name":"Thing","cardTypes":["Artifact"]}})
}

fn moves(to: &str) -> Value {
    json!({"op":"MOVE","objects":me(),"toZone":to})
}

/// REQ-LOOP-001, REQ-TURN-001; SRS 12.1 item 5; CR 704.3: a chain that creates a token in each
/// check pauses exactly at its own limit.
#[test]
fn req_loop_001_a_live_token_chain_pauses_at_the_creating_limit() {
    let w = limited(hurt(json!([stay(token(), json!({}))])).0, 100, 7);
    let faults = pauses(&w);
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].0, crate::loops::STEP_BUDGET_EXCEEDED);
    assert!(faults[0].1.contains("run_creating_checks=7 count=7"));
    assert_eq!(w.permanents.ids().len(), 1 + 7);
}

/// REQ-LOOP-001; SRS 12.1 item 5; CR 104.4b, 704.3, 704.5s, 704.5v, 704.5f: a growing chain that is
/// no draw, because something reads the number or may end the run, pauses exactly at the limit.
#[test]
fn req_loop_001_a_live_chain_that_is_no_draw_pauses_at_the_limit() {
    let grows = || stay(gain(1), json!({}));
    // Something reads the life total.
    let (mut read, _) = hurt(json!([grows()]));
    let reads = json!({"condition":compare(my_life(), "GE", 1000)});
    permanent(&mut read, json!([rule("MAX_HAND_SIZE", reads)]));
    // A Siege with defense 0, and a Saga with its final number of lore counters.
    let (siege, _) = typed(json!([grows()]), "Battle", "Siege");
    let chapter = json!({"kind":"TRIGGERED","abilityId":"end","trigger":{"mode":"EVENT","event":{
        "kind":"COUNTERS_PUT","subject":me(),"filters":{"chapter":1}}},"effect":[gain(1)]});
    let (mut saga, id) = typed(json!([grows(), chapter]), "Enchantment", "Saga");
    counters(&mut saga, id, "lore", 1);
    saga.play.waiting.clear();
    for (w, row) in [(read, "read"), (siege, "Siege"), (saga, "Saga")] {
        let w = limited(w, 12, 3);
        let faults = pauses(&w);
        assert_eq!(faults.len(), 1, "{row}");
        assert!(faults[0].1.contains("run_checks=12 count=12"), "{row}");
        assert_eq!(life(&w, P1), 20 + 12, "{row}");
    }
    // A printed toughness that reads the counters.
    let (mut w, id) = hurt(json!([stay(put("charge", me()), json!({}))]));
    w.events.markers_mut().clear_all_damage();
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card);
    def.expect("definition").faces[0].toughness =
        Some(serde_json::from_value(rich("charge")).expect("toughness"));
    let w = limited(w, 12, 3);
    assert_eq!(pauses(&w).len(), 1);
    assert_eq!(w.events.markers().counter(id, "charge"), 12);
}

/// REQ-LOOP-001, REQ-SBA-001; CR 104.4b, 704.3, 704.5a: a draw comes first, and a chain that ends by
/// itself below the limit is played to its end.
#[test]
fn req_loop_001_live_chains_that_end_before_the_limit() {
    let w = limited(hurt(json!([stay(gain(1), json!({}))])).0, 12, 3);
    assert_eq!(w.game_over.expect("over").reason, GameOverReason::Draw);
    // 19 checks take a life each; the 20th also ends the game, in the check after it.
    let lose = json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)});
    let losing = || hurt(json!([stay(lose.clone(), json!({}))])).0;
    let w = limited(losing(), 21, 3);
    assert_eq!((pauses(&w).len(), life(&w, P1)), (0, 0));
    assert_eq!(w.game_over.expect("over").losers, [P1]);
    let w = limited(losing(), 15, 3);
    assert_eq!((pauses(&w).len(), life(&w, P1)), (1, 5));
}

/// One check of `w`: whether it created an object.
fn creates(w: &mut World) -> bool {
    let mut c = ChoiceContext::auto_default();
    assert!(w.sba_pass(&mut c).expect("passes").performed);
    w.check_created_objects()
}

/// REQ-LOOP-001; CR 111.1, 707.2, 400.7: tokens, copies and conjured cards are created objects. A
/// card that only changes zones is not, although it becomes a new object, and neither is a token
/// of an instruction that was left out.
#[test]
fn req_loop_001_what_a_check_creates() {
    let copy = json!({"op":"CREATE_COPY_TOKEN","of":me()});
    let conjure = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,
        "params":{"kind":"CONJURE","definition":"test.other"}});
    let many = json!({"op":"CREATE_TOKEN","count":lit(5000),
        "inline":{"name":"Thing","cardTypes":["Artifact"]}});
    for (instead, expected) in [
        (token(), true),
        (copy, true),
        (conjure, true),
        (moves("EXILE"), false),
        (moves("HAND"), false),
        (gain(1), false),
        (many, false),
    ] {
        let (mut w, _) = hurt(json!([stay(instead.clone(), json!({}))]));
        let mut def = w.defs.values().next().expect("definition").clone();
        def.card_def_id = "test.other".into();
        w.catalog = Arc::new([(def.card_def_id.clone(), def)].into());
        w.format = Arc::new(crate::format::digital_1::preset());
        let made = w.defs.len();
        assert_eq!(creates(&mut w), expected, "{instead}");
        assert_eq!(w.defs.len() > made, expected, "{instead}");
    }
    // The creature simply dies.
    let (mut w, _) = hurt(json!([]));
    assert!(!creates(&mut w));
    assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
}

/// REQ-LOOP-001; CR 614.6, 111.1: a token that a registered replacement effect creates in the event
/// batch of the check itself.
#[test]
fn req_loop_001_a_token_of_the_batch_of_the_check_counts() {
    let (mut w, id) = hurt(json!([]));
    let card = w.game.issue_card_id().expect("card");
    let def = w.defs.values().next().expect("definition").clone();
    Arc::make_mut(&mut w.defs).insert(card, def);
    let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
    matcher.affected_object = Some(id);
    let token = GameEvent::CreateToken {
        owner: P1,
        card,
        controller: None,
    };
    let effect = ReplacementEffect::new(EffectId::new(1), matcher, Action::Instead(vec![token]));
    w.replacements.add(effect).expect("effect");
    assert!(creates(&mut w));
    assert_eq!(w.permanents.ids().len(), 2);
}

/// REQ-LOOP-001, REQ-TURN-003, REQ-CORE-006; CR 725.1c: a check inside a resolution doesn't count
/// the objects that the resolution created before, and what is remembered isn't hashed.
#[test]
fn req_loop_001_a_nested_check_counts_only_its_own_objects() {
    let few = json!({"condition":compare(my_life(), "LT", 21)});
    let makes = stay(token(), json!({}));
    for (abilities, expected) in [
        (json!([stay(gain(1), few)]), false),
        (json!([makes.clone()]), true),
    ] {
        let (mut w, id) = hurt(abilities);
        let created = w.work_scope(|w| {
            let i: Instruction = serde_json::from_value(token()).expect("instruction");
            let mut c = ChoiceContext::auto_default();
            w.instruction(&mut c, &environment::context(P1, id), &i)
                .expect("created");
            assert_eq!(w.permanents.ids().len(), 2);
            creates(w)
        });
        assert_eq!(created, expected);
    }
    // The next check doesn't remember the last one, nested or not.
    let next = |w: &mut World, id| {
        assert!(creates(w));
        w.events.markers_mut().clear_all_damage();
        let mut c = ChoiceContext::auto_default();
        assert!(!w.sba_pass(&mut c).expect("passes").performed);
        assert!(w.permanents.get(id).is_some() && !w.check_created_objects());
    };
    let (mut w, id) = hurt(json!([makes]));
    let mut nested = w.clone();
    nested.work_scope(|w| next(w, id));
    let mut other = w.clone();
    assert!(creates(&mut other));
    let hash = other.state_hash();
    other.play.hooks.flow.work = Default::default();
    assert_eq!(other.state_hash(), hash);
    next(&mut w, id);
}

/// REQ-LOOP-001, REQ-DSL-010; CR 101.3: objects that were reserved for an instruction that is then
/// left out don't count.
#[test]
fn req_loop_001_a_left_out_reservation_does_not_count() {
    use crate::api::host::work_limits::Fault;
    use crate::choice::{WorkLimit, WorkLimitKind};
    for left_out in [false, true] {
        let (mut w, _) = hurt(json!([]));
        let mut c = ChoiceContext::auto_default();
        w.work_scope(|w| {
            w.note_created(|w| {
                let guard = w.guard(&c);
                w.count_objects(2);
                if left_out {
                    let limit = WorkLimit::new(WorkLimitKind::CreatedObjects, 2, 1);
                    w.leave_out(&mut c, Some(guard), Fault::Limit(limit), None, None);
                }
                Ok(idle_sba())
            })
        })
        .expect("passes");
        assert_eq!(w.check_created_objects(), !left_out);
    }
}
