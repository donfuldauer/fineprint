// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! SRS §§1.5, 14.4.3, 14.6. Exercise the live registry with every wire kind.
//! Ownership is tested at the private partition boundary in layers/post/rules.rs.
//! This tests routing and precedence, not the semantics of every script payload.

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, Verdict,
    build_rule_set,
};
use fineprint_dsl::{
    ability::{RuleKind, RuleModification},
    expr::PlayerSelectorAST,
};

struct Seats;
impl PostLayerEnvironment for Seats {
    fn players(&self) -> Vec<PlayerId> {
        vec![PlayerId::new(1), PlayerId::new(2)]
    }
    fn matches_player(
        &self,
        _: &PlayerSelectorAST,
        _: PlayerId,
        _: Option<ObjectId>,
        _: PlayerId,
    ) -> bool {
        unreachable!("fixed recipients")
    }
}

fn add(effects: &mut PostLayerEffects, id: u64, time: u64, kind: RuleKind, player: PlayerId) {
    let mut modification = RuleModification::new(kind);
    modification
        .params
        .insert("action".into(), "PLAY_LAND".into());
    effects
        .register_rule(
            EffectId::new(id),
            RuleEffect {
                source: None,
                controller: player,
                timestamp: Timestamp::new(time),
                origin: EffectOrigin::Resolved,
                players: PlayerAffected::Fixed([player].into()),
                modification,
            },
        )
        .unwrap();
}

#[test]
fn req_dsl_013_entries_are_disjoint_and_player_scoped() {
    let mut effects = PostLayerEffects::new();
    let player = PlayerId::new(1);
    for (id, &kind) in (1..).zip(RuleKind::ALL) {
        add(&mut effects, id, id, kind, player);
    }
    let rules = build_rule_set(&effects, &Seats);
    for (id, &kind) in (1..).zip(RuleKind::ALL) {
        let entries = rules.entries(kind);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, EffectId::new(id));
        assert_eq!(entries[0].modification.kind, kind);
        assert_eq!(rules.applying(kind, PlayerId::new(2)).count(), 0);
    }
}

#[test]
fn req_arch_002_req_dsl_013_prohibition_wins_every_timestamp_order() {
    for permission in [
        RuleKind::CastPermission,
        RuleKind::PlayPermission,
        RuleKind::TimingPermission,
    ] {
        for (a, b) in [(1, 2), (2, 1), (1, 1)] {
            let mut effects = PostLayerEffects::new();
            let player = PlayerId::new(1);
            add(&mut effects, 1, a, permission, player);
            add(&mut effects, 2, b, RuleKind::Prohibition, player);
            add(&mut effects, 3, a, RuleKind::AdditionalLandPlay, player);
            let rules = build_rule_set(&effects, &Seats);
            assert_eq!(
                rules.query(player, "PLAY_LAND", permission),
                Verdict::Prohibited {
                    by: EffectId::new(2)
                }
            );
            assert_eq!(rules.land_plays_allowed(player), 0);
            assert_eq!(rules.query(player, "OTHER", permission), Verdict::NoEffect);
            assert_eq!(rules.land_plays_allowed(PlayerId::new(2)), 1);
            assert!(effects.remove(EffectId::new(2)));
            let permitted = build_rule_set(&effects, &Seats);
            assert_eq!(
                permitted.query(player, "PLAY_LAND", permission),
                Verdict::Permitted {
                    by: EffectId::new(1)
                }
            );
            assert_eq!(permitted.land_plays_allowed(player), 2);
        }
    }
}
