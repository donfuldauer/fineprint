// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! "Pay any amount of life": the number that is chosen is the payment (REQ-CAST-001,
//! REQ-DSL-005; CR 119.4, 119.4b, 608.2d). Synthetic cards only.

#[path = "spec_api_undefined_x_support.rs"]
mod support;

use support::*;

/// "Pay any amount of life, then gain 100 life."
fn offering() -> CardDefinitionDSL {
    let effect = json!([{"op": "CHOOSE_FROM", "bind": "$paid",
        "choice": {"chooser": you(), "kind": "NUMBER", "min": lit(0), "max": lit(20)},
        "body": [{"op": "UNLESS", "payer": you(),
            "costX": {"MEMORY": "resolution.number.$paid"},
            "cost": [{"cost": "PAY_LIFE", "amount": "X"}],
            "body": [], "ifPaid": [gain(100)]}]}]);
    plain("{0}", effect)
}

/// The number is the only question: the life is paid without asking whether to pay it.
#[test]
fn req_cast_001_chosen_life_is_paid_without_a_second_question() {
    for n in [0, 3] {
        let mut t = begin_spell(vec![offering()], 0);
        let asked = resolve(&mut t, &[(P1, n)]);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(t.life(1), 120 - n);
    }
}
