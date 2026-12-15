// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 702.96c, 613.1c. Overload changes the text and removes the corresponding target slots.
use fineprint_dsl::ability::TargetSlotAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::text::{TextToken, TextTokenStream};
use serde_json::Value;

pub(crate) fn text(stream: &TextTokenStream) -> TextTokenStream {
    let mut tokens = stream.tokens().to_vec();
    for t in &mut tokens {
        if let TextToken::Literal { text, .. } = t {
            *text = text
                .split_inclusive(|c: char| !c.is_alphabetic())
                .map(|part| {
                    let word = part.trim_end_matches(|c: char| !c.is_alphabetic());
                    match word {
                        "target" => part.replacen("target", "each", 1),
                        "Target" => part.replacen("Target", "Each", 1),
                        _ => part.to_owned(),
                    }
                })
                .collect::<String>();
        }
    }
    TextTokenStream::new(tokens).unwrap_or_else(|_| stream.clone())
}

pub(crate) fn instructions(
    effects: &[Instruction],
    slots: &[TargetSlotAST],
) -> Result<Vec<Instruction>, String> {
    fn replace(value: &mut Value, slots: &[TargetSlotAST]) -> Result<(), String> {
        match value {
            Value::Array(a) => {
                for item in a {
                    replace(item, slots)?
                }
            }
            Value::Object(o) if o.get("ref").and_then(Value::as_str) == Some("TARGET") => {
                let slot = slots
                    .iter()
                    .find(|s| Some(u64::from(s.slot)) == o.get("slot").and_then(Value::as_u64))
                    .ok_or("target without selector")?;
                *value = serde_json::to_value(&slot.selector).map_err(|e| e.to_string())?;
            }
            Value::Object(o) => {
                for item in o.values_mut() {
                    replace(item, slots)?
                }
            }
            _ => (),
        }
        Ok(())
    }
    let mut value = serde_json::to_value(effects).map_err(|e| e.to_string())?;
    replace(&mut value, slots)?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}
