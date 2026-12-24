// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An X that no cost announces and that is first needed while the spell or ability resolves: its
//! controller chooses it once, then (REQ-ING-008, REQ-ING-010, REQ-ING-016, REQ-CAST-002,
//! REQ-API-002, REQ-API-005, REQ-CORE-004; CR 107.1b, 107.3f, 107.3i, 608.2d). Black-box, issue
//! #394. Synthetic cards only.

#[path = "spec_api_undefined_x_support.rs"]
mod support;

use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use support::*;

// ---------------------------------------------------------------------------------------------
// Registration.

/// REQ-ING-010, REQ-ING-016, CR 107.3f: a spell or ability that uses an X no cost has registers
/// without a fault, whether the X is needed on resolution or on announcement.
#[test]
fn req_ing_010_undefined_x_registers() {
    let life = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
    let lost = json!({"kind": "LIFE_LOST", "subject": {"players": "ALL_PLAYERS"}});
    let device = |ability| card(DEVICE, "Artifact", &[], "{0}", json!([ability]));
    let forms = [
        plain("{1}", json!([gain_x()])),
        plain("{0}", json!([gain_x()])),
        plain("{0}", json!([gain_x(), drain_x()])),
        aimed("{1}", "LE", json!([destroy_target(), gain_x()])),
        device(activated("go", life, json!([gain_x()]))),
        device(triggered("see", lost, json!([gain_x()]))),
    ];
    for d in forms {
        let what = format!("{:?}", d.faces[0].abilities);
        assert_eq!(registered(d), (true, vec![]), "{what}");
    }
}

