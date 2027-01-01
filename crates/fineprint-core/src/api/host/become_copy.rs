// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `native.permanent.become_copy` (REQ-DSL-015): a permanent becomes a copy of another object for a
//! duration (CR 707.2).

use super::*;
use crate::effects::EffectHost;
use crate::interp::{self, EvalContext, InterpEnv};
use crate::layers::{
    CopiableValues, CopyException, EffectOrigin, copiable_effect, copiable_values,
};
use fineprint_dsl::ability::AbilityAST;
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
    let known = params.keys().all(|key| {
        matches!(
            key.as_str(),
            "objects" | "of" | "duration" | EXCEPT | KEEP_THIS | GRANTS
        )
    });
    let readable = known
        && read::<ObjectSelectorAST>(&params, "objects").is_ok()
        && read::<ObjectSelectorAST>(&params, "of").is_ok()
        && read::<DurationAST>(&params, "duration").is_ok_and(|d| !d.starts_later())
        && params.get(KEEP_THIS).is_none_or(|v| *v == true)
        && granted(&params).is_ok_and(|g| !params.contains_key(GRANTS) || !g.is_empty());
    if !readable {
        return Some(
            "native.permanent.become_copy: needs the selectors `objects` and `of` and a \
             `duration`, and can have `except`, abilities \
             in `grants` and `keepThisAbility`: true"
                .into(),
        );
    }
    let why = exceptions(&params)
        .and_then(|list| Ok(super::tokens::check_copy(&list)?))
        .err()?;
    Some(match why {
        Interrupt::Error(e) => format!("native.permanent.become_copy: {}", e.explain()),
        Interrupt::Pending(_) => "native.permanent.become_copy: `except` asks for a choice".into(),
    })
}

/// "Except ...": the changed characteristics, with the keys of a copy token (CR 707.9).
const EXCEPT: &str = "except";
/// "Except it has this ability": the ability that is resolving (CR 707.9a).
const KEEP_THIS: &str = "keepThisAbility";

fn exceptions(params: &Params) -> Result<Vec<CopyException>, Interrupt> {
    match params.get(EXCEPT) {
        None => Ok(vec![]),
        Some(_) => crate::effects::value_exceptions(&read(params, EXCEPT)?, &[]),
    }
}

/// "Except it has '...'": abilities of the copy (CR 707.9a).
const GRANTS: &str = "grants";

fn granted(params: &Params) -> Result<Vec<AbilityAST>, Interrupt> {
    match params.get(GRANTS) {
        None => Ok(vec![]),
        Some(_) => read(params, GRANTS),
    }
}

/// Whether `v` holds the instruction that keeps the ability around it.
fn keeps_itself(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Array(items) => items.iter().any(keeps_itself),
        serde_json::Value::Object(map) => {
            (map.get("id")
                .is_some_and(|id| *id == "native.permanent.become_copy")
                && map
                    .get("params")
                    .and_then(|p| p.get(KEEP_THIS))
                    .is_some_and(|flag| *flag == true))
                || map.values().any(keeps_itself)
        }
        _ => false,
    }
}

impl World {
    /// CR 113.7a, 707.9a. The ability of the source that says "except it has this ability". An
    /// activated ability on the stack doesn't have its id, so the source is asked for the one with
    /// such an instruction, now or as it last existed.
    fn ability_kept(&self, ctx: &EvalContext) -> Result<AbilityAST, Interrupt> {
        ctx.source
            .and_then(|id| self.object(id).or_else(|| self.lki(id)))
            .into_iter()
            .flat_map(|view| view.characteristics.abilities)
            .find(|a| serde_json::to_value(a).is_ok_and(|v| keeps_itself(&v)))
            .ok_or_else(|| failure("the source doesn't have the ability to keep".into()))
    }

    /// CR 707.2. The copiable values of `original`. CR 608.2h: one that left its zone is copied as it
    /// last existed there. Without such a record there is nothing to copy.
    fn original_values(&self, original: ObjectId) -> Result<Option<CopiableValues>, Interrupt> {
        let departed = match self.zones.object(original) {
            Some(_) => None,
            None => match self.lki.get(original) {
                Some(record) => Some(record),
                None => return Ok(None),
            },
        };
        let permanent = departed.and_then(|record| record.permanent());
        // CR 708.2, 708.2a. The layer 1b effect ended when the permanent left.
        if let Some(p) = permanent.filter(|p| p.status().face_down) {
            let profile = super::tokens::face_down_profile(p)
                .characteristics()
                .clone();
            return Ok(Some(CopiableValues::plain(profile)));
        }
        let mut board = Board::copying(self, original);
        board.departed = departed.map(|record| Departed { record, permanent });
        let env = GameEnvironment::new(&self.game, &board);
        copiable_values(self.game.effects(), &env, original)
            .map(Some)
            .map_err(|e| failure(e.to_string()))
    }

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
        let mut originals =
            crate::effects::copy_originals(self, ctx, &read::<ObjectSelectorAST>(params, "of")?)?;
        originals.sort_unstable();
        originals.dedup();
        let &[original] = originals.as_slice() else {
            return Ok(());
        };
        if changed.is_empty() {
            return Ok(());
        }
        let Some(values) = self.original_values(original)? else {
            return Ok(());
        };
        let mut except = exceptions(params)?;
        except.extend(granted(params)?.into_iter().map(CopyException::GainAbility));
        if params.contains_key(KEEP_THIS) {
            except.push(CopyException::GainAbility(self.ability_kept(ctx)?));
        }
        // CR 202.3b, 202.3c. Also without exceptions: a copy of a back face has mana value 0.
        let except = super::tokens::with_fresh_ids(&values.characteristics.abilities, &except);
        let values = values.copy_with(&values.characteristics, &except);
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
