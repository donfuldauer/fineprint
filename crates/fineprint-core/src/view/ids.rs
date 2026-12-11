// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Wire id strings (REQ-NET-002, SRS 15.2): `PLAYER_<n>`, `OBJ_<n>`, `CARD_<n>`, `EFF_<n>` with
//! `n` the id's numeric value, and the opaque hand slot ids `HAND_<owner>_<slot>`.

use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId};

/// `PLAYER_<n>`.
#[must_use]
pub fn player_wire(id: PlayerId) -> String {
    format!("PLAYER_{}", id.get())
}

/// `OBJ_<n>`.
#[must_use]
pub fn object_wire(id: ObjectId) -> String {
    format!("OBJ_{}", id.get())
}

/// `CARD_<n>`.
#[must_use]
pub fn card_wire(id: CardId) -> String {
    format!("CARD_{}", id.get())
}

/// `EFF_<n>`.
#[must_use]
pub fn effect_wire(id: EffectId) -> String {
    format!("EFF_{}", id.get())
}

/// `HAND_<owner>_<slot>`: the opaque id of the `slot`-th entry of `owner`'s hand in one
/// redacted view. It is not an engine id and says nothing about which card is in the slot.
#[must_use]
pub fn hand_slot_wire(owner: PlayerId, slot: usize) -> String {
    format!("HAND_{}_{slot}", owner.get())
}