/// REQ-ING-008, REQ-ING-010, REQ-ING-016: a use of X, defined or not, hides no instruction the
/// engine cannot run.
#[test]
fn req_ing_008_unknown_native_beside_x_is_unsupported() {
    let unknown =
        json!({"op": "NATIVE_EFFECT", "id": "native.test.unknown", "version": 1, "params": {}});
    for cost in ["{0}", "{1}", "{X}"] {
        for effect in [
            json!([gain_x(), unknown.clone()]),
            json!([unknown.clone(), gain_x()]),
        ] {
            let (ok, faults) = registered(plain(cost, effect));
            assert!(!ok && !faults.is_empty(), "{cost}: {faults:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The live question.

/// REQ-CAST-002, CR 107.3f, 107.3b, 608.2d: the issue's case. The controller is asked for one
/// number while the spell resolves and gains that much, also when the spell cost nothing; the
/// spell reaches the graveyard and the match goes on.
#[test]
fn req_cast_002_controller_chooses_x_while_resolving() {
    for (cost, mana) in [("{1}", 1), ("{0}", 0)] {
        for n in [0, 1, 7] {
            let mut t = begin_spell(vec![plain(cost, json!([gain_x()]))], mana);
            assert_eq!(t.life(1), 20);
            let q = until_number(&mut t);
            assert_eq!(q.chooser, P1);
            assert_eq!(number(&q).unwrap().0, 0, "0 may be chosen");
            assert!(!q.reason.cr.is_empty(), "the reason cites a rule");
            assert_eq!(resolve(&mut t, &[(P1, n)]).len(), 1);
            assert_eq!((t.life(1), t.life(2)), (20 + n, 20), "{cost}, X = {n}");
            assert_eq!(t.count("graveyards", SPELL), 1);
            assert_eq!(t.request().chooser, P1, "the active player has priority");
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-002, CR 107.3i: every use of X in one resolution has the value chosen once, whatever
/// is chosen in between, also by the other player.
#[test]
fn req_cast_002_one_choice_serves_every_use_of_x() {
    let may = |who: Value| json!({"op": "MAY", "player": who, "body": [gain(100)]});
    let select = json!({"op": "SACRIFICE", "player": you(), "count": lit(1),
        "selector": within("BATTLEFIELD", json!({"pred": "IS_CREATURE"}))});
    let when_three = json!({"op": "IF", "then": [gain(1000)],
        "cond": {"pred": "COMPARE", "cmp": "EQ", "lhs": "X", "rhs": lit(3)}});
    let double = json!({"op": "GAIN_LIFE", "player": you(),
        "amount": {"MATH": {"op": "MUL", "lhs": "X", "rhs": lit(2)}}});
    let opponent = json!({"ref": "EACH_OPPONENT"});
    // The effect, the life player 1 gains and the number of questions other than X.
    let cases = [
        (json!([gain_x(), drain_x()]), 3, 0),
        (json!([gain_x(), double, when_three, drain_x()]), 1009, 0),
        (json!([gain_x(), may(you()), drain_x()]), 103, 1),
        (json!([gain_x(), may(opponent), drain_x()]), 103, 1),
        (json!([gain_x(), select.clone(), drain_x()]), 3, 1),
        (
            json!([gain(1), select, gain_x(), may(you()), gain_x(), drain_x()]),
            107,
            2,
        ),
        // X first needed inside an optional part.
        (
            json!([{"op": "MAY", "player": you(), "body": [gain_x()]}, drain_x()]),
            3,
            1,
        ),
    ];
    for (effect, gained, others) in cases {
        let mut all = creatures();
        all.push(plain("{0}", effect.clone()));
        let mut t = game(all);
        for id in ["test.power_1", "test.power_2"] {
            field(&mut t, id);
        }
        let it = in_hand(&mut t, SPELL);
        cast(&mut t, it, "NORMAL");
        let asked = resolve(&mut t, &[(P1, 3)]);
        assert_eq!(asked.len(), others + 1, "{effect}: {asked:?}");
        assert_eq!((t.life(1), t.life(2)), (20 + gained, 17), "{effect}");
        assert_eq!(t.count("graveyards", SPELL), 1);
        goes_on(&mut t);
    }
}

/// REQ-CAST-002, CR 107.3f, 107.3i: each spell has its own X.
#[test]
fn req_cast_002_the_next_spell_asks_again() {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x()]))], 0);
    resolve(&mut t, &[(P1, 4)]);
    let again = in_hand(&mut t, SPELL);
    cast(&mut t, again, "NORMAL");
    resolve(&mut t, &[(P1, 1)]);
    assert_eq!(t.life(1), 25);
}

/// REQ-CAST-001, REQ-CAST-002, CR 602.2b, 107.3f: an activated ability without {X} in its cost
/// asks its controller while it resolves, and again for the next activation.
#[test]
fn req_cast_002_activated_ability_asks_while_resolving() {
    let c = console(&[("go", json!([gain_x(), drain_x()]))]);
    let mut t = game(vec![c]);
    let it = field(&mut t, CONSOLE);
    for (n, mine, other) in [(5, 24, 15), (0, 23, 15), (2, 24, 13)] {
        activate(&mut t, it, "go");
        resolve(&mut t, &[(P1, n)]);
        assert_eq!((t.life(1), t.life(2)), (mine, other), "X = {n}");
    }
    goes_on(&mut t);

    // Controlled by the other player, that player chooses.
    let mut t = game(vec![console(&[("go", json!([gain_x()]))])]);
    let it = put(&mut t, CONSOLE, ZoneId::Battlefield, P2);
    submit(&mut t, R::PassPriority);
    assert_eq!(t.request().chooser, P2);
    activate(&mut t, it, "go");
    resolve(&mut t, &[(P2, 6)]);
    assert_eq!((t.life(1), t.life(2)), (20, 25));
}

// ---------------------------------------------------------------------------------------------
// The range.

/// REQ-API-002, CR 107.1b, 107.3f: property. Every value of the offered range, its ends included,
/// lets the match go on without overflow.
#[test]
fn req_api_002_every_offered_value_resolves() {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x()]))], 0);
    let (min, max) = number(&until_number(&mut t)).unwrap();
    let saved = t.engine.serialize_state(t.session).unwrap();
    let mut rng = 0x394_u64;
    let mut values = vec![min, min + 1, min + 2, max / 2, max - 1, max];
    for bits in 1..12 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        // Small and large values alike.
        let n = i64::try_from(rng >> (bits * 5)).unwrap();
        values.push(min + n % (max - min + 1));
    }
    for n in values {
        t.session = t.engine.deserialize_state(&saved).unwrap();
        resolve(&mut t, &[(P1, n)]);
        assert_eq!(t.life(1), 20 + n, "X = {n}");
        assert_eq!(t.count("graveyards", SPELL), 1);
        goes_on(&mut t);
    }
}

