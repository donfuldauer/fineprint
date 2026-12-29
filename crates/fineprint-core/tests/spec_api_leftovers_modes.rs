// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration refuses a second modal spell ability on one face, whose modes would take the place
//! of the first one's (REQ-ING-007, REQ-ING-008, REQ-DSL-005; #474; CR 601.2b). Public API only;
//! synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

/// REQ-ING-007, REQ-ING-008, REQ-DSL-005: two modal abilities are refused, one beside a plain ability
/// is fine.
#[test]
fn req_ing_007_008_one_modal_spell_ability_per_face() {
    let modal = |id: &str| {
        let mode = |name: &str, n: i64| json!({"id": name, "effect": [gain(n)]});
        json!({"kind": "SPELL", "abilityId": id, "effect": [],
            "modes": {"min": 1, "max": 1, "modes": [mode("a", 1), mode("b", 2)]}})
    };
    let plain = json!({"kind": "SPELL", "abilityId": "plain", "effect": [gain(3)]});
    let sorcery = |abilities: Value| card(THING, "Sorcery", &[], "{0}", abilities);
    refused(
        &sorcery(json!([modal("first"), modal("second")])),
        &[
            "second",
            "another spell ability of this face also has modes",
        ],
    );
    for one in [
        json!([modal("first"), plain]),
        json!([plain, modal("last")]),
    ] {
        accepted(&sorcery(one));
    }
}
