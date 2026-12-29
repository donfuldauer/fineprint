// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which face counts when a permanent moves, enters or is flipped (issues #460, #461, #499;
//! CR 614.12, 712.9, 702.38a, 702.155b, 710.1b, 710.2, 710.4; REQ-OBJ-002, REQ-EVENT-001).
//! Black-box, public match API; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use support::*;

const CARD: &str = "test.two_faced";
const RULE: &str = "test.rule";

/// A card with these two faces.
fn two_faced(
    layout: LayoutBehavior,
    front: &CardDefinitionDSL,
    back: &CardDefinitionDSL,
) -> CardDefinitionDSL {
    let mut out = front.clone();
    out.card_def_id = CARD.into();
    let mut other = back.faces[0].clone();
    other.face_kind = if layout == LayoutBehavior::Flip {
        FaceKind::Flipped
    } else {
        FaceKind::Back
    };
    other.mana_cost = None;
    out.layout = layout;
    out.faces.push(other);
    out.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// #460: a replacement of the move itself.

/// REQ-OBJ-002, REQ-EVENT-001; CR 614.12, 712.9: an effect that replaces the move of a land to the
/// battlefield judges the played face, whatever the front face is.
#[test]
fn req_obj_002_a_replaced_move_judges_the_played_face() {
    let everywhere = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Land"}});
    let in_hand_only = within("HAND", everywhere.clone());
    let creature = json!({"pred": "IS_CREATURE"});
    let rows = [
        ("Creature", everywhere.clone(), true),
        ("Land", everywhere, true),
        ("Creature", in_hand_only.clone(), true),
        ("Land", in_hand_only, true),
        ("Creature", creature, false),
    ];
    let cases = rows
        .into_iter()
        .map(|(front, affected, exiled)| {
            (format!("{front}, {affected}"), (front, affected, exiled))
        })
        .collect::<Vec<_>>();
    each_case(cases, |(front, affected, exiled)| {
        let rule = json!({"kind": "REPLACEMENT", "abilityId": "away",
            "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "ZONE_CHANGE", "affected": affected,
                "filters": {"to": "BATTLEFIELD"}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]});
        let probe = two_faced(
            LayoutBehavior::DfcModal,
            &card("test.front", front, &[], "{0}", json!([])),
            &card("test.back", "Land", &[], "", json!([])),
        );
        let mut l = open(&[probe, card(RULE, "Artifact", &[], "{0}", json!([rule]))]);
        field(&mut l.t, RULE);
        let it = in_hand(&mut l.t, CARD);
        l.send(R::PlayLand {
            object: it,
            face_index: 1,
        });
        l.resolve();
        let at = |zone| find(&l.t, zone, CARD).is_some();
        assert_eq!((at("exile"), at("battlefield")), (exiled, !exiled));
        assert_eq!(l.counted(), (0, 0));
    });
}

// ---------------------------------------------------------------------------------------------
// #461: entry choices.

/// REQ-EVENT-001; CR 702.38a, 614.12: amplify counts the creature types that the permanent would
/// have on the battlefield, also those of a continuous effect.
#[test]
fn req_event_001_amplify_reads_the_types_given_by_a_static_ability() {
    const ELF: &str = "test.elf_card";
    const BEAR: &str = "test.bear_card";
    for given in [true, false] {
        let types = json!({"kind": "STATIC", "abilityId": "all", "functionsIn": ["BATTLEFIELD"],
            "effects": [{"type": "CHAR", "layer": "4",
                "affected": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"},
                "modification": {"op": "ADD_TYPES", "subtypes": ["Bear"]}}]});
        let amplify = keyword("show", "AMPLIFY", json!({"n": 2}));
        let mut l = open(&[
            card(RULE, "Artifact", &[], "{0}", json!([types])),
            card(ELF, "Creature", &["Elf"], "{0}", json!([amplify])),
            card(BEAR, "Creature", &["Bear"], "{0}", json!([])),
        ]);
        if given {
            field(&mut l.t, RULE);
        }
        let shown = in_hand(&mut l.t, BEAR);
        l.begin(ELF);
        let mut asked = vec![];
        for _ in 0..40 {
            if has_priority(&l.t) && stack(&l.t) == 0 {
                break;
            }
            let q = l.t.request();
            if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
                asked.push(candidates.clone());
                l.send(R::SubmitObjectSelection {
                    objects: candidates.clone(),
                });
            } else {
                l.advance();
            }
        }
        let counters = l.permanent(ELF)["counters"]["+1/+1"].as_i64().unwrap_or(0);
        let expected = if given {
            (vec![vec![shown]], 2)
        } else {
            (vec![], 0)
        };
        assert_eq!((asked, counters), expected, "given: {given}");
    }
}