/// REQ-API-002: the greatest X also survives arithmetic and repeated use.
#[test]
fn req_api_002_greatest_x_survives_arithmetic() {
    let math = |op: &str, amount: Value| json!({"op": "GAIN_LIFE", "player": you(), "amount": {"MATH": {"op": op, "lhs": "X", "rhs": amount}}});
    let effect = json!([gain_x(), math("ADD", json!("X")), math("SUB", json!("X"))]);
    let mut t = begin_spell(vec![plain("{0}", effect)], 0);
    let (_, max) = number(&until_number(&mut t)).unwrap();
    resolve(&mut t, &[(P1, max)]);
    assert_eq!(t.life(1), 20 + 3 * max);
    goes_on(&mut t);

    let mut t = begin_spell(vec![plain("{0}", json!([math("MUL", json!("X"))]))], 0);
    until_number(&mut t);
    resolve(&mut t, &[(P1, max)]);
    assert!(t.life(1) > max, "{}", t.life(1));
    goes_on(&mut t);
}

/// REQ-API-002, CR 107.1b: a value outside the range or an answer of another kind is refused; the
/// question stays and nothing changes.
#[test]
fn req_api_002_other_answers_are_refused() {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x()]))], 0);
    let q = until_number(&mut t);
    let (_, max) = number(&q).unwrap();
    let before = t.engine.serialize_state(t.session).unwrap();
    let text = R::SubmitChoiceValue {
        value: ChoiceValue::Text("3".into()),
    };
    let costs = R::ConfigureCosts {
        alternative: None,
        additional: vec![],
        x: Some(3),
        symbol_options: vec![],
        harmonize: None,
    };
    let bad = [
        value(max + 1),
        value(i64::MAX),
        value(-1),
        value(i64::MIN),
        text,
        costs,
        R::PassPriority,
        R::Yes,
    ];
    for answer in bad {
        let r = respond(&mut t.engine, t.session, P1, q.request_id, answer.clone());
        assert!(
            matches!(r, Err(ApiError::IllegalResponse(_))),
            "{answer:?}: {r:?}"
        );
        assert_eq!(t.request(), q, "{answer:?}");
        assert_eq!(t.engine.serialize_state(t.session).unwrap(), before);
    }
    // Nor may the other player answer.
    let other = respond(&mut t.engine, t.session, P2, q.request_id, value(1));
    assert!(other.is_err());
    assert_eq!(t.engine.serialize_state(t.session).unwrap(), before);
    resolve(&mut t, &[(P1, 3)]);
    assert_eq!(t.life(1), 23);
}

/// REQ-API-002: a player who runs out of time gets the default answer, a number of the range, and
/// the match goes on.
#[test]
fn req_api_002_timeout_answers_with_the_default() {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x()]))], 0);
    let q = until_number(&mut t);
    let (min, max) = number(&q).unwrap();
    let R::SubmitChoiceValue {
        value: ChoiceValue::Number(n),
    } = q.default_on_timeout
    else {
        panic!("{q:?}")
    };
    assert!((min..=max).contains(&n));
    t.engine.submit_timeout(t.session, P1).expect("timeout");
    resolve(&mut t, &[]);
    assert_eq!(t.life(1), 20 + n);
    goes_on(&mut t);
}

// ---------------------------------------------------------------------------------------------
// Saves, replays and views.

fn with_may() -> Value {
    json!([gain_x(), {"op": "MAY", "player": you(), "body": [gain(100)]}, drain_x()])
}

