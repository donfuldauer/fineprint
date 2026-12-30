// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies of several exiled cards that are offered together, targets with different controllers,
//! and riders about regeneration (REQ-CAST-003, REQ-DSL-005, REQ-DSL-009, REQ-DSL-015; CR 601.2c,
//! 608.2g, 608.3f, 701.19c, 704.5e, 707.12). Public API; synthetic cards.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

const SMALL: &str = "test.small";
const MIDDLE: &str = "test.middle";
const LARGE: &str = "test.large";
const YOURS: &str = "test.yours";
const THEIRS: &str = "test.theirs";

/// "Exile all cards from your graveyard. Copy them. You may cast any number of the copies" within
/// `limit`, for free.
fn copies(limit: Option<i64>) -> Value {
    let mut params = json!({"objects": {"ref": "BOUND", "var": "$moved"}, "offer": "ANY",
        "withoutPaying": true});
    if let Some(n) = limit {
        params["maxManaValue"] = lit(n);
    }
    json!([{"op": "FOLLOW_MOVE", "bind": "$moved", "body": [
        {"op": "MOVE", "toZone": "EXILE", "objects": {"zones": ["GRAVEYARD"],
            "pred": "OWNED_BY", "player": you()}},
        {"op": "NATIVE_EFFECT", "id": "native.copy.cast_copy_of_card", "version": 1,
            "params": params}]}])
}
fn tokens() -> Value {
    json!([gains(
        json!({"COUNT": {"zones": ["BATTLEFIELD"], "pred": "IS_TOKEN"}})
    )])
}
/// Creature cards with mana values 2, 3 and 4 in player 1's graveyard, and the console.
fn stocked(limit: Option<i64>) -> (Table, ObjectId) {
    let body = |id, cost| card(id, "Creature", &[], cost, json!([]));
    let mut t = game(vec![
        console(&[("copies", copies(limit)), ("tokens", tokens())]),
        body(SMALL, "{2}"),
        body(MIDDLE, "{3}"),
        body(LARGE, "{4}"),
    ]);
    for id in [SMALL, MIDDLE, LARGE] {
        put(&mut t, id, ZoneId::Graveyard(P1), P1);
    }
    let c = field(&mut t, CONSOLE);
    (t, c)
}
/// Goes on until spells are offered; the labels of the offer.
fn offer(t: &mut Table) -> Option<Vec<String>> {
    for _ in 0..40 {
        let q = t.request();
        match &q.payload {
            ChoicePayload::ChooseModes { labels, .. } => return Some(labels.clone()),
            ChoicePayload::PriorityAction { .. } if stack(t) == 0 => return None,
            ChoicePayload::PriorityAction { .. } => submit(t, R::PassPriority),
            _ => submit(t, reply(&q, true)),
        };
    }
    panic!("endless questions");
}
/// Takes the offered spell `id`.
fn take(t: &mut Table, labels: &[String], id: &str) {
    let at = labels.iter().position(|l| l.starts_with(id)).unwrap();
    let modes = vec![u32::try_from(at).unwrap()];
    submit(t, R::SelectModes { modes });
}
fn names(labels: &[String], id: &str) -> bool {
    labels.iter().any(|l| l.starts_with(id))
}
/// The change of player 1's life by the ability `id`, without its cost.
fn gained(t: &mut Table, c: ObjectId, id: &str) -> i64 {
    let before = t.life(1);
    activate(t, c, id);
    complete(t);
    t.life(1) - before + 1
}

/// REQ-CAST-003, REQ-DSL-015, CR 608.2g, 707.12: the limit is about all the copies together, and
/// every copy exists from the start.
#[test]
fn req_cast_003_copies_share_one_total_mana_value() {
    let (mut t, c) = stocked(Some(5));
    activate(&mut t, c, "copies");
    let first = offer(&mut t).expect("an offer");
    for id in [SMALL, MIDDLE, LARGE] {
        assert!(names(&first, id), "{first:?}");
    }
    take(&mut t, &first, MIDDLE);
    let second = offer(&mut t).expect("2 left");
    assert!(names(&second, SMALL), "{second:?}");
    assert!(
        !names(&second, MIDDLE) && !names(&second, LARGE),
        "{second:?}"
    );
    take(&mut t, &second, SMALL);
    assert_eq!(offer(&mut t), None, "nothing is left of the total");
    settle(&mut t);
    for (id, there) in [(SMALL, 1), (MIDDLE, 1), (LARGE, 1)] {
        assert_eq!(t.objects("exile", id).len(), there, "the card {id} stays");
    }
    assert!(t.objects("graveyards", SMALL).is_empty());
}

