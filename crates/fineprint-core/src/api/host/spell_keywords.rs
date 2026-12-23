// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that stand for spell abilities, and ascend on a permanent (REQ-DSL-014).
use super::*;
use fineprint_dsl::ability::AbilityAST;

fn has_keyword(abilities: &[AbilityAST], name: &str) -> bool {
    abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == name))
}

impl World {
    /// CR 702.131b. Any time a player controls ten or more permanents, one of them with ascend,
    /// that player gets the city's blessing. Call it after each change of what a player
    /// controls, before trigger conditions are read (CR 702.131d).
    pub(super) fn check_ascend(&mut self) -> Result<(), Interrupt> {
        use crate::designations::{
            CITYS_BLESSING_THRESHOLD, DesignationHost, ascend_permanent_check,
        };
        use crate::layers::LayerModification;
        let ids = self.permanents.ids();
        if (ids.len() as i64) < CITYS_BLESSING_THRESHOLD
            || !(self
                .defs
                .values()
                .flat_map(|d| &d.faces)
                .any(|f| has_keyword(&f.abilities, "ASCEND"))
                || self.game.effects().iter().any(|(_, e)| {
                    matches!(&e.modification, LayerModification::AddAbility(a)
                        if has_keyword(std::slice::from_ref(a), "ASCEND"))
                }))
        {
            return Ok(());
        }
        let waiting: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p) && !self.has_citys_blessing(p))
            .collect();
        if waiting.is_empty() {
            return Ok(());
        }
        let with_ascend: std::collections::BTreeSet<_> = self
            .evaluated_permanents(&ids)
            .into_values()
            .filter(|view| has_keyword(&view.characteristics.abilities, "ASCEND"))
            .filter_map(|view| view.controller)
            .collect();
        for p in waiting {
            if with_ascend.contains(&p) {
                ascend_permanent_check(self, p);
            }
        }
        self.check_action()
    }
}
