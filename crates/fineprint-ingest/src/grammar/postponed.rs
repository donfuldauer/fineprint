// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! CR 603.7a–e. Retain the specific players or objects identified by
//! an earlier effect, while evaluating unlocked groups at the later step.
use super::{
    semantic::{Rule, Targets},
    trigger,
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Map, Value, json};

fn capture(node: &mut Value, bindings: &mut Map<String, Value>) -> Option<()> {
    match node {
        Value::Array(xs) => {
            for item in xs {
                capture(item, bindings)?;
            }
        }
        Value::String(s) if s == "X" => return None,
        Value::Object(map) => {
            if map.contains_key("MEMORY")
                || matches!(
                    map.get("op").and_then(Value::as_str),
                    Some("CREATE_DELAYED_TRIGGER" | "REFLEXIVE_TRIGGER")
                )
            {
                return None;
            }
            // A referenced object can carry an attribute or a predicate.
            // Move just the reference into the capture, keeping the read
            // in the instruction that executes at the later step.
            let bound = match map.get("ref").and_then(Value::as_str) {
                Some("TARGET") => {
                    let slot = map.remove("slot")?;
                    (
                        format!("$laterTarget{}", slot.as_u64()?),
                        json!({"ref":"TARGET","slot":slot}),
                    )
                }
                Some("BOUND") if map.get("var").is_some_and(|v| v == "$triggerSubject") => {
                    map.remove("var");
                    (
                        "$laterObject".into(),
                        json!({"ref":"BOUND","var":"$triggerSubject"}),
                    )
                }
                Some("THAT_PLAYER") => ("$laterPlayer".into(), json!({"ref":"THAT_PLAYER"})),
                Some("DEFENDING_PLAYER") => {
                    ("$laterDefender".into(), json!({"ref":"DEFENDING_PLAYER"}))
                }
                Some("REMEMBERED") => return None,
                _ => {
                    for child in map.values_mut() {
                        capture(child, bindings)?;
                    }
                    return Some(());
                }
            };
            bindings.insert(bound.0.clone(), bound.1);
            map.insert("ref".into(), json!("BOUND"));
            map.insert("var".into(), json!(bound.0));
        }
        _ => (),
    }
    Some(())
}

impl Targets {
    pub(super) fn postponed(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let action = parts.next()?;
        let when = trigger::delay(parts.next()?.as_str())?;
        let mut effect = self.instruction(vocab, action)?;
        let mut bindings = Map::new();
        capture(&mut effect, &mut bindings)?;
        let mut result =
            json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"trigger":when,"effect":[effect]});
        if !bindings.is_empty() {
            result["captures"] = Value::Object(bindings);
        }
        Some(result)
    }
}

#[test]
fn req_ing_009_postponed_subject_and_announcement_scope() {
    use super::tests::{reject, snapshot};
    let c = snapshot("Destroy target blocking creature at end of combat.");
    assert_eq!(c["targets"][0]["max"], 1);
    let later = &c["effect"][0];
    assert_eq!(later["oneShot"], true);
    assert_eq!(later["captures"]["$laterTarget0"]["slot"], 0);
    assert_eq!(later["effect"][0]["objects"]["var"], "$laterTarget0");
    assert!(later.get("targets").is_none());
    let c = snapshot("Whenever a creature you control attacks, it phases out at end of combat.");
    assert_eq!(
        c["effect"][0]["captures"]["$laterObject"]["var"],
        "$triggerSubject"
    );
    let c = snapshot("Draw two cards. Discard two cards at the beginning of your next end step.");
    assert_eq!(c["effect"][0]["op"], "DRAW");
    assert_eq!(c["effect"][1]["trigger"]["whose"]["ref"], "CONTROLLER");
    assert_eq!(c["effect"][1]["effect"][0]["op"], "DISCARD");
    let c = snapshot("When ~ dies, destroy all permanents at the beginning of the next end step.");
    assert!(c["effect"][0].get("captures").is_none());
    assert_eq!(c["effect"][0]["effect"][0]["op"], "DESTROY");
    let c = snapshot(
        "Create a 1/1 white Bird creature token with flying at the beginning of the next upkeep.",
    );
    assert_eq!(c["effect"][0]["effect"][0]["op"], "CREATE_TOKEN");
    reject(&[
        "Tap target creature at end of a previous combat.",
        "Mill X cards at end of combat.",
    ]);
}
