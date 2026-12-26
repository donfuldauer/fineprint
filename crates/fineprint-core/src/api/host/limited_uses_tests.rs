// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Printed replacement abilities with a limited number of uses (docs/DECISIONS.md "#451").
//! Synthetic definitions only.
use super::host_tests::{faults, world};
use super::inline_tokens::check_inline_tokens;
use super::inline_tokens_tests::{card, fault, grants, nestings, registered, resolved, unusable};
use super::*;
use crate::api::test_support::P1;
use crate::choice::{ChoiceSession, Status};
use fineprint_dsl::ability::ReplacementAbilityAST;
use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Every form of the member.
fn limits() -> [Value; 5] {
    [
        json!({"uses":1}),
        json!({"uses":2}),
        json!({"uses":40}),
        json!({"uses":"COUNTER_BACKED"}),
        json!({"uses":"COUNTER_BACKED","counterKind":"charge"}),
    ]
}

/// `ability` with the limit `shield`.
fn limited(ability: &Value, shield: &Value) -> Value {
    let mut a = ability.clone();
    a["shield"] = shield.clone();
    a
}

fn gain(n: u64) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}})
}

/// "If you would draw a card, gain 1 life instead."
fn no_draw(id: &str) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":id,
        "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},
        "replaceWith":[{"op":"INSTEAD","instructions":[gain(1)]}]})
}

/// "This enters with two charge counters on it."
fn charged() -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"charged",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2}}]})
}

/// An artifact of player 1 with `abilities` in `zone`.
fn place(w: &mut World, abilities: Value, zone: ZoneKind) -> ObjectId {
    let def = card("test.device", "Artifact", abilities);
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, def);
    let to = MoveRequest::new(zone);
    let id = w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, P1, 0).expect("enters");
    }
    id
}

/// Runs `script` for `source`. Nobody is asked anything.
fn run(w: World, source: ObjectId, script: Value) -> World {
    let i: Instruction = serde_json::from_value(script).expect("instruction");
    let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.instruction(c, &environment::context(P1, source), &i)
    })
    .expect("runs");
    let Status::Done { state, .. } = session.status() else {
        panic!("asks");
    };
    state.clone()
}

