// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `TIMING_PERMISSION` `LOYALTY`: loyalty abilities at any time their controller has priority
//! (CR 606.3; REQ-CAST-001, REQ-DSL-014). That each permanent does so once a turn still holds,
//! unless `TIMING_PERMISSION` `LOYALTY_TWICE` lets the controller of `objects` do it twice.

use super::World;
use crate::actions::{ActionHost, TimingContext};
use crate::events::Phase;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{ActivatedAbilityAST, RuleKind, RuleModification};
use fineprint_dsl::expr::ObjectSelectorAST;

const LOYALTY: &str = "LOYALTY";
const TWICE: &str = "LOYALTY_TWICE";
const BOAST_TWICE: &str = "BOAST_TWICE";
/// `n` more activations of the loyalty abilities of `objects`; several of them add up.
pub(super) const MORE: &str = "LOYALTY_MORE";
const EXHAUST_AGAIN: &str = "EXHAUST_AGAIN";
const POWER_UP_AGAIN: &str = "POWER_UP_AGAIN";

/// REQ-ING-008. What keeps a `LOYALTY` permission from being carried out.
pub(super) fn loyalty_timing_fault(rule: &RuleModification) -> Option<String> {
    let twice = rule.kind == RuleKind::TimingPermission
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == TWICE || v == BOAST_TWICE || v == EXHAUST_AGAIN);
            .is_some_and(|v| v == TWICE || v == BOAST_TWICE || v == POWER_UP_AGAIN);
    if twice {
        let sound = rule.cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "objects" | "players"))
            && rule.params.get("objects").is_some_and(|raw| {
                serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok()
            });
        return (!sound).then(|| {
            "TIMING_PERMISSION LOYALTY_TWICE, BOAST_TWICE, EXHAUST_AGAIN: they need objects, and nothing else"
            "TIMING_PERMISSION LOYALTY_TWICE, BOAST_TWICE, POWER_UP_AGAIN: they need objects, and \
             nothing else"
                .into()
        });
    }
    if rule.kind == RuleKind::TimingPermission
        && rule.params.get("action").is_some_and(|v| v == MORE)
    {
        let sound = rule.cost.is_none()
            && rule.params.keys().all(|k| {
                matches!(k.as_str(), "action" | "n" | "players")
                    || k.trim_start_matches("bound:") == "objects"
            })
            && rule
                .params
                .get("n")
                .and_then(serde_json::Value::as_i64)
                .is_some_and(|n| n > 0)
            && rule.params.get("objects").is_some_and(|raw| {
                serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok()
            });
        return (!sound).then(|| {
            "TIMING_PERMISSION LOYALTY_MORE: it needs objects and a positive number n".into()
        });
    }
    if rule.kind == RuleKind::TimingPermission
        && rule.params.get("action").is_some_and(|v| v == "FORETELL")
    {
        let sound = rule.cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "players"));
        return (!sound)
            .then(|| "TIMING_PERMISSION FORETELL: it has players, and nothing else".into());
    }
    if let Some(most) = rule.params.get("xMax")
        && rule.kind == RuleKind::TimingPermission
    {
        let sound = rule.params.get("action").is_some_and(|v| v == "CAST")
            && rule.params.get("timing").is_some_and(|v| v == "INSTANT")
            && rule.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}))
            && serde_json::from_value::<fineprint_dsl::expr::ValueExpressionAST>(most.clone())
                .is_ok();
        return (!sound).then(|| {
            "TIMING_PERMISSION xMax: a value, with the action CAST and timing INSTANT for SELF"
                .into()
        });
    }
    let ours = rule.kind == RuleKind::TimingPermission
        && rule.params.get("action").is_some_and(|v| v == LOYALTY);
    let sound = || {
        rule.cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "objects" | "timing" | "players"))
            && rule.params.get("timing").is_some_and(|v| v == "INSTANT")
            && rule
                .params
                .get("objects")
                .is_some_and(|raw| serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok())
    };
    (ours && !sound()).then(|| {
        "TIMING_PERMISSION LOYALTY: it needs timing INSTANT and objects, and nothing else".into()
    })
}