/// REQ-EVENT-001, REQ-SUB-002; CR 702.155b, 614.12: a Saga that enters with its back face up asks
/// for one of the chapters of that face.
#[test]
fn req_sub_002_read_ahead_on_a_face_that_enters_transformed() {
    let turned = json!({"kind": "REPLACEMENT", "abilityId": "turned",
        "match": {"event": "ENTERS", "affected": itself()},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"transformed": true}}]});
    let mut story = vec![keyword("ahead", "READ_AHEAD", Value::Null)];
    for n in 1..=3 {
        story.push(triggered(
            &format!("c{n}"),
            json!({"kind": "COUNTERS_PUT", "subject": itself(), "filters": {"chapter": n}}),
            json!([gain(10_i64.pow(n))]),
        ));
    }
    let probe = two_faced(
        LayoutBehavior::DfcNonmodal,
        &bear("test.front", json!([turned])),
        &card("test.back", "Enchantment", &["Saga"], "{0}", json!(story)),
    );
    let mut l = open(&[probe]);
    l.begin(CARD);
    let mut ranges = vec![];
    for _ in 0..40 {
        if has_priority(&l.t) && stack(&l.t) == 0 {
            break;
        }
        if let Some(range) = number(&l.t.request()) {
            ranges.push(range);
            l.send(value(2));
        } else {
            l.advance();
        }
    }
    assert_eq!(ranges, [(1, 3)]);
    assert_eq!(l.permanent(CARD)["counters"]["lore"], 2);
    assert_eq!(l.life().0, 20 + 100, "only the chosen chapter");
    assert_eq!(l.counted(), (0, 0));
}

// ---------------------------------------------------------------------------------------------
// #499: a flipped permanent.

/// A static ability, a trigger, an activated ability and a cast trigger replacement in one face.
fn half(name: &str, power: i64, drawn: i64) -> CardDefinitionDSL {
    let stronger = json!({"kind": "STATIC", "abilityId": format!("{name}_static"),
        "effects": [{"type": "CHAR", "layer": "7c", "affected": itself(),
            "modification": {"op": "MODIFY_PT", "power": power, "toughness": 0}}]});
    bear(
        &format!("test.{name}"),
        json!([
            stronger,
            triggered(
                &format!("{name}_drawn"),
                json!({"kind": "DRAWN", "subject": you()}),
                json!([gain(drawn)])
            ),
            activated(
                &format!("{name}_act"),
                json!([mana("{0}")]),
                json!([gain(1)])
            ),
        ]),
    )
}
/// "If you would draw a card, gain `n` life instead."
fn instead_of_drawing(name: &str, n: i64) -> CardDefinitionDSL {
    let r = json!({"kind": "REPLACEMENT", "abilityId": format!("{name}_instead"),
        "match": {"event": "DRAWN", "affected": you()},
        "replaceWith": [{"op": "INSTEAD", "instructions": [gain(n)]}]});
    bear(&format!("test.{name}"), json!([r]))
}
const STUDY: &str = "test.study";
const TURN: &str = "test.turn_over";
fn flip_match(front: &CardDefinitionDSL, back: &CardDefinitionDSL) -> (Live, ObjectId) {
    let turn = json!([{"op": "NATIVE_EFFECT", "id": "native.permanent.flip", "version": 1,
        "params": {"objects": within("BATTLEFIELD", has_type("Creature"))}}]);
    let mut l = open(&[
        two_faced(LayoutBehavior::Flip, front, back),
        ritual(STUDY, json!([draw(lit(1))])),
        ritual(TURN, turn),
    ]);
    let it = field(&mut l.t, CARD);
    (l, it)
}
#[derive(Clone, Copy, Debug)]
enum By {
    Sandbox,
    Effect,
}
fn flip(l: &mut Live, it: ObjectId, by: By) {
    match by {
        By::Sandbox => l.arrange(SandboxCommand::MutatePermanent {
            object: it,
            mutations: vec![PermanentMutation::SetFlipped(true)],
        }),
        By::Effect => l.play(TURN),
    }
    assert_eq!(l.permanent(CARD)["status"]["flipped"], true, "{by:?}");
}
/// The life gained by drawing for the turn's study card.
fn studied(l: &mut Live) -> i64 {
    let before = l.life().0;
    l.play(STUDY);
    l.life().0 - before
}

