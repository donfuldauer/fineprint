// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration judges each ability by the face that has it: `functionsIn` can name a zone where only
//! that face gives the characteristics, and no zone where it never does (REQ-ING-007, REQ-ING-008,
//! REQ-ING-010a; issue #497). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

/// A card of `layout` whose second face has one ability that functions in `zone`.
fn two_faced(
    layout: LayoutBehavior,
    kinds: [FaceKind; 2],
    types: [&str; 2],
    zone: &str,
) -> CardDefinitionDSL {
    let mut a = if types[1] == "Sorcery" {
        json!({"kind": "SPELL", "abilityId": "second", "effect": [gain(1)]})
    } else {
        triggered(
            "second",
            json!({"kind": "ENTERS", "subject": itself()}),
            json!([gain(1)]),
        )
    };
    a["functionsIn"] = json!([zone]);
    let mut d = card(THING, types[0], &[], "{1}", json!([]));
    let mut second = card("test.second", types[1], &[], "{1}", json!([a]))
        .faces
        .remove(0);
    d.faces[0].face_kind = kinds[0];
    second.face_kind = kinds[1];
    if matches!(
        kinds[1],
        FaceKind::Back | FaceKind::MeldResult | FaceKind::Flipped
    ) {
        second.mana_cost = None;
    }
    d.faces.push(second);
    d.layout = layout;
    d.seal().unwrap()
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a (#497): every layout with a second face, with the zone in
/// which that face functions and one in which it can't be.
#[test]
fn req_ing_007_008_010a_functions_in_belongs_to_the_face() {
    use FaceKind as F;
    use LayoutBehavior as L;
    let back = [F::Main, F::Back];
    let halves = [F::LeftHalf, F::RightHalf];
    let (artifacts, creatures) = (["Artifact"; 2], ["Creature"; 2]);
    let spell = ["Creature", "Sorcery"];
    let field = ("BATTLEFIELD", Some("GRAVEYARD"));
    let stack = ("STACK", Some("BATTLEFIELD"));
    let rows = [
        (L::DfcNonmodal, back, artifacts, field),
        (L::DfcToken, back, artifacts, ("BATTLEFIELD", None)),
        (L::Flip, [F::Main, F::Flipped], creatures, field),
        (L::Meld, [F::Main, F::MeldResult], creatures, field),
        (L::Room, halves, ["Enchantment"; 2], ("BATTLEFIELD", None)),
        (L::Split, halves, ["Sorcery"; 2], ("STACK", None)),
        (L::Adventurer, [F::Main, F::Adventure], spell, stack),
        (L::Omen, [F::Main, F::Omen], spell, stack),
        (L::Preparation, [F::Main, F::PrepareSpell], spell, stack),
        (
            L::Prototype,
            [F::Main, F::Prototype],
            creatures,
            ("BATTLEFIELD", None),
        ),
    ];
    each_case(
        rows.map(|row| (format!("{:?}", row.0), row)),
        |(layout, kinds, types, (good, bad))| {
            accepted(&two_faced(layout, kinds, types, good));
            if let Some(bad) = bad {
                refused(
                    &two_faced(layout, kinds, types, bad),
                    &["second unavailable in"],
                );
            }
        },
    );
    // CR 111.7. A token has no place in any other zone, whatever its face.
    refused(
        &two_faced(L::DfcToken, back, artifacts, "GRAVEYARD"),
        &["invalid placement"],
    );
}

/// REQ-ING-008, REQ-ING-010a (#428, #497): the abilities of a second face are resolved too.
#[test]
fn req_ing_008_the_ability_of_a_second_face_is_resolved() {
    let mut d = two_faced(
        LayoutBehavior::DfcNonmodal,
        [FaceKind::Main, FaceKind::Back],
        ["Artifact"; 2],
        "BATTLEFIELD",
    );
    let broken = enters(json!([gains(unknown_token())]));
    d.faces[1].abilities = serde_json::from_value(json!([broken])).unwrap();
    refused(&d.seal().unwrap(), &["enters"]);
}
