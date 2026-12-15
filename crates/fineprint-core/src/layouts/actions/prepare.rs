// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Prepare copies (CR 723.3, 723.4, 704.5e, 601.2i) (REQ-OBJ-002): becoming prepared creates a
//! copy in exile that only the prepared permanent's controller may cast.

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use fineprint_dsl::vocab::RulesVocabulary;

use crate::layouts::{LayoutError, become_prepared};
use crate::objects::Characteristics;
use crate::zones::ZoneKind;

/// The characteristics of the copy created as a permanent with definition `def` in `zone`
/// becomes prepared ([`become_prepared`]; CR 723.3a, 723.3c).
///
/// The copy has only the prepare spell's characteristics, which become its normal
/// characteristics (CR 723.3c). The permanent's controller creates it in exile, where it stays
/// while the permanent remains on the battlefield with the prepared designation: an exception
/// to CR 704.5e (see [`copy_survives`]). The caller gives the permanent the
/// [`crate::layouts::PREPARED_DESIGNATION`] designation and creates the copy.
///
/// # Errors
/// As [`become_prepared`]: [`LayoutError::LayoutMismatch`], [`LayoutError::BadFaces`],
/// [`LayoutError::InvalidCast`] off the battlefield, [`LayoutError::AlreadyPrepared`]
/// (CR 723.3a), then [`LayoutError::Object`].
pub fn create_prepare_copy(
    def: &CardDefinitionDSL,
    zone: ZoneKind,
    already_prepared: bool,
    vocab: &RulesVocabulary,
) -> Result<Characteristics, LayoutError> {
    // CR 723.3a, 723.3c: only a permanent with a prepare spell that isn't already prepared; the
    // copy has only the prepare spell's characteristics.
    become_prepared(def, zone, already_prepared, vocab)
}

/// The facts that decide whether a prepare copy may be cast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrepareCopyState {
    /// The prepared permanent that created the copy.
    pub source: ObjectId,
    /// The permanent is still on the battlefield.
    pub source_on_battlefield: bool,
    /// The permanent still has the prepared designation.
    pub source_prepared: bool,
    /// The permanent's current controller.
    pub source_controller: PlayerId,
    /// The zone the copy is in.
    pub copy_zone: ZoneKind,
}

/// Why a prepare copy (or a preparation card) can't be cast as a prepare spell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareCastError {
    /// The caster is not the prepared permanent's current controller (CR 723.3c).
    NotController,
    /// The permanent no longer has the prepared designation (CR 723.3c).
    NotPrepared,
    /// The copy is not in exile (CR 723.3c).
    CopyNotInExile,
    /// The permanent has left the battlefield (CR 723.3c).
    SourceLeft,
    /// A preparation card can't be cast using its prepare spell's characteristics (CR 723.3).
    FromCardItself,
}

/// Whether `caster` may cast the prepare copy described by `state` (CR 723.3c: "for as long as
/// the copy remains in exile, the prepared permanent's controller may cast the copy").
///
/// # Errors
/// The first failing check, in this order: [`PrepareCastError::CopyNotInExile`],
/// [`PrepareCastError::SourceLeft`], [`PrepareCastError::NotPrepared`],
/// [`PrepareCastError::NotController`] (only the permanent's current controller may cast it).
pub fn can_cast_prepare_copy(
    state: &PrepareCopyState,
    caster: PlayerId,
) -> Result<(), PrepareCastError> {
    // CR 723.3c: the copy is cast from exile.
    if state.copy_zone != ZoneKind::Exile {
        return Err(PrepareCastError::CopyNotInExile);
    }
    // CR 723.3c: the copy remains only while the permanent remains on the battlefield and
    // prepared.
    if !state.source_on_battlefield {
        return Err(PrepareCastError::SourceLeft);
    }
    if !state.source_prepared {
        return Err(PrepareCastError::NotPrepared);
    }
    // CR 723.3c: the prepared permanent's controller, at the time of casting.
    if caster != state.source_controller {
        return Err(PrepareCastError::NotController);
    }
    Ok(())
}

/// Whether a card with definition `def` may be cast using its prepare spell's characteristics:
/// never for a preparation card (CR 723.3); any other definition has no prepare spell to refuse.
///
/// # Errors
/// [`PrepareCastError::FromCardItself`] for a PREPARATION definition.
pub fn cast_from_card_allowed(def: &CardDefinitionDSL) -> Result<(), PrepareCastError> {
    // CR 723.3: preparation cards can't be cast using their inset frame's characteristics.
    if def.layout == LayoutBehavior::Preparation {
        return Err(PrepareCastError::FromCardItself);
    }
    Ok(())
}

/// Whether the permanent is prepared after its prepare copy becomes cast: never (CR 723.3c,
/// 601.2i: it loses the designation at the time the spell becomes cast).
#[must_use]
pub fn prepared_after_cast(prepared_before: bool) -> bool {
    let _ = prepared_before;
    false
}

/// Whether the permanent is prepared after becoming unprepared: never (CR 723.3b).
#[must_use]
pub fn prepared_after_unprepare(prepared_before: bool) -> bool {
    let _ = prepared_before;
    false
}

/// Whether a prepare copy still exists in exile: only while its permanent is on the battlefield
/// and prepared (CR 723.3c, an exception to CR 704.5e; otherwise the copy ceases to exist).
#[must_use]
pub fn copy_survives(source_on_battlefield: bool, source_prepared: bool) -> bool {
    source_on_battlefield && source_prepared
}
