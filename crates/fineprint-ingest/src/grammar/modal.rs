// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Group modal text and preserve additional costs alongside the typed mode AST.
use super::{
    activated,
    semantic::{Core, Rule, Targets},
    trigger,
};
use crate::tokenize::{AbilityKind, TokenizedAbility, TokenizedFace, render_tokens};
use fineprint_dsl::{
    ability::{AbilityAST, CostAST},
    vocab::RulesVocabulary,
};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};
use std::collections::BTreeMap;

// The tokenizer groups choose headers. Spree has no "choose" word after
// reminder removal, so join its following bullet lines before keyword binding.
pub(super) fn group_spree(face: &mut TokenizedFace) {
    let mut lines = std::mem::take(&mut face.abilities).into_iter().peekable();
    while let Some(mut header) = lines.next() {
        if header.body.text.eq_ignore_ascii_case("spree")
            && matches!(header.kind, AbilityKind::Plain)
        {
            let mut modes = vec![];
            while lines.peek().is_some_and(|next| {
                next.section == header.section
                    && next.body.text.starts_with('•')
                    && matches!(next.kind, AbilityKind::Plain)
            }) {
                let Some(next) = lines.next() else { break };
                header.original.push('\n');
                header.original.push_str(&next.original);
                modes.push(next.body);
            }
            header.kind = AbilityKind::Modal { modes };
        }
        face.abilities.push(header);
    }
}

pub(super) fn duration(pair: Pair<'_, Rule>) -> Option<Value> {
    Some(match pair.as_str() {
        "until end of turn" => json!({"kind":"UNTIL_END_OF_TURN"}),
        "until your next turn" => json!({"kind":"UNTIL_YOUR_NEXT_TURN"}),
        "until end of combat" => json!({"kind":"UNTIL_END_OF_COMBAT"}),
        _ => {
            json!({"kind":"FOR_AS_LONG_AS","predicate":trigger::condition(pair.into_inner().next()?)?})
        }
    })
}

pub(super) fn compile(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    mut span: (u32, u32),
    costs: &mut BTreeMap<String, CostAST>,
) -> Option<Vec<AbilityAST>> {
    let AbilityKind::Modal { modes } = &line.kind else {
        return None;
    };
    let header = line.body.text.to_ascii_lowercase();
    let spree = header == "spree";
    let (min, max) = if spree {
        (1, modes.len())
    } else {
        Core::parse(Rule::mode_header, &header).ok()?;
        match header.as_str() {
            "choose one or both —" if modes.len() == 2 => (1, 2),
            "choose one —" => (1, 1),
            "choose two —" => (2, 2),
            "choose three —" => (3, 3),
            _ => return None,
        }
    };
    if modes.len() < 2 || modes.len() < max {
        return None;
    }
    let mut compiled = Vec::with_capacity(modes.len());
    let mut targets = Targets::default();
    let mut mode_costs = BTreeMap::new();
    for (i, mode) in modes.iter().enumerate() {
        let text = render_tokens(&mode.tokens, "~").to_ascii_lowercase();
        let mut parts = Core::parse(Rule::mode_body, &text)
            .ok()?
            .next()?
            .into_inner();
        let mode_id = format!("{id}.m{i}");
        let mut body = parts.next()?;
        if spree {
            if body.as_rule() != Rule::cost_prefix {
                return None;
            }
            let cost = activated::cost(body.into_inner().next()?)?;
            mode_costs.insert(mode_id.clone(), serde_json::from_value(cost).ok()?);
            body = parts.next()?;
        }
        if body.as_rule() != Rule::instructions {
            return None;
        }
        let start = targets.0.len();
        let effect = targets.sequence(vocab, body)?;
        let mut node = json!({"id":mode_id,"effect":effect});
        if start < targets.0.len() {
            node["targets"] = json!(targets.0[start..]);
        }
        compiled.push(node);
        span.1 = span.1.checked_add(u32::try_from(mode.tokens.len()).ok()?)?;
    }
    let mut nodes = vec![];
    if spree {
        nodes.push(
            serde_json::from_value(json!({"abilityId":format!("{id}.spree"),
            "textSpan":span,"kind":"KEYWORD","keyword":"SPREE"}))
            .ok()?,
        );
    }
    nodes.push(
        serde_json::from_value(json!({"abilityId":id,"kind":"SPELL","textSpan":span,
        "modes":{"min":min,"max":max,"modes":compiled},"effect":[]}))
        .ok()?,
    );
    *costs = mode_costs;
    Some(nodes)
}
