// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Per-object Memory: choices, spell history and the Linked Store (REQ-CORE-007).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fineprint_base::encode::{CanonicalEncode, put_variant};
use fineprint_base::ids::{LinkId, ObjectId, PlayerId};

use super::error::MemoryError;
use super::linked::{DurableRef, LinkEntry, LinkedStore};
use crate::zones::{Moved, ZoneKind, Zones};

/// What the keys of the numbers start with that a spell fixes as it is cast.
pub(crate) const CAST_FACT: &str = "cast.fact.";

/// A value chosen for an object, for example as it entered the battlefield or as it resolved
/// (REQ-CORE-007, CR 607.2d, CR 614.12a). Read back by the linked ability that refers to "the
/// chosen [value]".
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ChoiceValue {
    /// A chosen color.
    Color(String),
    /// A chosen creature type.
    CreatureType(String),
    /// A chosen card name.
    CardName(String),
    /// A chosen player.
    Player(PlayerId),
    /// A chosen number.
    Number(i64),
    /// A chosen mode (an index).
    Mode(u32),
    /// A chosen anchor word (CR 614.12c).
    Anchor(String),
    /// A chosen card type.
    CardType(String),
    /// A chosen object.
    Object(ObjectId),
}

impl crate::rename::Rename for ChoiceValue {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            ChoiceValue::Object(id) => id.rename(to),
            ChoiceValue::Color(_)
            | ChoiceValue::CreatureType(_)
            | ChoiceValue::CardName(_)
            | ChoiceValue::Player(_)
            | ChoiceValue::Number(_)
            | ChoiceValue::Mode(_)
            | ChoiceValue::Anchor(_)
            | ChoiceValue::CardType(_) => {}
        }
    }
}

impl ChoiceValue {
    /// The word of a choice that is one, for the text token of the ability that reads it
    /// (CR 607.2d).
    #[must_use]
    pub fn word(&self) -> Option<&str> {
        match self {
            ChoiceValue::Color(word)
            | ChoiceValue::CreatureType(word)
            | ChoiceValue::CardType(word)
            | ChoiceValue::CardName(word)
            | ChoiceValue::Anchor(word) => Some(word),
            ChoiceValue::Player(_)
            | ChoiceValue::Number(_)
            | ChoiceValue::Mode(_)
            | ChoiceValue::Object(_) => None,
        }
    }

    /// What "of the chosen type" asks of an object, for a chosen creature, land or card type
    /// (CR 607.2d).
    #[must_use]
    pub fn of_chosen_type(&self) -> Option<fineprint_dsl::expr::PredicateAST> {
        use fineprint_dsl::expr::{PredicateAST, WordRef};
        match self {
            ChoiceValue::CreatureType(name) => Some(PredicateAST::HasSubtype {
                value: WordRef::Name(name.clone()),
            }),
            ChoiceValue::CardType(name) => Some(PredicateAST::HasCardType {
                value: WordRef::Name(name.clone()),
            }),
            _ => None,
        }
    }
}

impl CanonicalEncode for ChoiceValue {
    /// A variant tag (`Color` 0, `CreatureType` 1, `CardName` 2, `Player` 3, `Number` 4,
    /// `Mode` 5, `Anchor` 6, `CardType` 7, `Object` 8) then the payload (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            ChoiceValue::Color(s) => {
                put_variant(out, 0);
                s.encode_canonical(out);
            }
            ChoiceValue::CreatureType(s) => {
                put_variant(out, 1);
                s.encode_canonical(out);
            }
            ChoiceValue::CardName(s) => {
                put_variant(out, 2);
                s.encode_canonical(out);
            }
            ChoiceValue::Player(p) => {
                put_variant(out, 3);
                p.encode_canonical(out);
            }
            ChoiceValue::Number(n) => {
                put_variant(out, 4);
                n.encode_canonical(out);
            }
            ChoiceValue::Mode(m) => {
                put_variant(out, 5);
                m.encode_canonical(out);
            }
            ChoiceValue::Anchor(s) => {
                put_variant(out, 6);
                s.encode_canonical(out);
            }
            ChoiceValue::CardType(s) => {
                put_variant(out, 7);
                s.encode_canonical(out);
            }
            ChoiceValue::Object(id) => {
                put_variant(out, 8);
                id.encode_canonical(out);
            }
        }
    }
}

