// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! JSON of the engine to values of Godot and back, without losing a digit.
//!
//! GDScript has 64-bit signed integers. A larger one, which only identifiers and seeds can reach,
//! becomes `{ "$int": "18446744073709551615" }`, and that form is understood in every request.

use crate::{
    bot::Difficulty,
    host::{MatchRequest, Preferences, Seat, list},
};
use godot::{
    builtin::{AnyArray, AnyDictionary},
    prelude::*,
};
use serde_json::{Map, Number, Value, json};

const WIDE: &str = "$int";
/// Whole numbers up to here are exact in floating point.
const EXACT: f64 = 9_007_199_254_740_992.0;
const DEPTH: u32 = 100;

pub fn to_godot(value: &Value) -> Variant {
    match value {
        Value::Null => Variant::nil(),
        Value::Bool(b) => b.to_variant(),
        Value::String(s) => s.to_variant(),
        Value::Number(n) => match (n.as_i64(), wide(n)) {
            (Some(n), _) => n.to_variant(),
            (None, Some(digits)) => to_godot(&json!({ WIDE: digits })),
            (None, None) => n.as_f64().unwrap_or_default().to_variant(),
        },
        Value::Array(items) => items
            .iter()
            .map(to_godot)
            .collect::<VarArray>()
            .to_variant(),
        Value::Object(map) => {
            let mut out = VarDictionary::new();
            for (key, value) in map {
                out.set(key.as_str(), &to_godot(value));
            }
            out.to_variant()
        }
    }
}

pub fn from_godot(value: &Variant) -> Result<Value, String> {
    read(value, 0)
}

fn read(value: &Variant, depth: u32) -> Result<Value, String> {
    if depth > DEPTH {
        return Err("This value is nested too deeply.".into());
    }
    Ok(match value.get_type() {
        VariantType::NIL => Value::Null,
        VariantType::BOOL => json!(value.to::<bool>()),
        VariantType::INT => json!(value.to::<i64>()),
        // JSON.parse_string of Godot turns every number into a float.
        VariantType::FLOAT => json!(whole(value.to::<f64>())?),
        VariantType::STRING | VariantType::STRING_NAME => json!(value.to_string()),
        VariantType::DICTIONARY => {
            let mut map = Map::new();
            for (key, value) in value.to::<AnyDictionary>().iter_shared() {
                map.insert(key.to_string(), read(&value, depth + 1)?);
            }
            narrow(map)?
        }
        VariantType::ARRAY => value
            .to::<AnyArray>()
            .iter_shared()
            .map(|v| read(&v, depth + 1))
            .collect::<Result<_, _>>()?,
        VariantType::PACKED_INT32_ARRAY => json!(value.to::<PackedInt32Array>().as_slice()),
        VariantType::PACKED_INT64_ARRAY => json!(value.to::<PackedInt64Array>().as_slice()),
        VariantType::PACKED_STRING_ARRAY => value
            .to::<PackedStringArray>()
            .as_slice()
            .iter()
            .map(|s| json!(s.to_string()))
            .collect(),
        other => return Err(format!("The engine has no use for a value of {other:?}.")),
    })
}

/// Digits of an integer that GDScript cannot hold.
fn wide(n: &Number) -> Option<String> {
    n.as_u64()
        .filter(|n| i64::try_from(*n).is_err())
        .map(|n| n.to_string())
}

fn narrow(map: Map<String, Value>) -> Result<Value, String> {
    match map.get(WIDE) {
        Some(Value::String(digits)) if map.len() == 1 => digits
            .parse::<u64>()
            .map(Value::from)
            .map_err(|_| format!("{digits} is not a 64-bit integer.")),
        _ => Ok(map.into()),
    }
}

#[allow(clippy::cast_possible_truncation)]
fn whole(n: f64) -> Result<i64, String> {
    if n.fract() == 0.0 && n.abs() <= EXACT {
        Ok(n as i64)
    } else {
        Err(format!(
            "{n} is not a whole number that can be read exactly."
        ))
    }
}