/// REQ-CAST-003, CR 608.3f, 707.12: the permanent that such a copy becomes is a token.
#[test]
fn req_cast_003_a_permanent_copy_of_a_card_becomes_a_token() {
    let (mut t, c) = stocked(None);
    assert_eq!(gained(&mut t, c, "tokens"), 0);
    activate(&mut t, c, "copies");
    for id in [LARGE, SMALL] {
        let labels = offer(&mut t).expect("an offer");
        take(&mut t, &labels, id);
    }
    // The third copy is declined: the first label stops the casting.
    let labels = offer(&mut t).expect("the third copy");
    assert!(names(&labels[1..], MIDDLE), "{labels:?}");
    submit(&mut t, R::SelectModes { modes: vec![0] });
    settle(&mut t);
    assert_eq!(gained(&mut t, c, "tokens"), 2);
    // CR 704.5e. The copy that nobody cast is gone; the card is not.
    assert_eq!(t.objects("exile", MIDDLE).len(), 1);
}

/// REQ-DSL-005, CR 601.2c: the two targets of an exchange have different controllers.
#[test]
fn req_dsl_005_targets_have_different_controllers() {
    let mut swap = activated(
        "swap",
        json!([{"cost": "PAY_LIFE", "amount": lit(1)}]),
        json!([{"op": "EXCHANGE_CONTROL", "first": {"ref": "TARGET", "slot": 0},
            "second": {"ref": "TARGET", "slot": 0}}]),
    );
    swap["targets"] = json!([{"slot": 0, "selector": creatures(), "min": 2, "max": 2,
        "group": "DIFFERENT_CONTROLLERS"}]);
    let mut t = game(vec![
        card(CONSOLE, "Artifact", &[], "{0}", json!([swap])),
        creature(YOURS, 2),
        creature(THEIRS, 3),
    ]);
    let c = field(&mut t, CONSOLE);
    let mine = field(&mut t, YOURS);
    let other = field(&mut t, YOURS);
    assert!(
        !ability_offered(&t, c, "swap"),
        "one player controls every creature"
    );
    let theirs = put(&mut t, THEIRS, ZoneId::Battlefield, P2);
    activate(&mut t, c, "swap");
    let q = t.request();
    let pick = |a, b| R::SelectTargets {
        targets: vec![vec![ChoiceTarget::Object(a), ChoiceTarget::Object(b)]],
    };
    assert!(q.validate(&pick(mine, other)).is_err(), "one controller");
    submit(&mut t, pick(mine, theirs));
    complete(&mut t);
    assert_eq!(
        t.objects("battlefield", THEIRS)[0]["controllerId"],
        "PLAYER_1"
    );
    let mut now: Vec<_> = t
        .objects("battlefield", YOURS)
        .iter()
        .map(|o| o["controllerId"].as_str().unwrap().to_owned())
        .collect();
    now.sort();
    assert_eq!(now, ["PLAYER_1", "PLAYER_2"]);
}

/// REQ-DSL-009, CR 701.19c: damage with "it can't be regenerated this turn" beats a shield that is
/// already there, and the shield works without the rider.
#[test]
fn req_dsl_009_a_rider_of_damage_forbids_regeneration() {
    let hit = |rider: bool| {
        let mut body = vec![damage(creatures(), lit(9))];
        if rider {
            body.push(
                json!({"op": "CREATE_CONTINUOUS_EFFECT", "effects": [{"type": "RULE",
                "kind": "PROHIBITION", "action": "REGENERATE",
                "objects": {"ref": "BOUND", "var": "$damaged"}}],
                "duration": {"kind": "UNTIL_END_OF_TURN"}}),
            );
        }
        let hit = if rider {
            json!({"op": "FOLLOW_DAMAGE", "bind": "$damaged", "body": body})
        } else {
            body.remove(0)
        };
        json!([{"op": "REGENERATE", "objects": creatures()}, hit])
    };
    for (rider, left) in [(false, 1), (true, 0)] {
        let mut t = game(vec![console(&[("hit", hit(rider))]), creature(YOURS, 2)]);
        let c = field(&mut t, CONSOLE);
        field(&mut t, YOURS);
        activate(&mut t, c, "hit");
        complete(&mut t);
        assert_eq!(t.objects("battlefield", YOURS).len(), left, "{rider}");
    }
}
