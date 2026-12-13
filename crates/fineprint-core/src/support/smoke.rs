// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Minimal two-seat smoke host. The generated cast starts with paid costs and no
//! targets; the engine resolver chooses the destination. Never treat unsupported
//! instructions or unanswered choices as a successful resolution.
use crate::choice::{ChoiceContext, ChoiceError, ChoiceSession, Interrupt, Status};
use crate::keywords::KeywordRegistry;
use crate::layouts::{LayoutQuery, base_characteristics};
use crate::resolve::{
    EntryKind, EntryMode, PermanentSpellKind, ResolveState, SourceView, SpellDestination,
    SpellFacts, StackEntry, TargetRecord, resolve_top,
};
use crate::txn::Transactional;
use crate::zones::{MoveRequest, ZoneKind, Zones, ZonesConfig};
use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::expr::Zone;
use fineprint_dsl::vocab::RulesVocabulary;

#[derive(Clone)]
struct Host {
    zones: Zones,
    ids: IdGenerator<ObjectId>,
    entry: StackEntry,
    destination: Option<ZoneKind>,
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        sha256(&encode_to_vec(&self.zones))
    }
    fn priority_player(&self) -> Option<PlayerId> {
        None
    }
    fn carry_durable(restored: Self, _: &Self, _: &Self) -> Self {
        restored
    }
}

impl Host {
    fn finish(&mut self, id: ObjectId, zone: ZoneKind) -> bool {
        self.destination = self
            .zones
            .move_object(&mut self.ids, id, MoveRequest::new(zone))
            .ok()
            .map(|m| m.to.kind());
        self.destination == Some(zone)
    }
}

impl ResolveState for Host {
    fn stack_top(&self) -> Option<ObjectId> {
        self.zones.object(self.entry.id).map(|o| o.id)
    }
    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry> {
        (id == self.entry.id).then(|| self.entry.clone())
    }
    fn source_in_original_zone(&self, _: &StackEntry) -> bool {
        true
    }
    fn target_in_original_zone(&self, _: &StackEntry, _: &TargetRecord) -> bool {
        false
    }
    fn target_still_matches(&self, _: &StackEntry, _: &TargetRecord, _: SourceView) -> bool {
        false
    }
    fn intervening_if_holds(&self, _: &StackEntry, _: SourceView) -> bool {
        false
    }
    fn remove_ability(&mut self, _: ObjectId) {}
    fn move_spell(&mut self, id: ObjectId, to: SpellDestination) {
        if to == SpellDestination::Graveyard {
            self.finish(id, ZoneKind::Graveyard);
        }
    }
    fn enter_battlefield(&mut self, id: ObjectId, _: EntryMode) -> bool {
        self.finish(id, ZoneKind::Battlefield)
    }
    fn merge_with(
        &mut self,
        _: &mut ChoiceContext<'_>,
        _: ObjectId,
        _: ObjectId,
    ) -> Result<(), Interrupt> {
        Err(Interrupt::Error(ChoiceError::Procedure(
            "smoke host cannot merge".into(),
        )))
    }
}

pub(super) fn run(d: &CardDefinitionDSL) -> Result<(), String> {
    check(d).map_err(|e| format!("smoke test: {e}"))
}

fn check(d: &CardDefinitionDSL) -> Result<(), String> {
    let vocab = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let chars =
        |zone| base_characteristics(d, &LayoutQuery::new(zone), vocab).map_err(|e| e.to_string());
    let hand = chars(ZoneKind::Hand)?;
    let land = hand.card_types.contains("Land");
    let mut registry = None;
    let mut seen = std::collections::BTreeSet::new();
    for a in d.faces.iter().flat_map(|f| &f.abilities) {
        if !seen.insert(&a.base().ability_id) {
            return Err("duplicate ability id".into());
        }
        match a {
            AbilityAST::Keyword(k) => {
                registry
                    .get_or_insert_with(KeywordRegistry::with_all)
                    .expand(k)
                    .map_err(|e| e.to_string())?;
            }
            AbilityAST::Spell(s)
                if !s.effect.is_empty() || s.targets.is_some() || s.modes.is_some() =>
            {
                return Err("spell instructions need a scenario host supporting effects".into());
            }
            _ => {}
        }
        for zone in a.base().functions_in.iter().flatten() {
            let zone = match zone {
                Zone::Library => ZoneKind::Library,
                Zone::Hand => ZoneKind::Hand,
                Zone::Battlefield => ZoneKind::Battlefield,
                Zone::Graveyard => ZoneKind::Graveyard,
                Zone::Stack => ZoneKind::Stack,
                Zone::Exile => ZoneKind::Exile,
                Zone::Command => ZoneKind::Command,
                Zone::Ante | Zone::OutsideGame => return Err("unsupported functionsIn zone".into()),
            };
            if !chars(zone)?.abilities.contains(a) {
                return Err(format!("{} unavailable in {zone:?}", a.base().ability_id));
            }
        }
    }
    let player = PlayerId::new(1);
    let mut zones = Zones::new(&[player, PlayerId::new(2)], ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let card = zones
        .create_object(
            &mut ids,
            CardId::new(1),
            player,
            MoveRequest::new(ZoneKind::Hand),
        )
        .map_err(|e| e.to_string())?;
    let to = if land {
        ZoneKind::Battlefield
    } else {
        ZoneKind::Stack
    };
    let id = zones
        .move_object(&mut ids, card, MoveRequest::new(to))
        .map_err(|e| e.to_string())?
        .new;
    let c = chars(to)?;
    if land {
        return Ok(());
    }
    let (facts, expected) = if c.card_types.contains("Instant") || c.card_types.contains("Sorcery")
    {
        (SpellFacts::instant_or_sorcery(), ZoneKind::Graveyard)
    } else if c.subtypes.contains("Aura")
        || ![
            "Artifact",
            "Battle",
            "Creature",
            "Enchantment",
            "Planeswalker",
        ]
        .iter()
        .any(|t| c.card_types.contains(*t))
    {
        return Err("no supported cast or play".into());
    } else {
        (
            SpellFacts::permanent(PermanentSpellKind::Plain),
            ZoneKind::Battlefield,
        )
    };
    let entry = StackEntry {
        id,
        controller: player,
        owner: player,
        source: None,
        kind: EntryKind::Spell(facts),
        targets: Vec::new(),
        has_intervening_if: false,
        instructions: Vec::new(),
    };
    let session = ChoiceSession::start(
        Host {
            zones,
            ids,
            entry,
            destination: None,
        },
        resolve_top,
    )
    .map_err(|e| e.to_string())?;
    if !matches!(session.status(),Status::Done{state,..} if state.destination==Some(expected)) {
        return Err("spell did not resolve".into());
    }
    chars(expected)?;
    Ok(())
}