/// Seeds have 64 bits without a sign: a negative integer stands for the same bits, and decimal
/// digits in a string are fine.
fn seed(value: &Value) -> Result<u64, String> {
    value
        .as_u64()
        .or_else(|| value.as_i64().map(i64::cast_unsigned))
        .or_else(|| value.as_str()?.parse().ok())
        .ok_or_else(|| "The seed must be a 64-bit integer.".into())
}

/// `{ autoPass, autoTap, orderGraveyard, stopOwnSpell, stopEndStep }`. The first two are on unless
/// they are turned off, the others are off unless they are turned on.
pub fn preferences(value: &Value) -> Preferences {
    Preferences {
        auto_pass: value["autoPass"] != false,
        auto_tap: value["autoTap"] != false,
        order_graveyard: value["orderGraveyard"] == true,
        stop_own_spell: value["stopOwnSpell"] == true,
        stop_end_step: value["stopEndStep"] == true,
    }
}

/// `{ format, seed, decks: [deck], seats: [{ human, difficulty }], preferences }`
pub fn match_request(value: &Value) -> Result<MatchRequest, String> {
    let seat = |v: &Value| {
        let human = v["human"] == true;
        let difficulty = match v["difficulty"].as_str() {
            None => Difficulty::Adept,
            Some(name) => {
                Difficulty::parse(name).ok_or_else(|| format!("Unknown difficulty {name}"))?
            }
        };
        Ok::<_, String>(Seat { human, difficulty })
    };
    Ok(MatchRequest {
        format: value["format"]
            .as_str()
            .ok_or("The match needs a format.")?
            .to_owned(),
        seed: seed(&value["seed"])?,
        decks: list(&value["decks"]).to_vec(),
        seats: list(&value["seats"])
            .iter()
            .map(seat)
            .collect::<Result<_, _>>()?,
        // The game says -1 when chance decides.
        first: value["first"].as_u64(),
        preferences: preferences(&value["preferences"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_survive_exactly() {
        let n = |v: Value| match v {
            Value::Number(n) => wide(&n),
            _ => None,
        };
        assert_eq!(n(json!(u64::MAX)).as_deref(), Some("18446744073709551615"));
        assert_eq!(n(json!(i64::MAX)), None);
        assert_eq!(n(json!(i64::MIN)), None);
        let map = |v: Value| v.as_object().cloned().unwrap_or_default();
        assert_eq!(
            narrow(map(json!({ WIDE: "18446744073709551615" }))),
            Ok(json!(u64::MAX))
        );
        assert!(narrow(map(json!({ WIDE: "18446744073709551616" }))).is_err());
        assert!(narrow(map(json!({ "name": "x" }))).is_ok_and(|v| v["name"] == "x"));
        assert_eq!(whole(4.0), Ok(4));
        assert!(whole(4.5).is_err() && whole(1e300).is_err() && whole(f64::NAN).is_err());
    }

    #[test]
    fn seeds_use_all_64_bits() {
        assert_eq!(seed(&json!(7)), Ok(7));
        assert_eq!(seed(&json!(-1)), Ok(u64::MAX));
        assert_eq!(seed(&json!("18446744073709551615")), Ok(u64::MAX));
        assert!(seed(&json!("x")).is_err() && seed(&Value::Null).is_err());
    }

    #[test]
    fn match_requests_are_checked() {
        let value = json!({
            "format": "core-duel", "seed": 3, "decks": [{}, {}],
            "seats": [{ "human": true }, { "human": false, "difficulty": "archmage" }],
            "preferences": { "autoTap": false },
        });
        let request = match_request(&value).unwrap();
        assert!(request.seats[0].human && !request.seats[1].human);
        assert_eq!(request.seats[1].difficulty, Difficulty::Archmage);
        assert!(request.preferences.auto_pass && !request.preferences.auto_tap);
        // Settings that were saved before these existed leave them off.
        assert_eq!(preferences(&json!({})), Preferences::default());
        let all = preferences(&json!({
            "orderGraveyard": true, "stopOwnSpell": true, "stopEndStep": true,
        }));
        assert!(all.order_graveyard && all.stop_own_spell && all.stop_end_step);
        assert!(!preferences(&json!({ "stopEndStep": 1 })).stop_end_step);
        let mut wrong = value;
        wrong["seats"][1]["difficulty"] = json!("godlike");
        assert!(match_request(&wrong).is_err());
    }
}
