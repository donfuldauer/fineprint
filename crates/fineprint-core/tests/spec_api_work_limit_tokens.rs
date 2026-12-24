// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A resolution that asks for more than a work limit allows leaves that instruction out whole,
//! tells every viewer once and goes on (REQ-API-002, REQ-DSL-010, REQ-LOOP-001; by analogy with
//! CR 101.3, 609.3 and 608.2c). Public API only; synthetic cards only.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use support::*;

/// "Create X times X tokens. You gain 1 life."
fn big() -> CardDefinitionDSL {
    plain("{X}", json!([things(squared()), gain(1)]))
}

/// REQ-ING-010: an effect whose count exceeds the limit only at a large announced X registers.
#[test]
fn req_ing_010_squared_tokens_register_as_supported() {
    let (supported, faults) = registered(big());
    assert!(supported, "{faults:?}");
}

/// REQ-DSL-010, REQ-API-002, REQ-CAST-001, CR 608.2c, 101.3: at X = 255 no token is made, the
/// later instruction is carried out, the costs stay paid, X is not asked again and the match goes
/// on. At X = 65, the first X above the limit, the same.
#[test]
fn req_dsl_010_too_many_tokens_are_left_out_whole() {
    for x in [255_u64, 65] {
        let mut l = Live::new(game(vec![big()]));
        l.cast(SPELL, Some(x), usize::try_from(x).unwrap());
        assert_eq!((stack(&l.t), mana_left(&l.t)), (1, 0));
        l.both_pass();
        assert_eq!(l.faults, 1, "X = {x}");
        assert!(has_priority(&l.t), "asked again: {:?}", l.t.request());
        assert_eq!(l.t.request().chooser, P1);
        assert_eq!((stack(&l.t), l.tokens()), (0, 0));
        assert_eq!((l.t.life(1), l.t.life(2)), (21, 20));
        assert_eq!(l.t.count("graveyards", SPELL), 1);
        assert_eq!(mana_left(&l.t), 0);
        l.goes_on();
        assert_eq!((l.tokens(), l.t.life(1), l.faults), (0, 21, 1));
    }
}

/// REQ-DSL-010, REQ-CAST-001: exactly 4096 tokens are allowed.
#[test]
fn req_dsl_010_exactly_the_limit_is_created() {
    let mut l = Live::new(game(vec![big()]));
    l.cast(SPELL, Some(64), 64);
    l.both_pass();
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (4096, 21, 0));
    assert_eq!(l.t.count("graveyards", SPELL), 1);
}

/// REQ-CAST-002, REQ-API-002, CR 107.3f, 603.3: a triggered ability that chooses its X, on two
/// turns. Registration refuses the definition, so it is in the match as UNSUPPORTED.
#[test]
fn req_cast_002_trigger_with_a_chosen_x_above_the_limit() {
    let ability = json!([{"kind": "TRIGGERED", "abilityId": "up",
        "trigger": {"mode": "PHASE_STEP", "step": "UPKEEP", "whose": you()},
        "effect": [things(squared()), gain(1)]}]);
    let device = card(DEVICE, "Artifact", &[], "{0}", ability);
    let (supported, faults) = registered(device.clone());
    assert!(!supported);
    assert!(!faults.is_empty());
    let mut l = Live::new(refused_game(vec![device], "X = 255"));
    field(&mut l.t, DEVICE);
    for (turn, n) in [(3_u64, 1_usize), (5, 2)] {
        for _ in 0..200 {
            if number(&l.t.request()).is_some() {
                break;
            }
            l.advance();
        }
        let q = l.t.request();
        assert_eq!((number(&q), q.chooser), (Some((0, 255)), P1));
        assert_eq!(l.t.view()["turnInfo"]["turnNumber"], turn);
        l.send(value(255));
        let asked = l.resolve();
        assert!(asked.is_empty(), "asked again: {asked:?}");
        assert_eq!((l.tokens(), l.faults), (0, n));
        assert_eq!(l.t.life(1), 20 + i64::try_from(n).unwrap());
        l.until(turn, "PRECOMBAT_MAIN", P1);
        assert_eq!(l.faults, n);
    }
    l.until(6, "PRECOMBAT_MAIN", P2);
}