fn charges(w: &World, id: ObjectId) -> i64 {
    w.events.markers().counter(id, "charge")
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009; CR 604.2, 701.19b: any limit is a fault that names the
/// ability, printed or granted at any depth, and an override with it is refused. The same abilities
/// without a limit are accepted.
#[test]
fn req_ing_008_a_printed_replacement_with_limited_uses_is_a_fault() {
    let why = |id: &str| {
        format!(
            "held: REPLACEMENT ability {id}: a printed replacement can't have a limited number of uses"
        )
    };
    let holders = |inner: &Value| {
        let one = json!({"op":"ADD_ABILITY","ability":inner});
        let list = json!({"op":"ADD_ABILITIES","abilities":[inner]});
        let solved = json!({"kind":"KEYWORD","abilityId":"held","keyword":"SOLVED",
            "params":{"ability":inner}});
        let mut all = vec![grants("held", one.clone()), grants("held", list), solved];
        for i in nestings(&resolved("6", one)) {
            all.push(super::inline_tokens_tests::activated("held", i));
        }
        all
    };
    for shield in limits() {
        let printed = limited(&no_draw("held"), &shield);
        assert_eq!(
            fault(&card("test.maker", "Artifact", json!([printed]))),
            Some(why("held"))
        );
        unusable("Artifact", &printed, &[&why("held")]);
        for ability in holders(&limited(&no_draw("inner"), &shield)) {
            unusable("Artifact", &ability, &[&why("inner")]);
        }
    }
    for ability in [vec![no_draw("held")], holders(&no_draw("inner"))].concat() {
        let d = card("test.maker", "Artifact", json!([ability]));
        assert_eq!(
            registered(&d),
            (SupportStatus::AutoParsed, vec![]),
            "{ability}"
        );
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009: the check covers the second face.
#[test]
fn req_ing_008_limited_uses_on_a_second_face_are_a_fault() {
    let two = |ability: Value| {
        let mut d = card("test.maker", "Artifact", json!([]));
        d.layout = LayoutBehavior::DfcModal;
        let mut back = card("test.back", "Artifact", json!([ability]))
            .faces
            .remove(0);
        back.face_kind = FaceKind::Back;
        back.mana_cost = None;
        d.faces.push(back);
        d.seal().expect("seals")
    };
    for shield in limits() {
        let (status, faults) = registered(&two(limited(&no_draw("held"), &shield)));
        assert_eq!(status, SupportStatus::Unsupported, "{shield}");
        assert!(
            faults[0].contains("held: REPLACEMENT ability held: a printed replacement can't"),
            "{faults:?}"
        );
    }
    assert_eq!(
        registered(&two(no_draw("held"))),
        (SupportStatus::AutoParsed, vec![])
    );
}

/// REQ-ING-008, REQ-DSL-009: a parameter with the same words that isn't an ability, or an ability of
/// another kind, isn't judged.
#[test]
fn req_ing_008_words_that_are_no_limited_ability_are_no_fault() {
    let ability = limited(&no_draw("inner"), &json!({"uses":1}));
    let mut nameless = ability.clone();
    nameless
        .as_object_mut()
        .expect("object")
        .remove("abilityId");
    let mut unread = ability.clone();
    unread["match"] = json!(1);
    let mut other = ability.clone();
    other["kind"] = json!("OTHER");
    let holds = |v: &Value| {
        let rule = json!({"kind":"STATIC","abilityId":"held",
            "effects":[{"type":"RULE","kind":"MAX_HAND_SIZE","about":v}]});
        check_inline_tokens(&card("test.maker", "Artifact", json!([rule])))
    };
    assert!(holds(&ability).is_err(), "the control");
    let matcher = json!({"kind":"REPLACEMENT","shield":{"uses":1}});
    for v in [matcher, nameless, unread, other] {
        assert_eq!(holds(&v), Ok(()), "{v}");
    }
}

/// REQ-ING-008, REQ-DSL-009; CR 604.2: in play such an ability of a permanent does nothing. No counter
/// goes and nothing is reported. Without a limit it applies each time.
#[test]
fn req_ing_008_a_limited_replacement_of_a_permanent_does_nothing() {
    let after = |ability: Value| {
        let (mut w, _) = world(3, 0);
        let id = place(&mut w, json!([ability]), ZoneKind::Battlefield);
        let two = json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
            "count":{"LITERAL":2}});
        let w = run(w, id, two);
        let draw = json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":3}});
        let w = run(w, id, draw);
        assert_eq!(faults(&w), []);
        let life = w.game.player(P1).expect("player").life();
        (w.zones.len(ZoneId::Hand(P1)), life, charges(&w, id))
    };
    for shield in limits() {
        let ability = limited(&no_draw("a"), &shield);
        assert_eq!(after(ability), (3, 20, 2), "{shield}");
    }
    assert_eq!(after(no_draw("a")), (0, 23, 2));
}

/// REQ-ING-008, REQ-DSL-009; CR 604.2, 614.12: nor does one that would modify how its own permanent
/// enters, for a card, a token copy, a token of the catalog and a permanent that becomes a copy as it
/// enters.
#[test]
fn req_ing_008_a_limited_entry_replacement_does_nothing() {
    let entered = |ability: &Value| {
        let (mut w, _) = world(3, 0);
        let hand = place(&mut w, json!([ability]), ZoneKind::Hand);
        let model = place(&mut w, json!([ability]), ZoneKind::Battlefield);
        let mut token = card("test.token", "Artifact", json!([ability]));
        token.layout = LayoutBehavior::Token;
        Arc::make_mut(&mut w.catalog).insert("test.token".into(), token);
        let old = w.permanents.ids();
        let count = |w: World| {
            assert_eq!(faults(&w), []);
            let mut new = w.permanents.ids();
            new.retain(|id| !old.contains(id));
            assert_eq!(new.len(), 1);
            charges(&w, new[0])
        };
        let to = json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"});
        let card = count(run(w.clone(), hand, to));
        let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}});
        let copy = count(run(w.clone(), model, copy));
        let made = json!({"op":"CREATE_TOKEN","tokenDef":"test.token","count":{"LITERAL":1}});
        let made = count(run(w, model, made));

        // Everything that enters becomes a copy of this permanent, whose entry ability then applies
        // (CR 616.1f, 707.5).
        let (mut w, _) = world(3, 0);
        let mirror = json!({"kind":"REPLACEMENT","abilityId":"mirror","tierHint":"COPY_ETB",
            "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"]}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"copyFrom":"SOURCE"}}]});
        let model = place(&mut w, json!([mirror, ability]), ZoneKind::Battlefield);
        let old = w.permanents.ids();
        let plain = json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},
            "count":{"LITERAL":1}});
        let w = run(w, model, plain);
        assert_eq!(faults(&w), []);
        let mut new = w.permanents.ids();
        new.retain(|id| !old.contains(id));
        assert_eq!(w.events.markers().copy_of(new[0]), Some(model));
        [card, copy, made, charges(&w, new[0])]
    };
    for shield in limits() {
        let ability = limited(&charged(), &shield);
        assert_eq!(entered(&ability), [0; 4], "{shield}");
    }
    assert_eq!(entered(&charged()), [2; 4]);
}