/// REQ-ING-008. As [`loyalty_timing_fault`], for a rule of a resolved effect that adds activations.
pub(super) fn added_loyalty_fault(rule: &RuleModification) -> Option<String> {
    let adds = rule.params.get("action").is_some_and(|v| v == MORE);
    adds.then(|| loyalty_timing_fault(rule)).flatten()
}

impl World {
    /// CR 702.142a, 101.1. Whether `p` may activate the boast ability `name` of `id` twice each turn.
    pub(super) fn boasts_twice(&self, p: PlayerId, id: ObjectId, name: &str) -> bool {
        self.play
            .rules
            .applying(RuleKind::TimingPermission, p)
            .any(|e| e.action() == Some(BOAST_TWICE) && self.combat_selects(e, "objects", id))
            && self.is_keyword_activation(id, name, "BOAST")
    }

    /// CR 702.177a, 101.1. Whether `p` may activate the exhaust ability `name` of `id` as though it
    /// hadn't been activated.
    pub(super) fn exhausts_again(&self, p: PlayerId, id: ObjectId, name: &str) -> bool {
        self.play
            .rules
            .applying(RuleKind::TimingPermission, p)
            .any(|e| e.action() == Some(EXHAUST_AGAIN) && self.combat_selects(e, "objects", id))
            && self.is_keyword_activation(id, name, "EXHAUST")
    /// CR 101.1. How many times more than it says the power-up ability `name` of `id` can be
    /// activated in a game: once for each `TIMING_PERMISSION` `POWER_UP_AGAIN`.
    pub(super) fn power_up_extras(&self, p: PlayerId, id: ObjectId, name: &str) -> u32 {
        let again = self
            .play
            .rules
            .applying(RuleKind::TimingPermission, p)
            .filter(|e| e.action() == Some(POWER_UP_AGAIN) && self.combat_selects(e, "objects", id))
            .count();
        if again == 0 || !self.is_keyword_activation(id, name, "POWER_UP") {
            return 0;
        }
        u32::try_from(again).unwrap_or(u32::MAX)
    }

    /// CR 606.3. Whether `id` may not activate another loyalty ability this turn.
    pub(super) fn loyalty_spent(&self, p: PlayerId, id: ObjectId) -> bool {
        let more = (self.play.rules)
            .applying(RuleKind::TimingPermission, p)
            .filter(|r| r.action() == Some(MORE) && self.combat_selects(r, "objects", id))
            .filter_map(|r| r.modification.params.get("n")?.as_i64())
            .fold(0_i64, i64::saturating_add);
        if more > 0 {
            let twice = (self.play.rules)
                .applying(RuleKind::TimingPermission, p)
                .any(|r| r.action() == Some(TWICE) && self.combat_selects(r, "objects", id));
            let uses = self.play.chronicle.loyalty_uses.get(&id).copied();
            let allowed = more.saturating_add(1 + i64::from(twice));
            return uses.unwrap_or(0) >= allowed;
        }
        self.play.loyalty.contains(&id)
            && (self.play.loyalty_again.contains(&id)
                || !self
                    .play
                    .rules
                    .applying(RuleKind::TimingPermission, p)
                    .any(|r| r.action() == Some(TWICE) && self.combat_selects(r, "objects", id)))
    }

    /// The time as the ability `a` of `id` sees it. With the permission, a loyalty ability without
    /// a restriction of its own finds the main phase and the empty stack that CR 606.3 asks for.
    pub(super) fn activation_timing(
        &self,
        p: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> TimingContext {
        let now = self.timing(p);
        if a.is_loyalty != Some(true) || a.timing.is_some() || now.sorcery_timing() {
            return now;
        }
        let permitted = self
            .play
            .rules
            .applying(RuleKind::TimingPermission, p)
            .any(|r| r.action() == Some(LOYALTY) && self.combat_selects(r, "objects", id));
        if !permitted {
            return now;
        }
        TimingContext {
            player: p,
            active_player: Some(p),
            phase: Some(Phase::PrecombatMain),
            step: None,
            stack_empty: true,
        }
    }
}