/// What a permanent can see about the spell it was (REQ-CORE-007, CR 400.7d): costs paid,
/// mana spent, additional costs, the value of X and the face it was cast with. Keys are
/// generic rules identifiers, never card names (REQ-DSL-013).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpellHistory {
    /// Identifiers of the costs paid, in payment order (CR 400.7d).
    pub costs_paid: Vec<String>,
    /// Mana spent: (color, source type) to amount (CR 400.7d).
    pub mana_spent: BTreeMap<(String, String), i64>,
    /// Whether the intent to pay each additional cost was declared, for example `"kicker"`
    /// (CR 607.2i).
    pub additional_costs: BTreeMap<String, bool>,
    /// The value chosen for X or another variable additional cost as it was cast (CR 607.2j).
    pub x_value: Option<i64>,
    /// The face or alternative characteristics it was cast with.
    pub cast_face: Option<String>,
    /// The cards exiled to pay its cost, by durable reference (CR 607.2q).
    pub exiled_to_pay: Vec<DurableRef>,
}

impl SpellHistory {
    /// The mana from sources of one quality that was spent (CR 106.3, 400.7d).
    #[must_use]
    pub fn mana_from(&self, source: &str) -> i64 {
        if source == "snow" {
            return self
                .mana_spent
                .iter()
                .filter(|((_, kind), _)| kind == source)
                .map(|(_, n)| n)
                .sum();
        }
        let key = format!("manaFrom.{source}");
        i64::try_from(self.costs_paid.iter().filter(|k| **k == key).count()).unwrap_or(i64::MAX)
    }
}

crate::rename::rename_ids!(SpellHistory { exiled_to_pay } keep { costs_paid, mana_spent, additional_costs, x_value, cast_face });

impl CanonicalEncode for SpellHistory {
    /// Each field in declaration order (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.costs_paid.encode_canonical(out);
        self.mana_spent.encode_canonical(out);
        self.additional_costs.encode_canonical(out);
        self.x_value.encode_canonical(out);
        self.cast_face.encode_canonical(out);
        self.exiled_to_pay.encode_canonical(out);
    }
}

/// The keys of the words that a permanent keeps from a choice (CR 607.2d, CR 614.12c). A text token
/// with one of these names reads the choice.
pub(crate) const CHOSEN_WORDS: [&str; 8] = [
    "chosenColor",
    "chosenColor2",
    "chosenName",
    "chosenName2",
    "chosenName3",
    "chosenType",
    "chosenType2",
    "chosenWord",
];

/// What stands before the word in the key of a number that is 1 if a player chose that word for the
/// source: `<store>.chose.<word>.player.<id>`.
pub(crate) const CHOSE: &str = ".chose.";

/// Whether `key` asks for the word that the controller of the affected object chose for the source
/// (CR 607.2d): `<store>.chose.<word>.$affected`.
pub(crate) fn asks_choice_of_affected(key: &str) -> bool {
    key.contains(CHOSE) && key.ends_with(".$affected")
}

/// The keys under which the creature types noted for a permanent are kept, each with its name.
pub(crate) const NOTED_TYPE: &str = "noted.type.";

/// Whether `key` names a player that was chosen for the source (CR 607.2d).
pub(crate) fn chosen_player_key(key: &str) -> bool {
    matches!(key, "chosenPlayer" | "chosenPlayer2")
}

/// The Memory of one object (REQ-CORE-007): choices made for it, choices that persist across
/// zone changes (CR 607.2p), the spell history it can see (CR 400.7d), its Linked Store
/// (CR 607) and the sources of cross-object links (CR 607.1d).
///
/// A key holds one choice: setting a choice, ordinary or persistent, replaces any earlier
/// choice under that key ("the last chosen [value]", CR 607.2d).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    choices: BTreeMap<String, ChoiceValue>,
    persistent_choices: BTreeMap<String, ChoiceValue>,
    spell_history: Option<SpellHistory>,
    linked: LinkedStore,
    link_sources: BTreeMap<LinkId, DurableRef>,
    /// Who knows each ordinary choice that was made in secret. A choice without an entry here is
    /// public.
    private: BTreeMap<String, BTreeSet<PlayerId>>,
    /// The spell history is that of the spell this object is a copy of (CR 707.10).
    copied: bool,
}

