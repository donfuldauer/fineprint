// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `PROHIBITION` `ENTER_BATTLEFIELD`: cards in the zones that a rule names can't be put onto the
//! battlefield from there (CR 101.2; REQ-EVENT-001, REQ-DSL-014). A spell that resolves
//! comes from the stack, so it isn't stopped.

use super::*;
use crate::interp::InterpEnv;
use fineprint_dsl::ability::{RuleKind, RuleModification};
use fineprint_dsl::expr::{ObjectSelectorAST, Zone};

const ENTER_BATTLEFIELD: &str = "ENTER_BATTLEFIELD";

/// REQ-ING-008. What keeps an `ENTER_BATTLEFIELD` prohibition from being carried out.
pub(super) fn entry_ban_fault(rule: &RuleModification) -> Option<String> {
    let ours = rule.kind == RuleKind::Prohibition
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == ENTER_BATTLEFIELD);
    let zoned = |sel: ObjectSelectorAST| match sel {
        ObjectSelectorAST::Filter(f) => {
            f.count.is_none()
                && f.zones.is_some_and(|zones| {
                    !zones.is_empty()
                        && zones.iter().all(|z| {
                            matches!(
                                z,
                                Zone::Graveyard
                                    | Zone::Library
                                    | Zone::Hand
                                    | Zone::Exile
                                    | Zone::Command
                            )
                        })
                })
        }
        _ => false,
    };
    let sound = || {
        rule.params
            .keys()
            .all(|k| matches!(k.as_str(), "action" | "objects"))
            && rule
                .params
                .get("objects")
                .and_then(|raw| serde_json::from_value(raw.clone()).ok())
                .is_some_and(zoned)
    };
    (ours && !sound()).then(|| {
        "PROHIBITION ENTER_BATTLEFIELD: it needs objects in a graveyard, library, hand, exile or command zone, \
         and nothing else"
            .into()
    })
}

impl World {
    /// CR 101.2. The batch without the exiles that what is resolving can't cause.
    fn without_banned_exiles(&self, batch: EventBatch) -> Result<EventBatch, Interrupt> {
        let rules = self.live_rules()?;
        let bans = rules.entries(RuleKind::Prohibition);
        if !bans.iter().any(|e| e.action() == Some("EXILE")) {
            return Ok(batch);
        }
        let banned = |e: &GameEvent| match e {
            GameEvent::ZoneChange {
                object, request, ..
            } if request.to == ZoneKind::Exile && self.permanents.get(*object).is_some() => self
                .live_controller(*object)
                .is_some_and(|p| self.cause_prohibited("EXILE", p, Some(*object))),
            _ => false,
        };
        let kept = batch.events().iter().filter(|e| !banned(e.event()));
        Ok(EventBatch::new(kept.cloned().collect()))
    }

    /// CR 101.2. The batch without the entries that can't happen. Each card is judged where
    /// it is.
    pub(super) fn without_banned_entries(
        &self,
        batch: EventBatch,
    ) -> Result<EventBatch, Interrupt> {
        let batch = self.without_banned_exiles(batch)?;
        let entrant = |e: &GameEvent| match e {
            GameEvent::ZoneChange {
                object, request, ..
            } if request.to == ZoneKind::Battlefield => Some(*object),
            _ => None,
        };
        if !batch.events().iter().any(|e| entrant(e.event()).is_some()) {
            return Ok(batch);
        }
        let rules = self.live_rules()?;
        let bans: Vec<_> = rules
            .entries(RuleKind::Prohibition)
            .iter()
            .filter(|e| e.action() == Some(ENTER_BATTLEFIELD))
            .collect();
        if bans.is_empty() {
            return Ok(batch);
        }
        let banned = |id| {
            self.object(id)
                .is_some_and(|view| bans.iter().any(|ban| self.covers(ban, &view)))
        };
        let kept = batch
            .events()
            .iter()
            .filter(|e| !entrant(e.event()).is_some_and(banned))
            .cloned()
            .collect();
        Ok(EventBatch::new(kept))
    }
}
