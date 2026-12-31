// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve token references against the session catalog. The shared effect
//! executor assigns fresh objects and submits creation and modifier batches.
use super::*;
use crate::choice::DefinitionError;
use crate::effects::{TokenEntry, TokenFaceSpec, TokenHost, TokenSpec};
use crate::layers::{
    CopiableValues, CopyException, EffectOrigin, LayerModification, copiable_values,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, KeywordInstanceAST};
use fineprint_dsl::canonical::CanonicalError;
use fineprint_dsl::card::{
    CardFaceDSL, ColorBitmask, DSL_VERSION, FaceKind, LayoutBehavior, Origin, ProvenanceDSL,
    SupportStatus,
};
use fineprint_dsl::effect::{Instruction, TokenSource};
use fineprint_dsl::expr::ValueExpressionAST;

/// The mark in the memory of an emblem that is there only until end of turn.
pub(super) const BRIEF_EMBLEM: &str = "emblem.untilEndOfTurn";
/// Where the memory of an emblem has the object whose links its abilities read too.
pub(super) const EMBLEM_MAKER: &str = "emblem.maker";

impl World {
    /// Include only reachable definitions in the origin, including tokens
    /// created by other tokens. This also bounds cyclic references.
    pub(in crate::api) fn include_tokens(
        cards: &mut BTreeMap<String, CardDefinitionDSL>,
        catalog: &BTreeMap<String, CardDefinitionDSL>,
    ) {
        // CR 201.4. The cards that a card copies by name, and those that they copy in turn.
        let named = crate::support::smoke::named_cards;
        let mut wanted: Vec<String> = cards.values().flat_map(named).collect();
        while let Some(id) = wanted.pop() {
            if let Some(card) = catalog.get(&id)
                && !cards.contains_key(&id)
            {
                wanted.extend(named(card));
                cards.insert(id, card.clone());
            }
        }
        let mut todo = cards.keys().cloned().collect::<Vec<_>>();
        while let Some(key) = todo.pop() {
            let Some(d) = catalog.get(&key) else {
                continue;
            };
            let mut add = |id: &str| {
                if !cards.contains_key(id)
                    && let Some(token) = catalog.get(id)
                    && matches!(
                        token.layout,
                        LayoutBehavior::Token | LayoutBehavior::DfcToken
                    )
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
                // Traverse each syntax node once, independent of runtime
                // repetition counts and without recursing on the Rust stack.
                let mut pending: Vec<_> = effect
                    .iter()
                    .chain(
                        modes
                            .iter()
                            .flat_map(|set| set.modes.iter().flat_map(|m| &m.effect)),
                    )
                    .collect();
                while let Some(i) = pending.pop() {
                    use Instruction::*;
                    match i {
                        CreateToken {
                            token: TokenSource::Def(id),
                            ..
                        } => add(id),
                        If {
                            then, otherwise, ..
                        } => {
                            pending.extend(then);
                            pending.extend(otherwise.iter().flatten());
                        }
                        DealDamageGroup { body }
                        | LibraryUntil { body, .. }
                        | RandomTrial { body, .. }
                        | FollowDamage { body, .. }
                        | FollowMove { body, .. }
                        | ChooseFrom { body, .. }
                        | ForEach { body, .. }
                        | Repeat { body, .. }
                        | RepeatWhile { body, .. }
                        | May { body, .. } => pending.extend(body),
                        Unless { body, if_paid, .. } => {
                            pending.extend(body.iter().chain(if_paid.iter().flatten()))
                        }
                        ChooseMode { modes, .. } => {
                            pending.extend(modes.iter().flat_map(|m| &m.effect))
                        }
                        CreateDelayedTrigger { effect, .. } => pending.extend(effect),
                        Regenerate {
                            then: Some(then), ..
                        } => pending.extend(then),
                        ReflexiveTrigger {
                            if_action_taken,
                            effect,
                            modes,
                            ..
                        } => {
                            let chosen = modes.iter().flat_map(|set| &set.modes);
                            pending.extend(chosen.flat_map(|m| &m.effect));
                            pending.extend(if_action_taken);
                            pending.extend(effect);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

// CR 111.10. The data file parallels the bundled vocabulary by rule
// letter, face, then ability position. A single ability may have multiple
// mana choices. Compile the lookup once, without parsing printed sentences.
type TokenAbilities = BTreeMap<&'static str, Vec<AbilityAST>>;
static TOKEN_ABILITIES: std::sync::LazyLock<Result<TokenAbilities, String>> =
    std::sync::LazyLock::new(load_abilities);

fn load_abilities() -> Result<TokenAbilities, String> {
    type FaceAbilities = Vec<Vec<AbilityAST>>;
    let mut data: BTreeMap<String, Vec<FaceAbilities>> = serde_json::from_str(include_str!(
        "../../../../fineprint-dsl/data/token_abilities.json"
    ))
    .map_err(|e| e.to_string())?;
    let vocabulary = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let mut table = BTreeMap::new();
    for token in &vocabulary.predefined_tokens {
        let faces = data
            .remove(&token.letter)
            .ok_or_else(|| format!("missing token {}", token.letter))?;
        if faces.len() != token.faces.len() {
            return Err(format!("invalid face count for token {}", token.letter));
        }
        for (face, groups) in token.faces.iter().zip(faces) {
            if groups.len() != face.abilities.len() {
                return Err(format!("invalid ability count for token {}", token.letter));
            }
            for (text, abilities) in face.abilities.iter().zip(groups) {
                if abilities.is_empty()
                    || table
                        .get(text.as_str())
                        .is_some_and(|old| old != &abilities)
                {
                    return Err(format!("invalid ability for token {}", token.letter));
                }
                table.insert(text.as_str(), abilities);
            }
        }
    }
    if !data.is_empty() {
        return Err("unexpected token ability data".into());
    }
    Ok(table)
}

fn token_abilities(i: usize, text: &str) -> Result<Vec<AbilityAST>, ChoiceError> {
    let table = TOKEN_ABILITIES
        .as_ref()
        .map_err(|e| ChoiceError::Procedure(e.clone()))?;
    let Some(mut abilities) = table.get(text).cloned() else {
        // Inline keyword phrases outside the predefined vocabulary. A phrase holds no parameters,
        // so a keyword that needs one is no ability that the token could have (REQ-ING-008).
        let k = KeywordInstanceAST::new(
            AbilityBase::new(format!("token{i}")),
            text.to_ascii_uppercase().replace(' ', "_"),
        );
        crate::keywords::check_instance(&k)
            .map_err(|why| DefinitionError::new(format!("invalid token: {why}")))?;
        return Ok(vec![AbilityAST::Keyword(k)]);
    };
    // Inline specifications may list the same ability at another index.
    for ability in &mut abilities {
        let base = match ability {
            AbilityAST::Spell(a) => &mut a.base,
            AbilityAST::Activated(a) => &mut a.base,
            AbilityAST::Triggered(a) => &mut a.base,
            AbilityAST::Static(a) => &mut a.base,
            AbilityAST::Replacement(a) => &mut a.base,
            AbilityAST::Keyword(a) => &mut a.base,
        };
        let suffix = base
            .ability_id
            .split_once(':')
            .map_or("", |(_, suffix)| suffix);
        base.ability_id = if suffix.is_empty() {
            format!("token{i}")
        } else {
            format!("token{i}:{suffix}")
        };
    }
    Ok(abilities)
}

fn inline(f: &TokenFaceSpec) -> Result<CardFaceDSL, ChoiceError> {
    let mut abilities = Vec::new();
    for (i, text) in f.abilities.iter().enumerate() {
        abilities.extend(token_abilities(i, text)?);
    }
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
    Ok(CardFaceDSL {
        face_kind: FaceKind::Main,
        name: f.name.clone(),
        mana_cost: f.mana_cost.clone(),
        color_indicator: ColorBitmask::new(colors),
        card_types: f.card_types.clone(),
        supertypes: f.supertypes.clone(),
        subtypes: f.subtypes.clone(),
        text: Default::default(),
        abilities,
        power: f.power.map(ValueExpressionAST::Literal),
        toughness: f.toughness.map(ValueExpressionAST::Literal),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    })
}

/// The characteristics a face-down permanent was given (CR 701.58a, 702.168a, 708.2a).
pub(super) fn face_down_profile(
    p: &crate::permanent::Permanent,
) -> crate::layouts::FaceDownProfile {
    match p.designation("faceDownProfile") {
        Some(crate::state::DesignationValue::Text(t))
            if matches!(t.as_str(), "CLOAK" | "DISGUISE") =>
        {
            crate::layouts::FaceDownProfile::with_ward_2()
        }
        Some(crate::state::DesignationValue::Text(t)) => listed_profile(t),
        _ => crate::layouts::FaceDownProfile::default_2_2(),
    }
}

/// CR 708.2. The characteristics that a profile text lists, or those of an ordinary one.
pub(super) fn listed_profile(profile: &str) -> crate::layouts::FaceDownProfile {
    use fineprint_dsl::expr::ValueExpressionAST::Literal;
    let plain = crate::layouts::FaceDownProfile::default_2_2();
    let Some(listed) = fineprint_dsl::effect::FaceDownAs::of_text(profile) else {
        return plain;
    };
    let mut c = plain.characteristics().clone();
    c.power = listed.power.map(Literal);
    c.toughness = listed.toughness.map(Literal);
    c.card_types = listed.card_types.into_iter().collect();
    c.subtypes = listed.subtypes.into_iter().collect();
    crate::layouts::FaceDownProfile::custom(c)
}

fn copy_face(v: &CopiableValues) -> CardFaceDSL {
    let c = &v.characteristics;
    CardFaceDSL {
        face_kind: FaceKind::Main,
        name: c.names.first().cloned().unwrap_or_default(),
        mana_cost: c.mana_cost.clone(),
        color_indicator: c.color_indicator,
        card_types: c.card_types.iter().cloned().collect(),
        supertypes: c.supertypes.iter().cloned().collect(),
        subtypes: c.subtypes.iter().cloned().collect(),
        text: c.rules_text.clone(),
        abilities: c.abilities.clone(),
        power: c.power.clone(),
        toughness: c.toughness.clone(),
        loyalty: c.loyalty,
        defense: c.defense,
        hand_modifier: c.hand_modifier,
        life_modifier: c.life_modifier,
    }
}

/// CR 707.8a, 707.9b. What a token with the faces `up` and `other` needs beside its definition: a
/// face holds one name, and has the colors of its mana cost and color indicator.
fn beside_faces(
    up: &CopiableValues,
    other: Option<&CopiableValues>,
    exceptions: &[CopyException],
) -> Option<LayerModification> {
    // The values of an object that copies something are the same whichever face is up. They keep
    // the mana value, which that of a back face would replace (CR 202.3b).
    let Some(other) = other.filter(|other| *other != up) else {
        return Some(crate::layers::copy_modification(up));
    };
    let mut changes = Vec::new();
    if exceptions
        .iter()
        .any(|e| matches!(e, CopyException::SetNames(n) if n.len() > 1))
    {
        changes.push(CopyException::SetNames(up.characteristics.names.clone()));
    }
    let faces = [up, other];
    if faces.iter().any(|v| v.colors_pinned()) {
        let colors = faces.map(|v| {
            let c = &v.characteristics;
            let own = crate::objects::base_colors(
                c.mana_cost.as_ref(),
                c.color_indicator,
                crate::objects::CdaColors::None,
            );
            (own.bits(), c.colors.bits())
        });
        // One change gives both faces their colors: those added to both, or else those set.
        let added = colors.iter().fold(0, |mask, (own, all)| mask | all & !own);
        let change = ColorBitmask::new(added)
            .filter(|_| colors.iter().all(|(own, all)| own | added == *all))
            .map_or(
                CopyException::SetColors(up.characteristics.colors),
                CopyException::AddColors,
            );
        changes.push(change);
    }
    (!changes.is_empty()).then_some(LayerModification::ApplyCopyExceptions(changes))
}

pub(super) fn definition(
    layout: LayoutBehavior,
    front: CardFaceDSL,
    back: Option<CardFaceDSL>,
) -> Result<CardDefinitionDSL, ChoiceError> {
    // Definition data can hold what the DSL refuses to write, such as the keyword name of an inline
    // ability phrase. Hashing and sealing report it (REQ-DSL-010).
    let error = |e: CanonicalError| -> ChoiceError {
        DefinitionError::new(format!("invalid token: {e}")).into()
    };
    let colors = front.color_indicator.unwrap_or(ColorBitmask::NONE);
    let mut def = CardDefinitionDSL {
        card_def_id: "inline".into(),
        dsl_version: DSL_VERSION.into(),
        definition_hash: String::new(),
        source: ProvenanceDSL {
            rules_text_hash: "0".repeat(64),
            origin: Origin::Parser,
            parser_version: None,
            override_source: None,
            verified_by: None,
            rules_baseline: crate::format::RULES_BASELINE.into(),
        },
        support_status: SupportStatus::AutoParsed,
        known_gaps: None,
        layout,
        faces: vec![front],
        meld_partner: None,
        color_identity: colors,
        leader_eligibility: None,
        legalities: BTreeMap::new(),
        digital_only: false,
        sticker_sheet: None,
        related_tokens: None,
    };
    if let Some(mut other) = back {
        other.face_kind = FaceKind::Back;
        def.layout = LayoutBehavior::DfcNonmodal;
        def.faces.push(other);
    }
    // CR 205.2a. A copy exception can say a type that no object can have.
    let vocabulary =
        RulesVocabulary::bundled().map_err(|e| ChoiceError::Procedure(e.to_string()))?;
    for face in &def.faces {
        crate::objects::Characteristics::from_face(face, vocabulary)
            .map_err(|e| DefinitionError::new(format!("invalid token: {e}")))?;
    }
    def.card_def_id = crate::replay::derived_id(&def.compute_hash().map_err(error)?);
    def.seal().map_err(error)
}

/// The definition of a token with these characteristics (CR 111.3). Play and the check at
/// registration ([`super::inline_tokens`]) both use it.
pub(super) fn token_card(spec: &TokenSpec) -> Result<CardDefinitionDSL, ChoiceError> {
    compiled_token_card(spec, &[])
}

/// Add the abilities before deriving the id, so different text on otherwise
/// identical tokens results in distinct replay and copy definitions.
pub(super) fn compiled_token_card(
    spec: &TokenSpec,
    abilities: &[AbilityAST],
) -> Result<CardDefinitionDSL, ChoiceError> {
    let mut front = inline(&spec.front)?;
    let mut ids: std::collections::BTreeSet<_> = front
        .abilities
        .iter()
        .map(|a| a.base().ability_id.as_str())
        .collect();
    for ability in abilities {
        if !ids.insert(&ability.base().ability_id) {
            return Err(DefinitionError::new("duplicate token ability id".to_owned()).into());
        }
        if let AbilityAST::Keyword(instance) = ability {
            crate::keywords::check_instance(instance)
                .map_err(|why| DefinitionError::new(format!("invalid token: {why}")))?;
        }
    }
    front.abilities.extend_from_slice(abilities);
    definition(
        LayoutBehavior::Token,
        front,
        spec.back.as_ref().map(inline).transpose()?,
    )
}

/// Whether a copy of some object with these exceptions can have a definition (REQ-ING-010a,
/// CR 707.9). Registration doesn't know what will be copied, so the original has every card type:
/// each subtype that some object can have is fine, unless the exceptions set the card types. Play
/// leaves out a copy that is invalid for the object really copied.
pub(super) fn check_copy(exceptions: &[CopyException]) -> Result<(), ChoiceError> {
    let vocabulary =
        RulesVocabulary::bundled().map_err(|e| ChoiceError::Procedure(e.to_string()))?;
    let original = inline(&TokenFaceSpec {
        mana_cost: None,
        name: "Token".into(),
        colors: vec![],
        supertypes: vec![],
        card_types: vocabulary.card_types.clone(),
        subtypes: vec![],
        power: None,
        toughness: None,
        abilities: vec![],
    })?;
    let characteristics = crate::objects::Characteristics::from_face(&original, vocabulary)
        .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
    let values = CopiableValues::plain(characteristics);
    let mut copy = values.copy_with(&values.characteristics, exceptions);
    // CR 205.3d. A type change drops inherited subtypes that no longer fit.
    // Registration must still validate every explicitly requested subtype
    // against the final types, even if the copy operation removed it.
    for exception in exceptions {
        if let CopyException::AddSubtypes(names) | CopyException::SetSubtypes(names) = exception {
            copy.characteristics.subtypes.extend(names.iter().cloned());
        }
    }
    definition(LayoutBehavior::Token, copy_face(&copy), None).map(|_| ())
}

/// `exceptions` for the copy of an object with `abilities`. A copy of a copy keeps its earlier
/// grants. A new grant that would otherwise shadow an existing ability gets a fresh id.
pub(super) fn with_fresh_ids(
    abilities: &[AbilityAST],
    exceptions: &[CopyException],
) -> Vec<CopyException> {
    let mut exceptions = exceptions.to_vec();
    let mut ids: std::collections::BTreeSet<_> = abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    for exception in &mut exceptions {
        let CopyException::GainAbility(ability) = exception else {
            continue;
        };
        let base = match ability {
            AbilityAST::Spell(a) => &mut a.base,
            AbilityAST::Activated(a) => &mut a.base,
            AbilityAST::Triggered(a) => &mut a.base,
            AbilityAST::Static(a) => &mut a.base,
            AbilityAST::Replacement(a) => &mut a.base,
            AbilityAST::Keyword(a) => &mut a.base,
        };
        let mut n = ids.len();
        while !ids.insert(base.ability_id.clone()) {
            base.ability_id = format!("copygrant{n}");
            n += 1;
        }
    }
    exceptions
}

/// CR 707.9, 707.10. Gives the copy of a spell with the definition `def` what `exceptions` change,
/// on every face. The token that the copy of a permanent spell becomes has them too.
pub(super) fn except_copy(
    def: &mut CardDefinitionDSL,
    exceptions: &[CopyException],
) -> Result<(), ChoiceError> {
    let vocabulary =
        RulesVocabulary::bundled().map_err(|e| ChoiceError::Procedure(e.to_string()))?;
    for face in &mut def.faces {
        let c = crate::objects::Characteristics::from_face(face, vocabulary)
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        let values = CopiableValues::plain(c);
        let fresh = with_fresh_ids(&values.characteristics.abilities, exceptions);
        let mut changed = copy_face(&values.copy_with(&values.characteristics, &fresh));
        changed.face_kind = face.face_kind;
        *face = changed;
    }
    Ok(())
}

impl TokenHost for World {
    fn emit_entering_tokens(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        events: &[GameEvent],
        attachment: Option<ObjectId>,
        entry: &TokenEntry,
    ) -> Result<Option<crate::replacement::BusReport>, Interrupt> {
        let mut fixed = BTreeMap::new();
        if let Some(target) = attachment {
            for event in events {
                let GameEvent::CreateToken { card, .. } = event else {
                    return Err(failure("expected token creation".into()));
                };
                fixed.insert(*card, AttachTarget::Permanent(target));
            }
        }
        self.work_scope(|w| {
            w.emit_proposal(
                choices,
                EventBatch::from_events(events.to_vec()),
                &fixed,
                false,
                entry,
            )
        })
        .map(Some)
    }

    fn attach_source_to_created(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &crate::interp::EvalContext,
        created: &[ObjectId],
        optional: bool,
    ) -> Result<(), Interrupt> {
        let Some(source) = ctx.source else {
            return Ok(());
        };
        self.attach_recipients(choices, ctx, &[source], created, optional, None)
    }

    fn emit_attached_tokens(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        events: Vec<GameEvent>,
        target: ObjectId,
    ) -> Result<crate::replacement::BusReport, Interrupt> {
        let mut fixed = BTreeMap::new();
        for event in &events {
            let GameEvent::CreateToken { card, .. } = event else {
                return Err(failure("expected token creation".into()));
            };
            fixed.insert(*card, AttachTarget::Permanent(target));
        }
        self.work_scope(|w| w.emit_fixed_batch(choices, EventBatch::from_events(events), &fixed))
    }
    fn remember_tokens(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        tokens: Vec<ObjectId>,
    ) -> Result<(), ChoiceError> {
        crate::effects::FlowHost::remember(
            self,
            source,
            key,
            fineprint_dsl::effect::MemoryStore::Memory,
            crate::effects::Remembered::Objects(tokens),
        )
    }
    fn enter_attacking(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        tokens: &[ObjectId],
        player: Option<PlayerId>,
    ) -> Result<(), Interrupt> {
        self.put_attacking(choices, tokens, player)
    }
    fn enter_blocking(&mut self, tokens: &[ObjectId], attacker: ObjectId) -> Result<(), Interrupt> {
        self.put_blocking(tokens, attacker)
    }
    fn require_attack(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &crate::interp::EvalContext,
        tokens: &[ObjectId],
        player: &serde_json::Value,
    ) -> Result<(), Interrupt> {
        self.attack_requirement(choices, ctx, tokens, player)
    }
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
        if !matches!(d.layout, LayoutBehavior::Token | LayoutBehavior::DfcToken) {
            return None;
        }
        let f = d.faces.first()?;
        let number = |v: &Option<ValueExpressionAST>| match v {
            Some(ValueExpressionAST::Literal(n)) => Some(*n),
            _ => None,
        };
        Some(TokenSpec {
            front: TokenFaceSpec {
                mana_cost: None,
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
                .ok_or_else(|| DefinitionError::new("unknown token"))?,
            None => token_card(spec)?,
        };
        self.issue_token(def)
    }
    fn register_compiled_token(
        &mut self,
        spec: &TokenSpec,
        abilities: &[AbilityAST],
    ) -> Result<CardId, ChoiceError> {
        self.issue_token(compiled_token_card(spec, abilities)?)
    }
    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        // CR 608.2h. A source that left its zone is copied as it last existed there.
        let departed = match self.zones.object(source) {
            Some(_) => None,
            None => match self.lki.get(source) {
                Some(record) => Some(record.clone()),
                None => return Ok(None),
            },
        };
        let physical = match &departed {
            Some(record) => record.permanent(),
            None => self.permanents.get(source),
        }
        .cloned();
        let card = match &departed {
            Some(record) => Some(record.card()),
            None => self.zones.object(source).map(|o| o.card),
        };
        let changed = |values: CopiableValues| {
            let exceptions = with_fresh_ids(&values.characteristics.abilities, exceptions);
            values.copy_with(&values.characteristics, &exceptions)
        };
        // CR 707.2, 707.9. Freeze layer one only. Never clone the hidden
        // definition, counters or physical status of the original object.
        let snapshot = |world: &World, permanent: Option<&crate::permanent::Permanent>| {
            let mut board = Board::copying(world, source);
            board.departed = departed
                .as_ref()
                .map(|record| Departed { record, permanent });
            let env = GameEnvironment::new(&world.game, &board);
            let values = match permanent.filter(|p| departed.is_some() && p.status().face_down) {
                // CR 708.2, 708.2a. The layer 1b effect ended when the permanent left.
                Some(p) => CopiableValues::plain(face_down_profile(p).characteristics().clone()),
                None => copiable_values(world.game.effects(), &env, source)
                    .map_err(|e| ChoiceError::Procedure(e.to_string()))?,
            };
            Ok::<_, ChoiceError>(changed(values))
        };
        let values = snapshot(self, physical.as_ref())?;
        let mut front = copy_face(&values);
        let mut other_values = None;
        let mut transformed = false;
        let (zone, hidden) = match &departed {
            Some(record) => (Some(record.zone().kind()), record.face_down()),
            None => {
                let record = self.zones.object(source);
                (
                    record.map(|o| o.zone.kind()),
                    record.is_some_and(|o| o.face_down),
                )
            }
        };
        // CR 707.8a: a copy of a transforming card in another zone has both printed faces.
        if physical.is_none()
            && !hidden
            && !matches!(zone, Some(ZoneKind::Stack | ZoneKind::Battlefield))
            && let Some(def) = card.and_then(|c| self.defs.get(&c))
            && def.layout == LayoutBehavior::DfcNonmodal
            && let Some(face) = def.faces.get(1)
        {
            let c = crate::objects::Characteristics::from_face(face, self.vocabulary)
                .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
            other_values = Some(changed(CopiableValues::plain(c)));
        }
        // CR 707.8a: a copy of a transforming permanent copies both faces.
        if let Some(mut perm) = physical
            && !perm.status().face_down
            && card.and_then(|c| self.defs.get(&c)).is_some_and(|d| {
                matches!(
                    d.layout,
                    LayoutBehavior::DfcNonmodal | LayoutBehavior::DfcToken
                )
            })
        {
            transformed = perm.transformed;
            perm.transformed = !transformed;
            let mut other = self.clone();
            if let Ok(live) = other.permanents.get_mut(source) {
                live.transformed = !transformed;
            }
            other_values = Some(snapshot(&other, Some(&perm))?);
        }
        let mut back = other_values.as_ref().map(copy_face);
        if transformed && let Some(back) = &mut back {
            std::mem::swap(&mut front, back);
        }
        let fixed = beside_faces(&values, other_values.as_ref(), exceptions);
        let card = self.issue_token(definition(LayoutBehavior::Token, front, back)?)?;
        self.note_double_faced_copy(card);
        self.play
            .hooks
            .token_copies
            .insert(card, (fixed, transformed));
        Ok(Some(card))
    }
    fn grant_subtype(&mut self, id: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        use crate::layers::{Affected, ContinuousEffect};
        use fineprint_dsl::ability::Layer;
        // CR 701.47a: an existing Army becomes the amass subtype in
        // addition to its other types. This is not a copiable value.
        let Some(p) = self.permanents.get(id) else {
            return Ok(());
        };
        let controller = p.controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        self.game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller,
                    timestamp,
                    layer: Layer::L4,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([id].into()),
                    modification: LayerModification::AddTypes {
                        supertypes: Default::default(),
                        card_types: Default::default(),
                        subtypes: [subtype.into()].into(),
                    },
                },
                None,
            )
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        Ok(())
    }
}

impl World {
    // CR 707.2, 708.2. A face-down original contributes only its layer-one
    // values. The copy has neither a hidden face nor a link to the printed card.
    pub(super) fn public_copy_definition(
        &self,
        source: ObjectId,
    ) -> Result<CardDefinitionDSL, Interrupt> {
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let values = copiable_values(self.game.effects(), &env, source)
            .map_err(|e| failure(e.to_string()))?;
        // CR 707.10f. A spell copy needs a stack-capable layout. Resolution
        // marks its battlefield incarnation as a token.
        definition(LayoutBehavior::Normal, copy_face(&values), None).map_err(Interrupt::Error)
    }

    /// CR 202.3b, 707.8a, 707.10g. Records that `card` is a copy, if it has both faces of a
    /// nonmodal double-faced object.
    pub(super) fn note_double_faced_copy(&mut self, card: CardId) {
        if self
            .defs
            .get(&card)
            .is_some_and(|d| d.layout == LayoutBehavior::DfcNonmodal)
        {
            self.events.markers_mut().mark_double_faced_copy(card);
        }
    }

    // CR 109.4c, 114.2–5. Reuse the generated definition store for
    // deterministic identity, with no token marker or token creation event.
    // Each command object gets its own timestamp, controller and abilities.
    pub(super) fn give_emblems(
        &mut self,
        players: &[PlayerId],
        abilities: &[AbilityAST],
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let mut made = vec![];
        if players.is_empty() {
            return Ok(made);
        }
        let face = CardFaceDSL {
            face_kind: FaceKind::Main,
            name: String::new(),
            mana_cost: None,
            color_indicator: None,
            card_types: vec![],
            supertypes: vec![],
            subtypes: vec![],
            text: Default::default(),
            abilities: abilities.to_vec(),
            power: None,
            toughness: None,
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        };
        let def = definition(LayoutBehavior::Normal, face, None)?;
        for &owner in players {
            let key = self.issue_token(def.clone())?;
            let id = self
                .zones
                .create_object(
                    &mut self.ids,
                    key,
                    owner,
                    MoveRequest::new(ZoneKind::Command),
                )
                .map_err(|e| failure(e.to_string()))?;
            self.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(|e| failure(e.to_string()))?;
            made.push(id);
        }
        self.rebuild_statics()?;
        Ok(made)
    }

    /// CR 400.7, 614.12. An emblem made as its maker entered belongs with the permanent that the
    /// maker has become.
    pub(super) fn settle_emblem_makers(&mut self) {
        for id in self.zones.contents(ZoneId::Command) {
            let memory = self.memories.get(id);
            let Some(crate::memory::ChoiceValue::Object(maker)) =
                memory.and_then(|m| m.choice(EMBLEM_MAKER))
            else {
                continue;
            };
            let old = self
                .lki
                .get(*maker)
                .filter(|r| r.zone() != ZoneId::Battlefield);
            let new = old.and_then(|r| self.zones.object_of_card(r.card()));
            let Some(new) = new.filter(|new| self.permanents.get(*new).is_some()) else {
                continue;
            };
            let maker = crate::memory::ChoiceValue::Object(new);
            let memory = self.memories.get_mut_or_default(id);
            memory.set_choice(EMBLEM_MAKER, maker);
        }
    }

    /// CR 514.2. Ends what [`BRIEF_EMBLEM`] marks.
    pub(super) fn end_brief_emblems(&mut self) -> Result<(), Interrupt> {
        let mut brief = self.zones.contents(ZoneId::Command);
        brief.retain(|&id| {
            let memory = self.memories.get(id);
            memory.is_some_and(|m| m.choice(BRIEF_EMBLEM).is_some())
        });
        if brief.is_empty() {
            return Ok(());
        }
        for id in brief {
            self.zones
                .cease_to_exist(id)
                .map_err(|e| failure(e.to_string()))?;
        }
        self.rebuild_statics()
    }

    pub(super) fn issue_token(&mut self, def: CardDefinitionDSL) -> Result<CardId, ChoiceError> {
        let card = self
            .game
            .issue_card_id()
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        Arc::make_mut(&mut self.defs).insert(card, def);
        Ok(card)
    }

    // CR 707.2. Apply the frozen layer-one values (including explicit color
    // changes and mana value provenance) only to actual created objects.
    pub(super) fn finish_token_copies(&mut self) -> Result<(), Interrupt> {
        for (card, (fixed, transformed)) in std::mem::take(&mut self.play.hooks.token_copies) {
            let Some(id) = self.zones.object_of_card(card) else {
                continue;
            };
            let Ok(p) = self.permanents.get_mut(id) else {
                continue;
            };
            p.transformed = transformed;
            let controller = p.controller();
            if let Some(modification) = fixed {
                let timestamp = self
                    .game
                    .stamp_resolved_effect()
                    .map_err(|e| failure(e.to_string()))?;
                let effect = crate::layers::ContinuousEffect {
                    source: None,
                    controller,
                    timestamp,
                    layer: fineprint_dsl::ability::Layer::L1a,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: crate::layers::Affected::Objects([id].into()),
                    modification,
                };
                self.game.register_effect(effect, None).map_err(broken)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::token_spec_from_vocabulary;
    use fineprint_dsl::vocab::PredefinedToken;

    use crate::api::host::host_tests::{with_choices, world};
    use crate::api::test_support::P1;

    #[test]
    // REQ-DSL-010. Catalog reachability is structural, including nested
    // token creation and cycles, independent of runtime choices.
    fn req_dsl_010_nested_token_catalog_closure() {
        use fineprint_dsl::ability::SpellAbilityAST;
        let mut root = crate::api::test_support::defs().remove(0);
        root.faces[0]
            .abilities
            .push(AbilityAST::Spell(SpellAbilityAST {
                base: AbilityBase::new("nested"),
                targets: None,
                modes: None,
                effect: vec![Instruction::Repeat {
                    with_x: None,
                    times: ValueExpressionAST::Literal(2),
                    body: vec![Instruction::CreateToken {
                        token: TokenSource::Def("test.a".into()),
                        count: ValueExpressionAST::Literal(1),
                        controller: None,
                        modifiers: None,
                    }],
                }],
            }));
        let token = |id: &str, next: &str| {
            let mut d = root.clone();
            d.card_def_id = id.into();
            d.layout = LayoutBehavior::Token;
            d.faces[0].abilities.clear();
            d.related_tokens = Some(vec![next.into()]);
            d
        };
        let key = root.card_def_id.clone();
        let catalog = BTreeMap::from([
            (key.clone(), root.clone()),
            ("test.a".into(), token("test.a", "test.b")),
            ("test.b".into(), token("test.b", "test.a")),
            ("test.unused".into(), token("test.unused", "test.a")),
        ]);
        let mut cards = BTreeMap::from([(key, root)]);
        World::include_tokens(&mut cards, &catalog);
        assert!(cards.contains_key("test.a") && cards.contains_key("test.b"));
        assert!(!cards.contains_key("test.unused"));
    }

    #[test]
    fn req_sub_001_simultaneous_creators_own_their_share() {
        use crate::api::test_support::P2;
        use serde_json::json;
        for (op, expected) in [
            (
                json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},
            "count":{"LITERAL":2},"except":{"creator":{"players":"ALL_PLAYERS"},"tapped":true}}),
                vec![P1, P1, P2, P2],
            ),
            (
                json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},
            "except":{"creator":{"ref":"EACH_OPPONENT"},"tapped":true}}),
                vec![P2],
            ),
            (
                json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},
            "count":{"LITERAL":1},"controller":{"ref":"EACH_OPPONENT"},
            "modifiers":{"createdByController":true,"includeController":true,"tapped":true}}),
                vec![P1, P2],
            ),
            (
                json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},
            "count":{"LITERAL":1},"controller":{"players":"ALL_PLAYERS"},
            "modifiers":{"createdByController":true,"includeController":true,"tapped":true}}),
                vec![P1, P2],
            ),
        ] {
            let (w, id) = world(0, 0);
            with_choices(w, |w, c| {
                let ctx = super::super::environment::context(P1, id);
                let instr: Instruction = serde_json::from_value(op.clone()).unwrap();
                w.instruction(c, &ctx, &instr).unwrap();
                let mut owners = vec![];
                for token in w.permanents.ids().into_iter().filter(|o| *o != id) {
                    let record = w.zones.object(token).unwrap();
                    assert_eq!(record.controller, record.owner);
                    assert!(w.permanents.get(token).unwrap().status().tapped);
                    owners.push(record.owner);
                }
                owners.sort_unstable();
                assert_eq!(owners, expected);
            });
        }
    }

    #[test]
    fn req_sub_001_simultaneous_creators_validate_before_allocating() {
        use serde_json::json;
        for bad in [
            json!({"creator":{"ref":"SELF"}}),
            json!({"creator":{"ref":"EACH_OPPONENT","bogus":true}}),
            json!({"creator":{"players":"NO_SUCH_GROUP"}}),
            json!({"includeController":true}),
            json!({"creator":{"ref":"CONTROLLER"},"includeController":1}),
        ] {
            let map = serde_json::from_value(bad).unwrap();
            assert!(crate::effects::copy_exceptions(&map).is_err());
        }
        let (w, id) = world(0, 0);
        with_choices(w, |w, c| {
            let ctx = super::super::environment::context(P1, id);
            let instr: Instruction = serde_json::from_value(json!({"op":"CREATE_COPY_TOKEN",
              "of":{"ref":"SELF"},"count":{"LITERAL":crate::effects::MAX_REPEATED_EVENTS},
              "except":{"creator":{"players":"ALL_PLAYERS"}}}))
            .unwrap();
            let defs = w.defs.len();
            let hash = w.state_hash();
            // REQ-API-002. An excessive batch emits one work-limit fault.
            // Resolution continues without allocating cards for any creator.
            w.instruction(c, &ctx, &instr).expect("the match goes on");
            let faults = crate::api::host::host_tests::faults(w);
            let amount = 2 * crate::effects::MAX_REPEATED_EVENTS;
            assert!(
                matches!(&faults[..], [(kind, details)] if
                kind == crate::loops::WORK_LIMIT_EXCEEDED &&
                details.contains(&format!("token count {amount}"))),
                "{faults:?}"
            );
            assert_eq!(w.state_hash(), hash);
            assert_eq!(w.defs.len(), defs);
            assert_eq!(w.permanents.ids().len(), 1);
        });
    }

    #[test]
    // CR 707.8a. A transformed token passes both faces to each generation.
    fn req_sub_001_dfc_token_copies_keep_both_faces() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        d.layout = LayoutBehavior::DfcToken;
        let front = d.faces[0].name.clone();
        let mut back = d.faces[0].clone();
        back.name = "test.back".into();
        back.face_kind = FaceKind::Back;
        d.faces.push(back);
        w.permanents.get_mut(id).unwrap().transformed = true;
        with_choices(w, |w, c| {
            let mut source = id;
            for _ in 0..2 {
                let ctx = super::super::environment::context(P1, source);
                w.instruction(
                    c,
                    &ctx,
                    &Instruction::CreateCopyToken {
                        count: None,
                        of: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                        except: None,
                    },
                )
                .unwrap();
                let copy = w.permanents.ids().into_iter().max().unwrap();
                assert_ne!(copy, source);
                let def = &w.defs[&w.zones.object(copy).unwrap().card];
                assert_eq!(def.faces.len(), 2);
                assert_eq!(def.faces[0].name, front);
                assert_eq!(def.faces[1].name, "test.back");
                assert_eq!(w.face(copy).unwrap().name, "test.back");
                source = copy;
            }
        });
    }

    #[test]
    // REQ-SUB-001, REQ-CORE-003. CR 608.2h, 707.8a: the back face was up when it left.
    fn req_sub_001_departed_transformed_source_keeps_its_face_up() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        d.layout = LayoutBehavior::DfcNonmodal;
        let front = d.faces[0].name.clone();
        let mut back = d.faces[0].clone();
        back.name = "test.back".into();
        back.face_kind = FaceKind::Back;
        d.faces.push(back);
        w.permanents.get_mut(id).unwrap().transformed = true;
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        with_choices(w, |w, c| {
            let ctx = super::super::environment::context(P1, id);
            w.instruction(
                c,
                &ctx,
                &Instruction::CreateCopyToken {
                    count: None,
                    of: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                    except: None,
                },
            )
            .unwrap();
            let copy = w.permanents.ids().into_iter().max().unwrap();
            let def = &w.defs[&w.zones.object(copy).unwrap().card];
            assert_eq!(def.faces[0].name, front);
            assert_eq!(def.faces[1].name, "test.back");
            assert_eq!(w.face(copy).unwrap().name, "test.back");
        });
    }

    #[test]
    // REQ-SUB-001, REQ-CORE-003. CR 608.2h, 708.2: a face-down permanent that left is copied
    // as it last existed, never as the revealed card.
    fn req_sub_001_departed_face_down_source_is_copied_face_down() {
        use crate::effects::StateHost;
        let (mut w, id) = world(0, 0);
        let hidden = w.face(id).unwrap().name.clone();
        w.permanents.set_face_down(id, true).unwrap();
        w.set_face_down_profile(id, "CLOAK").unwrap();
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let card = w.copy_token_card(id, &[]).unwrap().unwrap();
        let face = &w.defs[&card].faces[0];
        assert_ne!(face.name, hidden);
        assert_eq!(face.power, Some(ValueExpressionAST::Literal(2)));
        assert_eq!(face.card_types, ["Creature"]);
        assert_eq!(face.abilities.len(), 1, "ward {{2}}");
    }

    #[test]
    // CR 303.4f-g, 702.16c. Protection applies to a nontargeting
    // attachment before the entering Aura token is created.
    fn req_sub_001_aura_token_respects_protection_before_entry() {
        use serde_json::json;
        for (color, allowed) in [(8, false), (2, true)] {
            let (mut w, id) = world(0, 0);
            let card = w.zones.object(id).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            let mut aura = f.clone();
            f.abilities.push(
                serde_json::from_value(json!({
                    "kind":"KEYWORD","abilityId":"protect","keyword":"PROTECTION",
                    "params":{"from":[{"pred":"HAS_COLOR","value":{"name":"red"}}]}
                }))
                .unwrap(),
            );
            aura.mana_cost = None;
            aura.color_indicator = ColorBitmask::new(color);
            aura.card_types = vec!["Enchantment".into()];
            aura.subtypes = vec!["Aura".into()];
            aura.power = None;
            aura.toughness = None;
            aura.abilities=vec![serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"attach","keyword":"ENCHANT","params":{"what":"CREATURE"}
            })).unwrap()];
            let token = w
                .issue_token(definition(LayoutBehavior::Token, aura, None).unwrap())
                .unwrap();
            with_choices(w, |w, c| {
                let mut hosts = vec![];
                let batch = w
                    .choose_aura_hosts(
                        c,
                        EventBatch::from_events(vec![GameEvent::CreateToken {
                            card: token,
                            owner: P1,
                            controller: Some(P1),
                        }]),
                        &mut hosts,
                        &BTreeMap::new(),
                    )
                    .unwrap();
                assert_eq!(batch.events().len(), usize::from(allowed));
                assert_eq!(hosts.len(), usize::from(allowed));
                assert!(w.zones.object_of_card(token).is_none());
            });
        }
    }

    #[test]
    // CR 111.10. Every predefined ability has a typed expansion. Preserve
    // distinct activation identities even if an inline token repeats one.
    fn req_sub_001_predefined_token_abilities_cover_vocabulary() {
        let table = load_abilities().unwrap();
        assert!(!table.is_empty());
        for (text, abilities) in table {
            let first = token_abilities(0, text).unwrap();
            let second = token_abilities(1, text).unwrap();
            assert_eq!(first.len(), abilities.len());
            let ids = first
                .iter()
                .chain(&second)
                .map(|a| &a.base().ability_id)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(ids.len(), 2 * abilities.len());
        }
    }

    /// REQ-DSL-014. CR 701.58a, 702.5a, 702.21a, 702.168a. Every keyword that the engine itself
    /// writes for a predefined token or a face-down permanent has a macro that takes it.
    #[test]
    fn req_dsl_014_keywords_that_the_engine_writes_work() {
        use crate::effects::StateHost;
        let mut found = std::collections::BTreeSet::new();
        for a in load_abilities().unwrap().into_values().flatten() {
            if let AbilityAST::Keyword(k) = a {
                let expansion = crate::keywords::ALL_KEYWORDS.expand(&k);
                assert!(expansion.is_ok(), "{k:?}: {expansion:?}");
                found.insert(k.keyword);
            }
        }
        // The Roles are Auras.
        assert!(found.contains("ENCHANT"), "{found:?}");
        for (profile, wards) in [("CLOAK", 1), ("DISGUISE", 1), ("MORPH", 0), ("MANIFEST", 0)] {
            let (mut w, id) = world(0, 0);
            w.permanents.set_face_down(id, true).unwrap();
            w.set_face_down_profile(id, profile).unwrap();
            w.targeted(crate::api::test_support::P2, ObjectId::new(900), id)
                .unwrap();
            assert_eq!(w.play.waiting.len(), wards, "{profile}");
        }
    }

    #[test]
    // REQ-DSL-010. A valid token has the definition, and so the id, that decoding the same JSON
    // gives.
    fn req_dsl_010_valid_tokens_keep_their_definition() {
        let mut faces: Vec<_> = RulesVocabulary::bundled()
            .unwrap()
            .predefined_tokens
            .iter()
            .flat_map(|t| &t.faces)
            .map(|f| {
                let token = PredefinedToken {
                    faces: vec![f.clone()],
                    ..RulesVocabulary::bundled().unwrap().predefined_tokens[0].clone()
                };
                token_spec_from_vocabulary(&token).front
            })
            .collect();
        for phrase in ["flying", "first strike", "x"] {
            let mut face = faces[0].clone();
            face.abilities = vec![phrase.into()];
            face.colors = vec!["red".into()];
            (face.power, face.toughness) = (Some(2), Some(-1));
            faces.push(face);
        }
        for (i, face) in faces.iter().enumerate() {
            let front = inline(face).unwrap();
            let back = (i % 2 == 1).then(|| inline(&faces[0]).unwrap());
            let mut old: CardDefinitionDSL = serde_json::from_value(serde_json::json!({
                "cardDefId":"inline","definitionHash":"","dslVersion":DSL_VERSION,
                "source":{"rulesTextHash":"0".repeat(64),"origin":"PARSER",
                    "rulesBaseline":crate::format::RULES_BASELINE},
                "supportStatus":"AUTO_PARSED","layout":LayoutBehavior::Token,
                "colorIdentity":front.color_indicator.unwrap_or(ColorBitmask::NONE),
                "digitalOnly":false,"legalities":{},"faces":[front]
            }))
            .unwrap();
            if let Some(mut other) = back.clone() {
                other.face_kind = FaceKind::Back;
                old.layout = LayoutBehavior::DfcNonmodal;
                old.faces.push(other);
            }
            old.card_def_id = format!("inline.{}", old.compute_hash().unwrap());
            let new = definition(LayoutBehavior::Token, front, back).unwrap();
            assert_eq!(new, old.seal().unwrap());
        }
    }
}