crate::rename::rename_ids!(Memory { choices, persistent_choices, spell_history, linked, link_sources } keep { private, copied });

impl Memory {
    /// An empty Memory: no choice, no spell history, no link (CR 400.7).
    #[must_use]
    pub fn new() -> Memory {
        Memory::default()
    }

    /// Records an ordinary choice under `key`; it is lost when the object changes zones
    /// (CR 400.7, CR 607.2d).
    pub fn set_choice(&mut self, key: &str, value: ChoiceValue) {
        self.persistent_choices.remove(key);
        self.private.remove(key);
        self.choices.insert(key.to_owned(), value);
    }

    /// Records an ordinary choice under `key` that was made in secret: only `known_to` know it
    /// (REQ-CORE-004). A later [`Memory::set_choice`] under the key is public again.
    pub fn set_private_choice(
        &mut self,
        key: &str,
        value: ChoiceValue,
        known_to: BTreeSet<PlayerId>,
    ) {
        self.set_choice(key, value);
        self.private.insert(key.to_owned(), known_to);
    }

    /// The keys of the choices made in secret, ascending, with the players who know each
    /// (REQ-CORE-004).
    pub fn private_choices(&self) -> impl Iterator<Item = (&str, &BTreeSet<PlayerId>)> {
        self.private.iter().map(|(k, p)| (k.as_str(), p))
    }

    /// Whether the choice under `key` is public or known to one of `players` (REQ-CORE-004).
    #[must_use]
    pub fn knows_choice(&self, key: &str, players: &BTreeSet<PlayerId>) -> bool {
        self.private
            .get(key)
            .is_none_or(|known_to| !known_to.is_disjoint(players))
    }

    /// Replaces the value of a choice made in secret, if there is one under `key`
    /// (REQ-API-004). Whether it did.
    pub(crate) fn resample_private(&mut self, key: &str, value: &ChoiceValue) -> bool {
        let known = self.private.contains_key(key);
        if known {
            self.choices.insert(key.to_owned(), value.clone());
        }
        known
    }

    /// Makes a choice public that was made in secret. Whether there is a choice under `key`.
    pub(crate) fn reveal_choice(&mut self, key: &str) -> bool {
        self.private.remove(key);
        self.choice(key).is_some()
    }

    /// Records a choice under `key` that survives zone changes: the choice for a
    /// characteristic-defining ability made before the game begins (CR 607.2p).
    pub fn set_persistent_choice(&mut self, key: &str, value: ChoiceValue) {
        self.choices.remove(key);
        self.private.remove(key);
        self.persistent_choices.insert(key.to_owned(), value);
    }

    /// The choice under `key`, persistent or ordinary; `None` means undefined (CR 607.5a).
    #[must_use]
    pub fn choice(&self, key: &str) -> Option<&ChoiceValue> {
        self.persistent_choices
            .get(key)
            .or_else(|| self.choices.get(key))
    }

    /// All ordinary and persistent choices in ascending key order, borrowing the values.
    /// This is omniscient information: only expose it for an identifiable object, and only a
    /// choice that [`Memory::knows_choice`] allows.
    pub fn choices(&self) -> impl Iterator<Item = (&str, &ChoiceValue)> {
        // The setters keep the two maps disjoint. Merge their ordered iterators without
        // allocating temporary storage or visiting spell histories and durable references.
        let mut ordinary = self.choices.iter().peekable();
        let mut persistent = self.persistent_choices.iter().peekable();
        std::iter::from_fn(move || {
            let (key, value) = match (ordinary.peek(), persistent.peek()) {
                (Some((a, _)), Some((b, _))) if a < b => ordinary.next(),
                (_, Some(_)) => persistent.next(),
                _ => ordinary.next(),
            }?;
            Some((key.as_str(), value))
        })
    }

