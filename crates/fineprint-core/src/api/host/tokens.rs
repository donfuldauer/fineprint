// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve token references against the session catalog. The shared effect
//! executor assigns fresh objects and submits creation and modifier batches.
use super::*;
use crate::effects::{TokenFaceSpec, TokenHost, TokenSpec};
use crate::layers::CopyException;
use fineprint_dsl::ability::{AbilityAST, AbilityBase, KeywordInstanceAST};
use fineprint_dsl::card::{ColorBitmask, LayoutBehavior};
use fineprint_dsl::effect::{Instruction, TokenSource};
use fineprint_dsl::expr::ValueExpressionAST;

impl World {
    /// Include only reachable definitions in the origin, including tokens
    /// created by other tokens. This also bounds cyclic references.
    pub(in crate::api) fn include_tokens(
        cards: &mut BTreeMap<String, CardDefinitionDSL>,
        catalog: &BTreeMap<String, CardDefinitionDSL>,
    ) {
        let mut todo = cards.keys().cloned().collect::<Vec<_>>();
        while let Some(key) = todo.pop() {
            let Some(d) = catalog.get(&key) else {
                continue;
            };
            let mut add = |id: &str| {
                if !cards.contains_key(id)
                    && let Some(token) = catalog.get(id)
                    && token.layout == LayoutBehavior::Token
                {
                    cards.insert(id.into(), token.clone());
                    todo.push(id.into());
                }
            };
            for id in d.related_tokens.iter().flatten() {
                add(id);
            }
            for a in d.faces.iter().flat_map(|f| &f.abilities) {
                let (effect, modes) = match a {
                    AbilityAST::Triggered(a) => (&a.effect, &a.modes),
                    AbilityAST::Activated(a) => (&a.effect, &a.modes),
                    AbilityAST::Spell(a) => (&a.effect, &a.modes),
                    _ => continue,
                };
                for i in effect.iter().chain(
                    modes
                        .iter()
                        .flat_map(|set| set.modes.iter().flat_map(|m| &m.effect)),
                ) {
                    if let Instruction::CreateToken {
                        token: TokenSource::Def(id),
                        ..
                    } = i
                    {
                        add(id);
                    }
                }
            }
        }
    }
}

fn inline(f: &TokenFaceSpec) -> Result<CardDefinitionDSL, ChoiceError> {
    let error = |e: String| ChoiceError::Procedure(format!("invalid token: {e}"));
    let colors = f.colors.iter().fold(0, |mask, color| {
        mask | match color.as_str() {
            "white" => 1,
            "blue" => 2,
            "black" => 4,
            "red" => 8,
            "green" => 16,
            _ => 0,
        }
    });
    let colors = ColorBitmask::new(colors).ok_or_else(|| error("color".into()))?;
    let abilities = f
        .abilities
        .iter()
        .enumerate()
        .map(|(i, s)| {
            AbilityAST::Keyword(KeywordInstanceAST::new(
                AbilityBase::new(format!("keyword{i}")),
                s.to_ascii_uppercase().replace(' ', "_"),
            ))
        })
        .collect::<Vec<_>>();
    let mut def:CardDefinitionDSL=serde_json::from_value(serde_json::json!({
        "cardDefId":"inline","definitionHash":"","dslVersion":fineprint_dsl::card::DSL_VERSION,
        "source":{"oracleTextHash":"0".repeat(64),"origin":"PARSER","rulesBaseline":crate::format::RULES_BASELINE},
        "supportStatus":"AUTO_PARSED","layout":"TOKEN","colorIdentity":colors,"digitalOnly":false,"legalities":{},
        "faces":[{"faceKind":"MAIN","name":f.name,"colorIndicator":colors,"cardTypes":f.card_types,
            "supertypes":f.supertypes,"subtypes":f.subtypes,"text":[],"abilities":abilities}]
    })).map_err(|e|error(e.to_string()))?;
    def.faces[0].power = f.power.map(ValueExpressionAST::Literal);
    def.faces[0].toughness = f.toughness.map(ValueExpressionAST::Literal);
    def.card_def_id = format!(
        "inline.{}",
        def.compute_hash().map_err(|e| error(e.to_string()))?
    );
    def.seal().map_err(|e| error(e.to_string()))
}

impl TokenHost for World {
    fn vocabulary(&self) -> &RulesVocabulary {
        self.vocabulary
    }
    fn object_counters(&self, id: ObjectId) -> BTreeMap<String, i64> {
        self.events.markers().counters(id)
    }
    fn player_counters(&self, p: PlayerId) -> BTreeMap<String, i64> {
        self.game
            .player(p)
            .map(|s| s.counters().clone())
            .unwrap_or_default()
    }
    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        let d = self.catalog.get(id)?;
        if d.layout != LayoutBehavior::Token {
            return None;
        }
        let f = d.faces.first()?;
        let number = |v: &Option<ValueExpressionAST>| match v {
            Some(ValueExpressionAST::Literal(n)) => Some(*n),
            _ => None,
        };
        Some(TokenSpec {
            front: TokenFaceSpec {
                name: f.name.clone(),
                colors: vec![],
                card_types: f.card_types.clone(),
                supertypes: f.supertypes.clone(),
                subtypes: f.subtypes.clone(),
                power: number(&f.power),
                toughness: number(&f.toughness),
                abilities: vec![],
            },
            back: None,
        })
    }
    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        // Keep the full typed definition including triggered abilities and
        // provenance when a named template was requested.
        let def = match &self.play.hooks.token_id {
            Some(id) => self
                .catalog
                .get(id)
                .cloned()
                .ok_or_else(|| ChoiceError::Procedure("unknown token".into()))?,
            None => inline(&spec.front)?,
        };
        let card = self
            .game
            .issue_card_id()
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        Arc::make_mut(&mut self.defs).insert(card, def);
        Ok(card)
    }
    fn copy_token_card(
        &mut self,
        _: ObjectId,
        _: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        Err(ChoiceError::Procedure("copy token unavailable".into()))
    }
    fn grant_subtype(&mut self, _: ObjectId, _: &str) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "token subtype grant unavailable".into(),
        ))
    }
}