/// REQ-OBJ-002; CR 710.1b, 710.2: a flipped permanent has the abilities of its flipped half and
/// none of the other half, in play and after a restore.
#[test]
fn req_obj_002_a_flipped_permanent_uses_its_flipped_half() {
    for by in [By::Sandbox, By::Effect] {
        let (mut l, it) = flip_match(&half("top", 1, 100), &half("bottom", 3, 1000));
        let offered = |l: &Live| ["top_act", "bottom_act"].map(|id| ability_offered(&l.t, it, id));
        assert_eq!(l.power(CARD), 3);
        assert_eq!(offered(&l), [true, false]);
        assert_eq!(studied(&mut l), 100);
        flip(&mut l, it, by);
        for mut l in [l.restored(), l] {
            assert_eq!(l.power(CARD), 5, "{by:?}");
            assert_eq!(offered(&l), [false, true], "{by:?}");
            assert_eq!(studied(&mut l), 1000, "{by:?}");
            l.activate(it, "bottom_act");
            l.resolve();
            assert_eq!(l.counted(), (0, 0));
        }
    }
}

/// REQ-OBJ-002, REQ-EVENT-001; CR 710.1b, 710.2: the same for a replacement ability.
#[test]
fn req_event_001_a_flipped_permanent_replaces_by_its_flipped_half() {
    for by in [By::Sandbox, By::Effect] {
        let (mut l, it) = flip_match(
            &instead_of_drawing("top", 100),
            &instead_of_drawing("bottom", 1000),
        );
        assert_eq!(studied(&mut l), 100);
        flip(&mut l, it, by);
        for mut l in [l.restored(), l] {
            assert_eq!(studied(&mut l), 1000, "{by:?}");
        }
    }
}

/// REQ-OBJ-002; CR 710.2, 710.4: flipping is one-way, and only a flip card can do it.
#[test]
fn req_obj_002_flipping_is_one_way() {
    let (mut l, it) = flip_match(&half("top", 1, 100), &half("bottom", 3, 1000));
    flip(&mut l, it, By::Effect);
    flip(&mut l, it, By::Effect);
    assert_eq!(l.power(CARD), 5);

    let plain = bear("test.plain", json!([]));
    let turn = json!([{"op": "NATIVE_EFFECT", "id": "native.permanent.flip", "version": 1,
        "params": {"objects": within("BATTLEFIELD", has_type("Creature"))}}]);
    let mut l = open(&[plain, ritual(TURN, turn)]);
    field(&mut l.t, "test.plain");
    l.play(TURN);
    assert_eq!(l.permanent("test.plain")["status"]["flipped"], false);
    assert_eq!(l.counted(), (0, 0));
}
