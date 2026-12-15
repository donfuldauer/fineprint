// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-CORE-004, REQ-TURN-003. CR 724.4 and CR 724.6 across all seats.
use fineprint_base::ids::{CardId, IdGenerator, PlayerId};
use fineprint_core::{
    knowledge::{HandView, Knowledge},
    turn::{InfoScope, PlayerControl},
    zones::{MoveRequest, ZoneKind, Zones, ZonesConfig},
};

#[test]
fn req_core_004_req_turn_003_every_controller_subject_viewer() {
    let seats = [1, 2, 3, 4].map(PlayerId::new);
    let mut zones = Zones::new(&seats, ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut k = Knowledge::new();
    for (i, &p) in (1_u64..).zip(&seats) {
        zones
            .create_object(
                &mut ids,
                CardId::new(i),
                p,
                MoveRequest::new(ZoneKind::Hand),
            )
            .unwrap();
        let card = zones
            .create_object(
                &mut ids,
                CardId::new(i + 10),
                p,
                MoveRequest::new(ZoneKind::Library),
            )
            .unwrap();
        k.add_known(&zones, card, p).unwrap();
    }
    for controller in seats {
        for active in seats {
            let mut control = PlayerControl::new();
            control.add_control_effect(active, controller);
            for enabled in [false, true, false] {
                if enabled {
                    control.begin_turn(active);
                }
                for viewer in seats {
                    let view = k.project_controlled(&zones, viewer, &control).unwrap();
                    for p in seats {
                        let entitled =
                            viewer == p || (enabled && p == active && viewer == controller);
                        assert_eq!(matches!(view.players[&p].hand, HandView::Own(_)), entitled);
                        assert_eq!(
                            view.players[&p].library.known_cards.len(),
                            usize::from(entitled)
                        );
                        assert_eq!(
                            control.can_view(viewer, p, InfoScope::OutsideGame),
                            viewer == p
                        );
                        assert_eq!(control.may_concede_for(viewer, p), viewer == p);
                    }
                }
                if enabled {
                    control.begin_turn(active);
                }
            }
        }
    }
}