    /// Sets the spell history the permanent can see (CR 400.7d).
    pub fn set_spell_history(&mut self, h: SpellHistory) {
        self.spell_history = Some(h);
        self.copied = false;
    }

    /// Records that this Memory was copied with a spell: the copy has the decisions and costs of
    /// the original, but it was not cast (CR 707.10).
    pub(crate) fn set_copied(&mut self) {
        self.copied = self.spell_history.is_some();
    }

    /// Whether the object, or the spell it was, was cast (CR 601.2i, 707.10).
    #[must_use]
    pub(crate) fn was_cast(&self) -> bool {
        self.spell_history.is_some() && !self.copied
    }

    /// The spell history, if the object has one (CR 400.7d).
    #[must_use]
    pub fn spell_history(&self) -> Option<&SpellHistory> {
        self.spell_history.as_ref()
    }

    /// The object's Linked Store (CR 607).
    #[must_use]
    pub fn linked(&self) -> &LinkedStore {
        &self.linked
    }

    /// The object's Linked Store, for writing (CR 607).
    pub fn linked_mut(&mut self) -> &mut LinkedStore {
        &mut self.linked
    }

    /// The object whose ability created or put this object onto the battlefield under `link`,
    /// for a link across two objects (CR 607.1d); `None` if there is none.
    #[must_use]
    pub fn link_source(&self, link: LinkId) -> Option<DurableRef> {
        self.link_sources.get(&link).copied()
    }

    /// Records that `link` on this object comes from `source` (CR 607.1d). Usually called
    /// through [`MemoryTable::link_created`].
    pub fn set_link_source(&mut self, link: LinkId, source: DurableRef) {
        self.link_sources.insert(link, source);
    }

    /// Whether the Memory holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.choices.is_empty()
            && self.persistent_choices.is_empty()
            && self.spell_history.is_none()
            && self.linked.is_empty()
            && self.link_sources.is_empty()
    }
}

impl CanonicalEncode for Memory {
    /// The ordinary choices, the persistent choices (each a count and ascending key/value
    /// pairs), the spell history (`Option`), the Linked Store and the link sources (a count
    /// and ascending link/reference pairs), then who knows the choices made in secret, if there
    /// are any or the spell history is a copied one, and then that it is (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.choices.encode_canonical(out);
        self.persistent_choices.encode_canonical(out);
        self.spell_history.encode_canonical(out);
        self.linked.encode_canonical(out);
        self.link_sources.encode_canonical(out);
        if !self.private.is_empty() || self.copied {
            self.private.encode_canonical(out);
        }
        if self.copied {
            self.copied.encode_canonical(out);
        }
    }
}

/// The Memory of every object that has one, keyed by object id (REQ-CORE-007).
///
/// Cloning is a cheap snapshot (`Arc` + `Arc::make_mut`); mutating a clone never changes the
/// original.
///
/// **Omniscient state.** Memory can hold hidden information (for example a choice made face
/// down, or the memory of an object in a hand); the table stays behind the redacted per-player
/// view (REQ-CORE-004).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryTable {
    memories: Arc<BTreeMap<ObjectId, Memory>>,
}

crate::rename::rename_ids!(MemoryTable { memories } keep {});

impl MemoryTable {
    /// An empty table.
    #[must_use]
    pub fn new() -> MemoryTable {
        MemoryTable::default()
    }

    /// The Memory of `id`, if it has one.
    #[must_use]
    pub fn get(&self, id: ObjectId) -> Option<&Memory> {
        self.memories.get(&id)
    }

    /// The Memory of `id` for writing, created empty if it has none (REQ-CORE-007).
    pub fn get_mut_or_default(&mut self, id: ObjectId) -> &mut Memory {
        Arc::make_mut(&mut self.memories).entry(id).or_default()
    }

    /// Drop a transient digital choice without retaining an empty entry.
    pub(crate) fn clear_transient_choice(&mut self, id: ObjectId, key: &str) {
        let table = Arc::make_mut(&mut self.memories);
        if let Some(memory) = table.get_mut(&id) {
            memory.choices.remove(key);
            memory.private.remove(key);
            if memory.is_empty() {
                table.remove(&id);
            }
        }
    }

