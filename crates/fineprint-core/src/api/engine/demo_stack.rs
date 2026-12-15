// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Read-only stack relationships for the local demo. No session data is serialized here.
use std::collections::{BTreeMap, BTreeSet};

use super::{ApiError, IRulesEngine, MatchSessionId, RulesEngine, Viewer};
use crate::choice::ChoiceTarget;
use crate::resolve::{EntryKind, StackEntry};
use crate::view::{HandEntryView, object_wire, player_wire};
use serde_json::{Value, json};

impl RulesEngine {
    /// Project announced stack links for a validated demo viewer, top first.
    /// Unlike object identifiers, stack ordinals last only for this one rendering.
    #[doc(hidden)]
    pub fn demo_stack(&self, session: MatchSessionId, viewer: Viewer) -> Result<Value, ApiError> {
        let entries = self.session(session)?.live.play.demo_entries();
        if let Viewer::Player(p) = viewer {
            self.session(session)?.check_player(p)?;
        }
        if entries.is_empty() {
            return Ok(Value::Array(Vec::new()));
        }
        let view = self.get_player_view(session, viewer)?;
        let zones = &view.zones;
        let visible = zones
            .battlefield
            .iter()
            .chain(&zones.stack)
            .chain(zones.graveyards.values().flatten())
            .chain(&zones.exile)
            .chain(&zones.command)
            .chain(
                zones
                    .hands
                    .values()
                    .flatten()
                    .filter_map(|slot| match slot {
                        HandEntryView::Visible(card) => Some(card.as_ref()),
                        HandEntryView::Hidden(_) => None,
                    }),
            )
            .map(|card| card.object_id.as_str())
            .chain(view.players.iter().map(|player| player.player_id.as_str()))
            .collect();
        Ok(project(entries, &visible))
    }
}

fn project(entries: &[StackEntry], visible: &BTreeSet<&str>) -> Value {
    let allowed = |id: String| visible.contains(id.as_str()).then_some(id);
    let links: BTreeMap<_, _> = entries
        .iter()
        .rev()
        .enumerate()
        .map(|(ordinal, entry)| {
            let object = allowed(object_wire(entry.id));
            (
                entry.id,
                object.unwrap_or_else(|| format!("STACK_{ordinal}")),
            )
        })
        .collect();
    Value::Array(
        entries
            .iter()
            .rev()
            .map(|entry| {
                let kind = match entry.kind {
                    EntryKind::Spell(_) => "spell",
                    EntryKind::Activated => "activated",
                    EntryKind::Triggered(_) => "triggered",
                };
                let targets: Vec<_> = entry
                    .targets
                    .iter()
                    .map(|record| match record.target {
                        ChoiceTarget::Player(p) => allowed(player_wire(p)),
                        ChoiceTarget::Object(id) => {
                            links.get(&id).cloned().or_else(|| allowed(object_wire(id)))
                        }
                    })
                    .collect();
                json!({
                    "kind": kind,
                    "controller": allowed(player_wire(entry.controller)),
                    "object": allowed(object_wire(entry.id)),
                    "source": entry.source.and_then(|id| allowed(object_wire(id))),
                    "targets": targets,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::{P1, P2, started};
    use crate::format::TimeoutPolicy;
    use crate::resolve::{SpellFacts, TargetRecord};
    use crate::triggers::{PendingTrigger, TriggerOrigin};
    use crate::zones::ZoneId;
    use fineprint_base::ids::{ObjectId, PlayerId};

    fn entry(id: u64, kind: EntryKind, targets: &[ChoiceTarget]) -> StackEntry {
        StackEntry {
            id: ObjectId::new(id),
            controller: P1,
            owner: P1,
            source: None,
            kind,
            targets: targets
                .iter()
                .enumerate()
                .map(|(n, &target)| TargetRecord {
                    slot: u32::try_from(n).expect("slot"),
                    target,
                })
                .collect(),
            has_intervening_if: false,
            instructions: vec![],
        }
    }

    /// REQ-NET-002 REQ-NET-003 REQ-API-002: hidden source and target identifiers
    /// must not cross the viewer boundary, even when an ability refers to them.
    #[test]
    fn demo_viewer_hides_secret_links_and_preserves_state() {
        let (mut engine, session) = started(TimeoutPolicy::AutoPass, 45);
        assert_eq!(
            engine.demo_stack(session, Viewer::Spectator).unwrap(),
            json!([])
        );
        assert!(
            engine
                .demo_stack(session, Viewer::Player(PlayerId::new(99)))
                .is_err()
        );
        let world = &mut engine.session_mut(session).unwrap().live;
        let secret = world.zones.contents(ZoneId::Hand(P1))[0];
        let mut ability = entry(
            300,
            EntryKind::Activated,
            &[ChoiceTarget::Object(secret), ChoiceTarget::Player(P2)],
        );
        ability.source = Some(secret);
        world.play.demo_push(ability);
        let before = engine.serialize_state(session).unwrap();
        for viewer in [Viewer::Spectator, Viewer::Player(P2)] {
            let view = engine.get_player_view(session, viewer).unwrap();
            assert_eq!(view.zones.stack[0].object_id, "OBJ_300");
            assert_eq!(
                engine.demo_stack(session, viewer).unwrap(),
                json!([{
                    "kind":"activated","controller":"PLAYER_1","object":view.zones.stack[0].object_id,"source":null,
                    "targets":[null,"PLAYER_2"]
                }])
            );
        }
        let own = engine.demo_stack(session, Viewer::Player(P1)).unwrap();
        assert_eq!(own[0]["source"], object_wire(secret));
        assert_eq!(own[0]["targets"][0], object_wire(secret));
        assert_eq!(before, engine.serialize_state(session).unwrap());
    }

    /// REQ-CAST-002 REQ-NFR-003: preserve slot and entry ordering without exporting
    /// executable instructions or internal trigger identifiers.
    #[test]
    fn demo_stack_top_first_preserves_order_and_ordinals() {
        let trigger = PendingTrigger {
            snapshot: None,
            occurrences: vec![],
            origin: TriggerOrigin::Event,
            controller: P1,
            source: None,
            ability_id: "private".into(),
            bindings: Default::default(),
            optional: false,
            responds_to_trigger: false,
            targets: vec![],
            modes: None,
        };
        let stack = [
            entry(31, EntryKind::Triggered(trigger), &[]),
            entry(
                32,
                EntryKind::Spell(SpellFacts::instant_or_sorcery()),
                &[
                    ChoiceTarget::Player(P1),
                    ChoiceTarget::Object(ObjectId::new(31)),
                    ChoiceTarget::Object(ObjectId::new(99)),
                    ChoiceTarget::Player(P1),
                ],
            ),
        ];
        let visible = BTreeSet::from(["OBJ_32", "PLAYER_1"]);
        assert_eq!(
            project(&stack, &visible),
            json!([
                {"kind":"spell","controller":"PLAYER_1","object":"OBJ_32","source":null,
                    "targets":["PLAYER_1","STACK_1",null,"PLAYER_1"]},
                {"kind":"triggered","controller":"PLAYER_1","object":null,"source":null,"targets":[]}
            ])
        );
    }
}
