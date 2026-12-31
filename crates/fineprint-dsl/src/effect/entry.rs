// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How a card enters (REQ-DSL-010): whom it attacks and what it is face down.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use super::util::put_opt;
use crate::expr::ReferenceAST;
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, deserialize_via_from_json, str_of,
};

/// `MOVE.attacking` (CR 508.4): `true`, or a reference to the player that it attacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnterAttacking {
    /// Whether it enters attacking; its controller chooses whom.
    Any(bool),
    /// It attacks this player, or a planeswalker that the player controls.
    Player(ReferenceAST),
}

impl EnterAttacking {
    /// Whether the card enters attacking at all.
    #[must_use]
    pub fn attacks(&self) -> bool {
        *self != EnterAttacking::Any(false)
    }
}

impl FromJson for EnterAttacking {
    fn from_json(v: &Value) -> JResult<Self> {
        match v {
            Value::Bool(attacking) => Ok(EnterAttacking::Any(*attacking)),
            _ => Ok(EnterAttacking::Player(ReferenceAST::from_json(v)?)),
        }
    }
}

impl Serialize for EnterAttacking {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            EnterAttacking::Any(attacking) => s.serialize_bool(*attacking),
            EnterAttacking::Player(player) => player.serialize(s),
        }
    }
}

/// The characteristics that an effect lists for a face-down permanent (CR 708.2):
/// `{"power","toughness","cardTypes","subtypes"?}`. It has no others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceDownAs {
    /// Power.
    pub power: Option<i64>,
    /// Toughness.
    pub toughness: Option<i64>,
    /// Its card types, with Creature (JSON `cardTypes`).
    pub card_types: Vec<String>,
    /// Its subtypes.
    pub subtypes: Vec<String>,
}

impl FaceDownAs {
    /// The JSON form as a text, which a profile name can't be.
    pub(crate) fn text(&self) -> JResult<String> {
        serde_json::to_string(self).map_err(|e| e.to_string())
    }

    /// The characteristics that a profile text lists, if it isn't a name.
    #[must_use]
    pub fn of_text(profile: &str) -> Option<Self> {
        if !profile.starts_with('{') {
            return None;
        }
        serde_json::from_str(profile).ok()
    }

    /// The text by which the state of a face-down permanent keeps these characteristics.
    #[must_use]
    pub fn profile(&self) -> String {
        self.text().unwrap_or_default()
    }
}

impl FromJson for FaceDownAs {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "faceDownAs")?;
        let number = |v: &Value| {
            v.as_i64()
                .ok_or_else(|| "faceDownAs needs whole numbers".to_owned())
        };
        let words = |v: &Value| -> JResult<Vec<String>> {
            let words = v.as_array().ok_or("faceDownAs needs lists of names")?;
            let mut out = Vec::new();
            for word in words {
                let word = str_of(word, "faceDownAs name")?.to_owned();
                if word.is_empty() || out.contains(&word) {
                    return Err("faceDownAs needs distinct names".into());
                }
                out.push(word);
            }
            Ok(out)
        };
        let out = FaceDownAs {
            power: o.opt("power")?.map(number).transpose()?,
            toughness: o.opt("toughness")?.map(number).transpose()?,
            card_types: words(o.req("cardTypes")?)?,
            subtypes: o
                .opt("subtypes")?
                .map(words)
                .transpose()?
                .unwrap_or_default(),
        };
        o.finish()?;
        // CR 208.1. Only a creature has a size here.
        let creature = out.card_types.iter().any(|t| t == "Creature");
        if out.card_types.is_empty()
            || out.power.is_some() != creature
            || out.toughness.is_some() != creature
        {
            return Err("faceDownAs needs card types, and a size for a creature only".into());
        }
        Ok(out)
    }
}

impl Members for FaceDownAs {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        put_opt(m, "power", self.power.as_ref())?;
        put_opt(m, "toughness", self.toughness.as_ref())?;
        m.serialize_entry("cardTypes", &self.card_types)?;
        if !self.subtypes.is_empty() {
            m.serialize_entry("subtypes", &self.subtypes)?;
        }
        Ok(())
    }
}