    /// The number of objects with a Memory.
    #[must_use]
    pub fn len(&self) -> usize {
        self.memories.len()
    }

    /// Whether no object has a Memory.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.memories.is_empty()
    }

    /// The ids of the objects with a Memory, ascending.
    #[must_use]
    pub fn ids(&self) -> Vec<ObjectId> {
        self.memories.keys().copied().collect()
    }

    /// Links two objects (CR 607.1d): stores on `source`, under `link`, an object entry naming
    /// `created`, and records on `created` that `link` comes from `source`. Both references are
    /// made with [`DurableRef::new`].
    ///
    /// # Errors
    /// [`MemoryError::UnknownObject`] if `source` or `created` is not in a zone; the table is
    /// then unchanged.
    pub fn link_created(
        &mut self,
        zones: &Zones,
        source: ObjectId,
        created: ObjectId,
        link: LinkId,
    ) -> Result<(), MemoryError> {
        let source_ref = DurableRef::new(zones, source)?;
        let created_ref = DurableRef::new(zones, created)?;
        // CR 607.1d: the link lives on the source; the created object knows where it comes from.
        self.get_mut_or_default(source)
            .linked_mut()
            .push(link, LinkEntry::Object(created_ref));
        self.get_mut_or_default(created)
            .set_link_source(link, source_ref);
        Ok(())
    }

    /// Applies CR 400.7 to the table after [`Zones::move_object`] returned `moved`
    /// (REQ-CORE-007).
    ///
    /// - A same-zone reposition (`moved.old == moved.new`) is not a zone change: nothing
    ///   changes.
    /// - Otherwise the old object's Memory is removed (CR 400.7: the new object has no memory
    ///   of its previous existence) and, if there was one, the new object gets a fresh Memory
    ///   holding only: the persistent choices, always (CR 607.2p); and, only for a move from the
    ///   stack to the battlefield, the spell history (CR 400.7d), including the cards exiled to
    ///   pay its cost (CR 607.2q). Ordinary choices, the Linked Store and link sources never
    ///   carry over.
    ///
    /// Returns `true` iff the move was a real zone change (`moved.old != moved.new`) and the old
    /// object had a Memory; a same-zone reposition returns `false`.
    pub fn apply_zone_change(&mut self, moved: &Moved) -> bool {
        if moved.old == moved.new {
            // CR 400.7: not a move from one zone to another.
            return false;
        }
        if !self.memories.contains_key(&moved.old) {
            return false;
        }
        let memories = Arc::make_mut(&mut self.memories);
        let Some(old) = memories.remove(&moved.old) else {
            return false;
        };
        let mut fresh = Memory {
            // CR 607.2p: the choice for a characteristic-defining ability keeps applying.
            persistent_choices: old.persistent_choices,
            ..Memory::default()
        };
        // CR 400.7d: the permanent can see the spell it was; CR 607.2q: including the cards
        // exiled to pay its cost.
        if moved.from.kind() == ZoneKind::Stack && moved.to.kind() == ZoneKind::Battlefield {
            // CR 702.174a–b. The enter trigger uses the recipient
            // chosen during payment. This choice belongs only to this
            // incarnation, not a fresh permanent after a later move.
            if let Some(ChoiceValue::Player(player)) = old.choices.get("gift")
                && old
                    .spell_history
                    .as_ref()
                    .is_some_and(|h| crate::keywords::was_cast_with(h, "gift"))
            {
                fresh.set_choice("gift", ChoiceValue::Player(*player));
            }
            // CR 400.7d. What the spell fixed as it was cast.
            for (key, value) in &old.choices {
                // A creature type chosen as the spell was cast is chosen for the permanent too.
                if key.starts_with(CAST_FACT) || key == "chosenType" {
                    fresh.set_choice(key, value.clone());
                }
            }
            fresh.spell_history = old.spell_history;
            fresh.copied = old.copied;
        }
        memories.insert(moved.new, fresh);
        true
    }
}

impl CanonicalEncode for MemoryTable {
    /// The number of entries, then each object id ascending with its Memory (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.memories.encode_canonical(out);
    }
}