/// REQ-NET-004, REQ-CORE-004: every viewer is told the kind once, with no detail (checked by
/// `Live::note` for every call), and nothing tells about a hidden card. A later answer in the
/// same resolution or the same turn does not report it again.
#[test]
fn req_net_004_the_fault_is_public_once_and_tells_nothing_hidden() {
    let secrets = ["test.secret_hand", "test.secret_top"];
    let effect = json!([things(squared()), may(json!([gain(2)])), gain(1)]);
    let mut cards = vec![plain("{X}", effect)];
    cards.extend(secrets.map(|id| card(id, "Artifact", &[], "{99}", json!([]))));
    let mut l = Live::new(game(cards));
    in_hand(&mut l.t, secrets[0]);
    on_top(&mut l.t, secrets[1]);
    l.cast(SPELL, Some(255), 255);
    l.both_pass();
    let one = vec![(KIND.to_owned(), None)];
    // The resolution has stopped at the optional part, or tells about the fault when it ends.
    assert!(!has_priority(&l.t), "{:?}", l.t.request());
    let early = l.faults;
    for v in VIEWERS {
        assert_eq!(faults_seen(&l.t, v).len(), early);
    }
    for id in secrets {
        assert_hidden(&l.t, id);
    }
    l.send(R::Yes);
    assert!(has_priority(&l.t));
    assert_eq!(l.faults, 1, "once per resolution");
    if early == 0 {
        for v in VIEWERS {
            assert_eq!(faults_seen(&l.t, v), one);
        }
    }
    for id in secrets {
        assert_hidden(&l.t, id);
    }
    assert_eq!((l.tokens(), l.t.life(1)), (0, 23));
    // The next answers of the same turn.
    l.send(R::PassPriority);
    assert_eq!(l.faults, 1);
    l.goes_on();
}

/// REQ-API-002, REQ-NET-004: a timeout gets past the limit too.
#[test]
fn req_api_002_a_timeout_gets_past_the_limit() {
    let mut l = Live::new(game(vec![big()]));
    l.cast(SPELL, Some(255), 255);
    l.timeout();
    assert_eq!((stack(&l.t), l.faults), (1, 0));
    l.timeout();
    assert_eq!((stack(&l.t), l.faults), (0, 1));
    assert_eq!((l.tokens(), l.t.life(1)), (0, 21));
    l.timeout();
    assert_eq!(l.faults, 1);
    l.goes_on();
}

/// REQ-LOOP-001, REQ-DSL-010: each occurrence is handled alone, and the cost of each activation
/// stays paid.
#[test]
fn req_loop_001_each_resolution_reports_its_own_fault() {
    let device = console(&[("go", json!([things(lit(4097)), gain(3)]))]);
    let mut l = Live::new(refused_game(vec![device], ""));
    let it = field(&mut l.t, CONSOLE);
    for n in 1..=2_usize {
        activate(&mut l.t, it, "go");
        finish(&mut l.t);
        l.resolve();
        assert_eq!((l.tokens(), l.faults), (0, n));
        assert_eq!(l.t.life(1), 20 + 2 * i64::try_from(n).unwrap());
    }
    l.goes_on();
}

/// REQ-ING-008, REQ-ING-010: controls. A literal count above the limit, and a loop that never
/// ends, stay refused at registration with a fault.
#[test]
fn req_ing_008_certain_overruns_stay_refused_at_registration() {
    let endless = json!({"op": "REPEAT_WHILE", "cond": always(true), "maxIter": 3,
        "body": [gain(1)]});
    for effect in [things(lit(4097)), endless] {
        let (supported, faults) = registered(plain("{0}", json!([effect])));
        assert!(!supported, "{effect}");
        assert!(!faults.is_empty(), "{effect}");
    }
}

/// REQ-API-002: control. An answer that is really invalid is still refused, the question stays,
/// and a valid answer then goes through.
#[test]
fn req_api_002_an_invalid_answer_is_still_refused() {
    let mut l = Live::new(game(vec![plain("{0}", json!([gain_x()]))]));
    l.cast(SPELL, None, 0);
    l.both_pass();
    let q = l.t.request();
    assert_eq!(number(&q), Some((0, 255)));
    for bad in [value(256), value(-1), R::PassPriority] {
        let r = respond(
            &mut l.t.engine,
            l.t.session,
            q.chooser,
            q.request_id,
            bad.clone(),
        );
        assert!(
            matches!(r, Err(ApiError::IllegalResponse(_))),
            "{bad:?}: {r:?}"
        );
        assert_eq!(l.t.request(), q);
    }
    l.send(value(3));
    assert_eq!((l.t.life(1), l.faults), (23, 0));
}