/// REQ-API-005, REQ-CAST-002, CR 107.3i: a match saved while the question, or a later one of the
/// same resolution, is pending goes on the same way in another engine.
#[test]
fn req_api_005_save_restores_the_question() {
    let mut t = begin_spell(vec![plain("{0}", with_may())], 0);
    until_number(&mut t);
    for _ in 0..2 {
        // First X, then the optional part with X already chosen.
        let q = t.request();
        let saved = t.engine.serialize_state(t.session).unwrap();
        let mut engine = RulesEngine::new();
        let session = engine.deserialize_state(&saved).expect("restores");
        let mut copy = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        assert_eq!(copy.request(), q);
        assert_eq!(copy.engine.serialize_state(copy.session).unwrap(), saved);
        let answer = if number(&q).is_some() {
            value(4)
        } else {
            R::Yes
        };
        submit(&mut t, answer.clone());
        submit(&mut copy, answer);
        assert_eq!(
            copy.engine.serialize_state(copy.session).unwrap(),
            t.engine.serialize_state(t.session).unwrap()
        );
        resolve(&mut copy, &[]);
        assert_eq!((copy.life(1), copy.life(2)), (124, 16));
    }
    assert!(has_priority(&t));
    assert_eq!((t.life(1), t.life(2)), (124, 16));
}

/// REQ-API-005: the replay log of a finished match in which X was chosen, on resolution and on
/// announcement, loads into a new engine and reaches the same states.
#[test]
fn req_api_005_replay_reproduces_the_choice() {
    let mut cards = creatures();
    cards.push(plain("{0}", with_may()));
    cards.push(spell_of(
        "test.aimed",
        "Sorcery",
        "{0}",
        json!({"targets": [target(0, sized("EQ"))], "effect": [destroy_target(), gain_x()]}),
    ));
    let mut t = game(cards.clone());
    cards.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    field(&mut t, "test.power_2");
    let first = in_hand(&mut t, SPELL);
    let second = in_hand(&mut t, "test.aimed");
    cast(&mut t, first, "NORMAL");
    resolve(&mut t, &[(P1, 4)]);
    cast(&mut t, second, "NORMAL");
    choose_x(&mut t, 2);
    resolve(&mut t, &[]);
    assert_eq!((t.life(1), t.life(2)), (126, 16));
    goes_on(&mut t);
    let end = t.engine.concede(t.session, P2).unwrap();
    assert!(end.game_over.is_some());

    let log = t.engine.export_replay_log(t.session).unwrap();
    let mut fresh = RulesEngine::new();
    let r = fresh
        .load_replay_log(&log, &cards, None)
        .expect("the log loads");
    assert!(r.drift.is_empty(), "{:?}", r.drift);
    assert_eq!(r.applied_actions, log.actions.len());
    assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
    let session = r.session.expect("a session");
    assert_eq!(
        json!(fresh.get_omniscient_state(session).unwrap()),
        t.view()
    );
}

/// REQ-CORE-004, REQ-CAST-002: while the question is pending, the views of the other player and of
/// a spectator work and tell nothing about hidden cards.
#[test]
fn req_core_004_views_during_the_question_hide_the_hand() {
    let secrets = ["test.secret_hand", "test.secret_top"];
    let mut cards = vec![plain("{0}", json!([gain_x()]))];
    cards.extend(secrets.map(|id| card(id, "Artifact", &[], "{99}", json!([]))));
    let mut t = game(cards);
    in_hand(&mut t, secrets[0]);
    on_top(&mut t, secrets[1]);
    let it = in_hand(&mut t, SPELL);
    cast(&mut t, it, "NORMAL");
    until_number(&mut t);
    for id in secrets {
        assert_hidden(&t, id);
    }
    // The spell itself is public while it resolves.
    for v in outsiders(&t) {
        assert!(v.contains(SPELL), "{v}");
    }
    resolve(&mut t, &[(P1, 2)]);
    for id in secrets {
        assert_hidden(&t, id);
    }
    assert_eq!(t.life(1), 22);
}
