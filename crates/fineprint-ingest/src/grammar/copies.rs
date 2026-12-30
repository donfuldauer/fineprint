// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies of several exiled cards that the player can cast (REQ-ING-005, REQ-CAST-003; CR 607.2a,
//! 707.12). `native.copy.cast_copy_of_card` makes all copies and then offers them together.

use super::{
    chosen::CARD_TYPES,
    compound::SHARED,
    semantic::{Rule, Targets, quantity},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// The copies of `cards` and the offer to cast them.
pub(super) fn offer(cards: &Value, pair: Pair<'_, Rule>) -> Option<Value> {
    let mut params = json!({"objects":cards,"offer":"ANY"});
    for part in pair.into_inner() {
        match part.as_rule() {
            Rule::number => params["maxManaValue"] = json!({"LITERAL":quantity(part.as_str())?}),
            Rule::copies_free => params["withoutPaying"] = json!(true),
            _ => return None,
        }
    }
    Some(
        json!({"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,
        "params":params}),
    )
}

impl Targets {
    /// A card exiled at random, and the copies of every card exiled with the source.
    pub(super) fn copied_archive(&mut self, pair: Pair<'_, Rule>) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner();
        let kind = parts.next()?;
        let mut found = super::zones::inspected_card(kind.as_str(), "")?;
        found = json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
            {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},found]});
        let one = json!({"LITERAL":1});
        let archive = json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"LINKED","linkId":SHARED});
        Some(vec![
            json!({"op":"MOVE","objects":found,"toZone":"EXILE","choice":{"kind":"OBJECTS",
                "chooser":{"ref":"CONTROLLER"},"min":one,"max":one,"random":true}}),
            offer(&archive, parts.next()?)?,
        ])
    }

    /// The source and one other object, as one group.
    pub(super) fn self_and_other(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner();
        let mut source = self.reference(parts.next()?.as_str())?;
        let mut other = self.reference(parts.next()?.as_str())?;
        let known = other["ref"] == "TARGET" || other["ref"] == "BOUND";
        (source["ref"] == "SELF" && known).then_some(())?;
        source["pred"] = json!("SAME_AS");
        other["pred"] = json!("SAME_AS");
        Some(json!({"op":"OR","conditions":[source,other]}))
    }

    /// One optional target for every card type, exiled at once.
    pub(super) fn typed_exile(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let nonland = pair.into_inner().next().is_some();
        let first = self.slots.len();
        let mut found = Vec::new();
        for kind in CARD_TYPES {
            if nonland && kind == "Land" {
                continue;
            }
            let at = self.slots.len();
            let kind = kind.to_ascii_lowercase();
            self.single(
                vocab,
                &format!("exile up to one target {kind} card from your graveyard"),
            )?;
            if self.slots.len() != at + 1 {
                return None;
            }
            if nonland {
                self.slots[at]["selector"]["conditions"]
                    .as_array_mut()?
                    .push(json!({"op":"NOT","condition":{"pred":"HAS_CARD_TYPE",
                        "value":{"name":"Land"}}}));
            }
            found.push(json!({"pred":"SAME_AS","ref":"TARGET","slot":at}));
        }
        debug_assert!(first < self.slots.len());
        Some(json!({"op":"MOVE","objects":{"op":"OR","conditions":found},"toZone":"EXILE"}))
    }
}

/// Whether the line both exiles a card and copies all that the source exiled.
pub(super) fn exiles(line: &super::ParsedAbility) -> bool {
    line.ast.iter().any(|ability| {
        serde_json::to_value(ability).is_ok_and(|node| {
            node["effect"][0]["toZone"] == "EXILE"
                && node["effect"][1]["params"]["objects"]["linkId"] == SHARED
        })
    })
}

/// CR 607.2a. The line that exiles a card and reads what it exiled so far: `line` with `link`.
pub(super) fn bind_own_exile(line: &mut super::ParsedAbility, link: &str) -> Option<()> {
    let [ability] = line.ast.as_slice() else {
        return None;
    };
    let mut node = serde_json::to_value(ability).ok()?;
    let effect = node["effect"].as_array_mut()?;
    let [_, copies] = effect.as_slice() else {
        return None;
    };
    let mut copies = copies.clone();
    let reader = &mut copies["params"]["objects"]["linkId"];
    (reader == SHARED).then_some(())?;
    *reader = json!(link);
    effect.truncate(1);
    let mut producer = line.clone();
    producer.ast = vec![serde_json::from_value(node).ok()?];
    super::zones::link_producer(&mut producer, link, true)?;
    let mut node = serde_json::to_value(&producer.ast[0]).ok()?;
    node["effect"].as_array_mut()?.push(copies);
    line.ast = vec![serde_json::from_value(node).ok()?];
    Some(())
}
