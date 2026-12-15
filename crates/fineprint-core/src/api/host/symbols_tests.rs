// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Synthetic payment and announcement regressions (REQ-CAST-001, REQ-API-002).
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, PayState};
use crate::mana::ManaType;
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;

const P: PlayerId = PlayerId::new(1);

fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut std::sync::Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .unwrap()
        .faces[0]
}

fn spell(w: &mut World, cost: &str) -> CastRequest {
    let object = w.zones.contents(ZoneId::Hand(P))[0];
    face(w, object).mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    CastRequest {
        caster: P,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    }
}

#[test]
fn req_api_002_colors_share_one_mana_source() {
    for tap in [false, true] {
        let (mut w, id) = world(1, 1);
        let mut costs = vec![];
        if tap {
            costs.push(json!({"cost":"TAP_SOURCE"}));
        }
        costs.push(json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}));
        let f = face(&mut w, id);
        f.card_types = vec!["Artifact".into()];
        f.abilities = [("first","{W}"),("second","{U}")].map(|(name,output)|serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":name,"isManaAbility":true,"cost":costs,
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":output}}]
        })).expect("valid mana ability")).into();
        assert_eq!(w.mana_abilities(P).is_empty(), tap);
        if tap {
            w.permanents.set_tapped(id, false).unwrap();
        }
        assert_eq!(
            w.mana_abilities(P),
            vec![(id, "first".into()), (id, "second".into())]
        );
        for (cost, ok) in [
            ("{W}", true),
            ("{U}", true),
            ("{W}{U}", false),
            ("{2}", false),
        ] {
            let req = spell(&mut w, cost);
            assert_eq!(w.affordable(&req), ok);
        }
        assert!(
            w.activate_mana_ability(PlayerId::new(2), id, "second")
                .is_err()
        );
        assert!(w.mana_pool(P).is_empty());
        w.activate_mana_ability(P, id, "second")
            .expect("pay sacrifice once");
        assert_eq!(
            w.mana_pool(P).units(),
            &[crate::mana::ManaUnit::new(ManaType::Blue, id)]
        );
        assert!(w.permanents.get(id).is_none());
        assert!(w.activate_mana_ability(P, id, "first").is_err());
    }
}