impl Serialize for FaceDownAs {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// What a card is as it enters by an effect that says so (CR 614.12): its card types and subtypes,
/// and abilities that it gains, perhaps in place of all the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnterAs {
    /// All its card types (JSON `cardTypes`).
    pub card_types: Vec<String>,
    /// All its subtypes.
    pub subtypes: Vec<String>,
    /// The abilities that it gains (JSON `compiledAbilities`).
    pub abilities: Vec<crate::ability::AbilityAST>,
    /// It loses its other abilities (JSON `loseOtherAbilities`).
    pub lose_other_abilities: bool,
    /// It enters flipped (CR 710.2).
    pub flipped: bool,
    /// Counters with which it enters if it enters as a creature (JSON `countersIfCreature`).
    pub counters_if_creature: BTreeMap<String, crate::expr::ValueExpressionAST>,
}

impl FromJson for EnterAs {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "enterAs")?;
        let list = |v: &Value| -> JResult<Vec<Value>> {
            let items = v.as_array().ok_or("enterAs needs lists")?;
            Ok(items.clone())
        };
        let words = |v: &Value| -> JResult<Vec<String>> {
            let mut out = Vec::new();
            for word in list(v)? {
                let word = str_of(&word, "enterAs name")?.to_owned();
                if word.is_empty() || out.contains(&word) {
                    return Err("enterAs needs distinct names".into());
                }
                out.push(word);
            }
            Ok(out)
        };
        let out = EnterAs {
            card_types: o
                .opt("cardTypes")?
                .map(words)
                .transpose()?
                .unwrap_or_default(),
            subtypes: o
                .opt("subtypes")?
                .map(words)
                .transpose()?
                .unwrap_or_default(),
            abilities: o
                .opt("compiledAbilities")?
                .map(list)
                .transpose()?
                .unwrap_or_default()
                .iter()
                .map(crate::ability::AbilityAST::from_json)
                .collect::<JResult<_>>()?,
            lose_other_abilities: match o.opt("loseOtherAbilities")? {
                None => false,
                Some(Value::Bool(true)) => true,
                Some(_) => return Err("loseOtherAbilities is true or absent".into()),
            },
            flipped: match o.opt("flipped")? {
                None => false,
                Some(Value::Bool(true)) => true,
                Some(_) => return Err("flipped is true or absent".into()),
            },
            counters_if_creature: match o.opt("countersIfCreature")? {
                None => BTreeMap::new(),
                Some(v) => {
                    let map = v.as_object().filter(|map| !map.is_empty());
                    map.ok_or("countersIfCreature needs counter kinds")?
                        .iter()
                        .map(|(kind, n)| {
                            if kind.trim().is_empty() {
                                return Err("countersIfCreature needs counter kinds".into());
                            }
                            Ok((kind.clone(), crate::expr::ValueExpressionAST::from_json(n)?))
                        })
                        .collect::<JResult<_>>()?
                }
            },
        };
        o.finish()?;
        let retyped =
            !out.subtypes.is_empty() || !out.abilities.is_empty() || out.lose_other_abilities;
        let entry_only = out.flipped || !out.counters_if_creature.is_empty();
        if out.card_types.is_empty() && (retyped || !entry_only) {
            return Err("enterAs needs a card type".into());
        }
        Ok(out)
    }
}

impl Members for EnterAs {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        if !self.card_types.is_empty() {
            m.serialize_entry("cardTypes", &self.card_types)?;
        }
        if !self.subtypes.is_empty() {
            m.serialize_entry("subtypes", &self.subtypes)?;
        }
        if !self.abilities.is_empty() {
            m.serialize_entry("compiledAbilities", &self.abilities)?;
        }
        if self.lose_other_abilities {
            m.serialize_entry("loseOtherAbilities", &true)?;
        }
        if self.flipped {
            m.serialize_entry("flipped", &true)?;
        }
        if !self.counters_if_creature.is_empty() {
            m.serialize_entry("countersIfCreature", &self.counters_if_creature)?;
        }
        Ok(())
    }
}

impl Serialize for EnterAs {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(EnterAttacking, FaceDownAs, EnterAs);
