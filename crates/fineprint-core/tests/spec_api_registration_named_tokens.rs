// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A token that a card names by its `cardDefId` can be registered before or after the card
//! (REQ-ING-008, REQ-ING-014). The support status of the card doesn't depend on that, so a compiled
//! database, which holds the cards in the order of their ids, reproduces it.

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};

const MAKER: &str = include_str!("../../../tests/fixtures/cards/demo/drone_builder.json");
const TOKEN: &str = include_str!("../../../tests/fixtures/cards/demo/drone_token.json");

/// REQ-ING-008, REQ-ING-014 (#428). Together in either order, one after the other, and alone.
#[test]
fn req_ing_008_status_does_not_depend_on_when_a_token_is_registered() {
    let [maker, token] =
        [MAKER, TOKEN].map(|text| CardDefinitionDSL::from_json(text.as_bytes()).unwrap());
    let orders: [&[&[&CardDefinitionDSL]]; 5] = [
        &[&[&maker, &token]],
        &[&[&token, &maker]],
        &[&[&maker], &[&token]],
        &[&[&token], &[&maker]],
        &[&[&maker]],
    ];
    for (at, batches) in orders.into_iter().enumerate() {
        let mut engine = RulesEngine::new();
        for batch in batches {
            let report =
                engine.register_card_definitions(batch.iter().map(|d| (*d).clone()).collect());
            assert!(report.rejected.is_empty(), "{at}: {report:?}");
        }
        let card = engine.card_definition(&maker.card_def_id).unwrap();
        assert_eq!(card.support_status, SupportStatus::AutoParsed, "{at}");
        assert_eq!(card, &maker, "{at}");
    }
}