/// REQ-ING-008, REQ-DSL-009; CR 604.2, 702.169b: nor does one that a solved Case hands on to prevent
/// damage. No counter goes and nothing is reported. Without a limit it prevents each time.
#[test]
fn req_ing_008_a_limited_prevention_of_a_keyword_does_nothing() {
    let hits = |prevent: &Value| {
        let solved = json!({"kind":"KEYWORD","abilityId":"case","keyword":"SOLVED",
            "params":{"ability":prevent}});
        // The permanent of this world is a creature, so damage can be dealt to it.
        let (mut w, id) = world(3, 0);
        let card = w.zones.object(id).expect("object").card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card);
        def.expect("definition").faces[0].abilities =
            serde_json::from_value(json!([solved])).expect("abilities");
        let flag = crate::state::DesignationValue::Flag;
        w.permanents
            .set_designation(id, "solved", flag)
            .expect("solved");
        let two = json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
            "count":{"LITERAL":2}});
        let mut w = run(w, id, two);
        let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"SELF"},
            "amount":{"LITERAL":2}});
        for _ in 0..3 {
            w = run(w, id, hit.clone());
        }
        assert_eq!(faults(&w), []);
        let batches = w.events.log().batches();
        let events = batches.iter().flat_map(|b| &b.events);
        let dealt = events.filter(|e| matches!(e.instance.event(), GameEvent::Damage { .. }));
        (dealt.count(), charges(&w, id))
    };
    let prevent = json!({"kind":"REPLACEMENT","abilityId":"safe",
        "match":{"event":"DAMAGE_DEALT","affected":{"zones":["BATTLEFIELD"]}},
        "replaceWith":[{"op":"PREVENT"}]});
    for shield in limits() {
        assert_eq!(hits(&limited(&prevent, &shield)), (3, 2), "{shield}");
    }
    assert_eq!(hits(&prevent), (0, 2));
}

/// REQ-LOOP-001; CR 104.4b: an ability that does nothing in play reads nothing, whatever its condition
/// and its instructions say. The same ability without a limit reads, and so does an injected one.
#[test]
fn req_loop_001_a_limited_replacement_reads_no_number() {
    let life = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}});
    let mut condition = no_draw("a");
    condition["condition"] = json!({"pred":"COMPARE","cmp":"GE","lhs":life,"rhs":{"LITERAL":30}});
    let mut body = no_draw("a");
    body["replaceWith"][0]["instructions"][0]["amount"] = life;
    let kinds = BTreeSet::from(["charge".to_owned()]);
    let reads = |ability: &Value| {
        let (mut w, _) = world(3, 0);
        place(&mut w, json!([ability]), ZoneKind::Battlefield);
        w.growth_is_read(&kinds)
    };
    for ability in [condition, body] {
        for shield in limits() {
            assert!(!reads(&limited(&ability, &shield)), "{ability} {shield}");
        }
        assert!(reads(&ability), "{ability}");
        let (mut w, id) = world(3, 0);
        assert!(!w.growth_is_read(&kinds));
        let a: ReplacementAbilityAST = serde_json::from_value(ability).expect("replacement");
        w.play.injected_replacements.push((id, P1, a));
        assert!(w.growth_is_read(&kinds), "injected");
    }
}
