// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Optional public ante records (REQ-ZONE-001).
use super::FormatConfig;
use crate::view::{AnteCardView, card_wire, object_wire, player_wire};
use fineprint_base::{
    encode::CanonicalEncode,
    ids::{CardId, ObjectId, PlayerId},
};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use std::collections::BTreeMap;

pub(crate) fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "ante".into();
    f.players.min = 2;
    f.ante = true;
    f
}

// CR 407.3. This restriction applies to both deck and sideboard.
pub(crate) fn allowed(d: &CardDefinitionDSL, f: &FormatConfig) -> bool {
    f.ante
        || !d
            .faces
            .iter()
            .flat_map(|face| &face.abilities)
            .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="ANTE_ONLY"))
}

// CR 407.2 and 800.4n. Kept separate from ordinary zones so a departing
// player's contribution does not cease to exist.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ante(BTreeMap<ObjectId, (CardId, PlayerId)>);

crate::rename::rename_ids!(Ante(0));
impl Ante {
    pub(crate) fn insert(&mut self, id: ObjectId, card: CardId, owner: PlayerId) {
        self.0.insert(id, (card, owner));
    }
    pub(crate) fn cards(&self) -> impl Iterator<Item = CardId> + '_ {
        self.0.values().map(|&(card, _)| card)
    }
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        if !self.0.is_empty() {
            out.extend_from_slice(b"ante");
            (self.0.len() as u64).encode_canonical(out);
            for (id, (card, owner)) in &self.0 {
                id.encode_canonical(out);
                card.encode_canonical(out);
                owner.encode_canonical(out);
            }
        }
    }
    pub(crate) fn view(
        &self,
        defs: &BTreeMap<CardId, CardDefinitionDSL>,
        winner: Option<PlayerId>,
    ) -> Vec<AnteCardView> {
        self.0
            .iter()
            .filter_map(|(&id, &(card, p))| {
                Some(AnteCardView {
                    object_id: object_wire(id),
                    card_id: card_wire(card),
                    card_def_id: defs.get(&card)?.card_def_id.clone(),
                    owner_id: player_wire(winner.unwrap_or(p)),
                })
            })
            .collect()
    }
}
