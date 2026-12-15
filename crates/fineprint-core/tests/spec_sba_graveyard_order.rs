// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001, REQ-EVENT-001, REQ-ZONE-001
#[path = "spec_sba_support.rs"]
mod support;
use fineprint_core::choice::{ChoiceResponse, ChoiceType};
use fineprint_core::replacement::{Action, Modification, ReplacementEffect};
use fineprint_core::zones::{ZoneId, ZoneKind};
use support::*;

// CR 404.3 and 704.3: choose once per owner without changing move order.
#[test]
fn req_sba_001_zone_001_same_pass() {
    let mut s = Sim::new();
    let a = s.creature(P1, "test.first", 1, 0);
    let b = s.creature(P1, "test.second", 1, 0);
    for order in [[a, b], [b, a]] {
        let run = drive_sba_ordered(s.clone(), false, |i, req| {
            assert_eq!(i, 0);
            assert_eq!(req.choice_type, ChoiceType::OrderCards);
            assert_eq!(req.chooser, P1);
            assert!(!req.hidden);
            ChoiceResponse::SubmitOrdering {
                top: vec![],
                bottom: vec![],
                graveyard: order.to_vec(),
            }
        });
        assert_eq!(run.nonempty_batches().len(), 1);
        assert_eq!(
            run.after.zones.contents(ZoneId::Graveyard(P1)),
            order.map(|o| run.moved_to(o).unwrap())
        );
        assert_eq!(
            run.hash,
            drive_sba_ordered(s.clone(), false, |i, _| run.answers[i].clone()).hash
        );
    }
    let timeout = drive_sba_ordered(s.clone(), false, |_, r| r.default_on_timeout.clone());
    assert_eq!(
        timeout.after.zones.contents(ZoneId::Graveyard(P1)),
        [b, a].map(|o| timeout.moved_to(o).unwrap())
    );

    // CR 614.6: a redirected card no longer belongs to this group.
    s.add_replacement(ReplacementEffect::new(
        eid(1),
        sba_zone_change_of(a),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let redirected = drive_sba_ordered(s, false, |_, req| panic!("unexpected {req:?}"));
    assert_eq!(
        redirected.after.zone_of(redirected.moved_to(a).unwrap()),
        Some(ZoneKind::Exile)
    );
    assert_eq!(
        redirected.after.zone_of(redirected.moved_to(b).unwrap()),
        Some(ZoneKind::Graveyard)
    );
}
