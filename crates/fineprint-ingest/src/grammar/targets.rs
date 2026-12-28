// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The selection and target-slot semantics shared by all productions.
use super::semantic::{Targets, quantity};
use serde_json::{Value, json};

fn card_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE", "value":{"name":name}})
}

pub(super) fn permanent(text: &str) -> Option<Value> {
    Some(match text.trim_end_matches('s') {
        "creature" => json!({"pred":"IS_CREATURE"}),
        "permanent" => json!({"pred":"IS_PERMANENT"}),
        "land" => card_type("Land"),
        "artifact" => card_type("Artifact"),
        "enchantment" => card_type("Enchantment"),
        "luminary" => card_type("Luminary"),
        "battle" => card_type("Battle"),
        _ => return None,
    })
}

pub(super) fn exclude_source() -> Value {
    json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}})
}

pub(super) fn controlled(by: &str) -> Value {
    json!({"pred":"CONTROLLED_BY","player":{"ref":by}})
}

pub(super) fn filter(text: &str, another: bool) -> Option<Value> {
    let (text, quality) = if let Some((t, word)) = text.split_once(" with ") {
        (t, Some((word, false)))
    } else if let Some((t, word)) = text.split_once(" without ") {
        (t, Some((word, true)))
    } else {
        (text, None)
    };
    let (text, controller) = if let Some(t) = text.strip_suffix(" you control") {
        (t, Some("CONTROLLER"))
    } else if let Some(t) = text
        .strip_suffix(" an opponent controls")
        .or_else(|| text.strip_suffix(" your opponents control"))
    {
        (t, Some("EACH_OPPONENT"))
    } else {
        (text, None)
    };
    let (qualifier, predicate) = if let Some((left, right)) = text.split_once(" or ") {
        (
            "",
            json!({"op":"OR","conditions":[permanent(left)?,permanent(right)?]}),
        )
    } else {
        let (qualifier, kind) = text.split_once(' ').unwrap_or(("", text));
        (qualifier, permanent(kind)?)
    };
    let mut conditions = vec![predicate];
    if let Some((word, negate)) = quality {
        let predicate =
            json!({"pred":"HAS_KEYWORD","keyword":word.replace(' ', "_").to_ascii_uppercase()});
        conditions.push(if negate {
            json!({"op":"NOT","condition":predicate})
        } else {
            predicate
        });
    }
    if !qualifier.is_empty() {
        conditions.push(match qualifier {
            "nonland" | "noncreature" => {
                json!({"op":"NOT","condition":permanent(&qualifier[3..])?})
            }
            "artifact" => card_type("Artifact"),
            "attacking" | "blocking" | "tapped" | "untapped" => {
                json!({"pred":qualifier.to_ascii_uppercase()})
            }
            _ => return None,
        });
    }
    if let Some(by) = controller {
        conditions.push(controlled(by));
    }
    if another {
        conditions.push(exclude_source());
    }
    let mut selector = if conditions.len() == 1 {
        conditions.pop()?
    } else {
        json!({"op":"AND","conditions":conditions})
    };
    selector["zones"] = json!(["BATTLEFIELD"]);
    Some(selector)
}

// Card types on the stack and in a graveyard don't denote battlefield permanents.
fn typed_card(text: &str) -> Option<Value> {
    Some(match text {
        "" => json!({"pred":"IS_CARD_OR_TOKEN"}),
        "instant" => card_type("Instant"),
        "sorcery" => card_type("Sorcery"),
        word => permanent(word)?,
    })
}

pub(super) fn spell_filter(text: &str) -> Option<Value> {
    let mut selector = if let Some((left, right)) = text.split_once(" or ") {
        json!({"op":"OR","conditions":[typed_card(left)?,typed_card(right)?]})
    } else if let Some(kind) = text.strip_prefix("non") {
        json!({"op":"NOT","condition":typed_card(kind)?})
    } else {
        typed_card(text)?
    };
    selector["zones"] = json!(["STACK"]);
    Some(selector)
}

impl Targets {
    // CR 115.2, 115.4, 109.2. A player is not in a zone. Restrict just the
    // object arm of the mixed selector to permanents.
    pub(super) fn reference(&mut self, target: &str) -> Option<Value> {
        let (mut min, mut max) = (1, 1);
        let selector = match target {
            "~" => return Some(json!({"ref":"SELF"})),
            "target player" => json!({"pred":"IS_PLAYER"}),
            "target opponent" => json!({"op":"AND","conditions":[
                {"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}
            ]}),
            "creatures" | "creatures you control" | "creatures your opponents control" => {
                return filter(target, false);
            }
            group if group.starts_with("other creatures") => {
                return filter(group.strip_prefix("other ")?, true);
            }
            "each player" => return Some(json!({"players":"ALL_PLAYERS"})),
            "each opponent" => return Some(json!({"ref":"EACH_OPPONENT"})),
            "any target" => json!({"op":"OR", "conditions":[
                {"pred":"IS_PLAYER"}, {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
                {"op":"OR","conditions":[{"pred":"IS_CREATURE"}, card_type("Luminary"), card_type("Battle")]}]}
            ]}),
            _ => {
                if let Some(group) = target
                    .strip_prefix("all ")
                    .or_else(|| target.strip_prefix("each "))
                {
                    return filter(group, false);
                }
                let (another, rest) = if let Some(rest) = target.strip_prefix("up to ") {
                    let (number, rest) = rest.split_once(' ')?;
                    min = 0;
                    max = quantity(number)?;
                    if max == 0 {
                        return None;
                    }
                    (false, rest)
                } else if let Some(rest) = target.strip_prefix("another ") {
                    (true, rest)
                } else {
                    (false, target)
                };
                let kind = rest.strip_prefix("target ")?;
                if let Some(spell) = kind.strip_suffix("spell") {
                    spell_filter(spell.trim_end())?
                } else if let Some(card) = kind.strip_suffix("card") {
                    json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
                        {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},typed_card(card.trim_end())?
                    ]})
                } else {
                    filter(kind, another)?
                }
            }
        };
        let slot = self.0.len();
        self.0
            .push(json!({"slot":slot,"selector":selector,"min":min,"max":max}));
        Some(json!({"ref":"TARGET","slot":slot}))
    }
}
