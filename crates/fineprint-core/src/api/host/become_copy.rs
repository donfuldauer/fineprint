// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `native.permanent.become_copy` (REQ-DSL-015): a permanent becomes a copy of another object for a
//! duration (CR 707.2).

use super::*;
use crate::effects::EffectHost;
use crate::interp::{self, EvalContext};
use crate::layers::{EffectOrigin, copiable_effect, copiable_values};
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::ObjectSelectorAST;

fn invalid() -> Interrupt {
    broken("invalid native effect parameter")
}

type Params = BTreeMap<String, serde_json::Value>;

fn read<T: serde::de::DeserializeOwned>(params: &Params, key: &str) -> Result<T, Interrupt> {
    let raw = params.get(key).ok_or_else(invalid)?;
    serde_json::from_value(raw.clone()).map_err(|_| invalid())
}

/// REQ-ING-008. Why an instruction names this native effect with parameters that it can't read.
/// `call` is the encoded instruction.
pub(super) fn copy_call_fault(call: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    if call.get("id")?.as_str()? != "native.permanent.become_copy" {
        return None;
    }
    let params: Params = match call.get("params").and_then(|p| p.as_object()) {
        Some(p) => p.clone().into_iter().collect(),
        None => Params::new(),
    };
    let readable = params.len() == 3
        && read::<ObjectSelectorAST>(&params, "objects").is_ok()
        && read::<ObjectSelectorAST>(&params, "of").is_ok()
        && read::<DurationAST>(&params, "duration").is_ok();
    (!readable).then(|| {
        "native.permanent.become_copy: needs exactly the selectors `objects` and `of` and a \
         `duration`"
            .into()
    })
}

impl World {
    /// CR 611.2c, 707.2, 707.2b. The permanents `objects` become copies of the one object `of` for
    /// `duration`. The values are those of the resolution: a later change of the original doesn't
    /// matter. Nothing happens if there is no original any more.
    pub(super) fn become_copy_native(
        &mut self,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        let select = |key| -> Result<Vec<ObjectId>, Interrupt> {
            let selector: ObjectSelectorAST = read(params, key)?;
            Ok(interp::select_objects(self, ctx, &selector)
                .map_err(|_| invalid())?
                .items)
        };
        let duration: DurationAST = read(params, "duration")?;
        let mut changed = select("objects")?;
        changed.retain(|&id| self.live_controller(id).is_some());
        let originals = select("of")?;
        let &[original] = originals.as_slice() else {
            return Ok(());
        };
        if changed.is_empty() {
            return Ok(());
        }
        let values = {
            let board = Board::of(self);
            let env = GameEnvironment::new(&self.game, &board);
            copiable_values(self.game.effects(), &env, original)
                .map_err(|e| failure(e.to_string()))?
        };
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = copiable_effect(
            &values,
            None,
            ctx.controller,
            EffectOrigin::Resolved,
            timestamp,
            changed.iter().copied().collect(),
        );
        let id = self
            .game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))?;
        self.expire_effect(id, &duration)
            .map_err(|e| failure(e.to_string()))?;
        self.refresh_statics(&changed)
    }
}
