// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve token references against the session catalog. The shared effect
//! executor assigns fresh objects and submits creation and modifier batches.
use super::*;
use crate::effects::{TokenFaceSpec, TokenHost, TokenSpec};
use crate::layers::{CopiableValues, CopyException, EffectOrigin, copiable_values};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, KeywordInstanceAST};
use fineprint_dsl::card::{CardFaceDSL, ColorBitmask, FaceKind, LayoutBehavior};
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

fn role_ability(base: AbilityBase, text: &str) -> Option<AbilityAST> {
    use fineprint_dsl::ability::{
        Affected, CharacteristicEffect, EventKind, EventMatcher, EventSubject, Layer, Modification,
        PtValue, StaticAbilityAST, StaticEffect, Trigger, TriggeredAbilityAST,
    };
    let trigger = |base: AbilityBase, kind, intervening_if, effect| {
        let mut event = EventMatcher::new(kind);
        event.subject = Some(EventSubject::Object(ObjectSelectorAST::Ref(
            ReferenceAST::SelfRef,
        )));
        AbilityAST::Triggered(TriggeredAbilityAST {
            base,
            trigger: Trigger::Event(event),
            intervening_if,
            optional: None,
            limit: None,
            targets: None,
            modes: None,
            effect,
        })
    };
    if text == "enchant creature" {
        let mut k = KeywordInstanceAST::new(base, "ENCHANT");
        k.params = Some([("what".into(), "CREATURE".into())].into());
        return Some(AbilityAST::Keyword(k));
    }
    if text
        == "When this token is put into a graveyard from the battlefield, each opponent loses 1 life."
    {
        return Some(trigger(
            base,
            EventKind::Dies,
            None,
            vec![Instruction::LoseLife {
                player: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
                amount: ValueExpressionAST::Literal(1),
            }],
        ));
    }
    let tail = text.strip_prefix("Enchanted creature ")?;
    let part = |layer, modification| {
        StaticEffect::Char(CharacteristicEffect {
            layer,
            affected: Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::Enchanted)),
            modification,
            is_cda: None,
        })
    };
    let mut effects = vec![];
    let granted = match tail {
        "gets +1/+1 and has trample." => Some(AbilityAST::Keyword(KeywordInstanceAST::new(
            AbilityBase::new("grant.trample"),
            "TRAMPLE",
        ))),
        "gets +1/+1 and has ward {1}." => {
            let mut ward = KeywordInstanceAST::new(AbilityBase::new("grant.ward"), "WARD");
            ward.params = Some(
                [(
                    "cost".into(),
                    serde_json::json!([{"cost":"PAY_MANA","mana":"{1}"}]),
                )]
                .into(),
            );
            Some(AbilityAST::Keyword(ward))
        }
        "gets +1/+1 and has ‘Whenever this creature attacks, scry 1.’" => {
            let mut k = KeywordInstanceAST::new(AbilityBase::new("look"), "SCRY");
            k.params = Some([("n".into(), 1.into())].into());
            Some(trigger(
                AbilityBase::new("grant.look"),
                EventKind::Attacks,
                None,
                crate::keywords::expand_action(&k).ok()?,
            ))
        }
        "has ‘Whenever this creature attacks, if its toughness is 3 or less, put a +1/+1 counter on it.’" =>
        {
            let check = PredicateAST::Toughness {
                cmp: fineprint_dsl::expr::Cmp::Le,
                value: Box::new(ValueExpressionAST::Literal(3)),
            };
            Some(trigger(
                AbilityBase::new("grant.grow"),
                EventKind::Attacks,
                Some(check),
                vec![Instruction::PutCounters {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    kind: "+1/+1".into(),
                    count: ValueExpressionAST::Literal(1),
                }],
            ))
        }
        _ => None,
    };
    if let Some(granted) = granted {
        let mut m = Modification::new("ADD_ABILITIES");
        m.params
            .insert("abilities".into(), serde_json::json!([granted]));
        effects.push(part(Layer::L6, m));
    }
    let set = tail == "has base power and toughness 1/1.";
    if set || tail.starts_with("gets +1/+1") {
        let n = if tail.ends_with("for each enchantment you control.") {
            PtValue::Expr(ValueExpressionAST::Count(Box::new(
                ObjectSelectorAST::Filter(SelectorFilter {
                    zones: Some(vec![Zone::Battlefield]),
                    count: None,
                    ordering: None,
                    predicate: Some(Box::new(PredicateAST::And(vec![
                        PredicateAST::HasCardType {
                            value: fineprint_dsl::expr::WordRef::Name("Enchantment".into()),
                        },
                        PredicateAST::ControlledBy {
                            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                        },
                    ]))),
                }),
            )))
        } else {
            PtValue::Int(1)
        };
        let mut m = Modification::new(if set { "SET_BASE_PT" } else { "MODIFY_PT" });
        m.power = Some(n.clone());
        m.toughness = Some(n);
        effects.push(part(if set { Layer::L7b } else { Layer::L7c }, m));
    }
    (!effects.is_empty()).then_some(AbilityAST::Static(StaticAbilityAST { base, effects }))
}

fn token_abilities(i: usize, text: &str) -> Vec<AbilityAST> {
    use fineprint_dsl::ability::{ActivatedAbilityAST, CostAST};
    use fineprint_dsl::mana::ManaCostDSL;
    let base = AbilityBase::new(format!("token{i}"));
    if let Some(a) = role_ability(base.clone(), text) {
        return vec![a];
    }
    let player = PlayerSelectorAST::Ref(ReferenceAST::Controller);
    let this = ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
    let one = ValueExpressionAST::Literal(1);
    // CR 111.10. Compile the vocabulary's activation syntax, including
    // the transforming front face of the CR 701.53a token.
    if let Some((price, effect)) = text.split_once(": ") {
        let cost = price
            .split(", ")
            .map(|term| {
                Some(match term {
                    "{T}" => CostAST::TapSource,
                    "Sacrifice this token" => CostAST::Sacrifice {
                        selector: this.clone(),
                        count: one.clone(),
                    },
                    "Discard a card" => CostAST::Discard {
                        selector: serde_json::from_value(serde_json::json!({"zones":["HAND"]}))
                            .ok()?,
                        count: one.clone(),
                        random: None,
                    },
                    _ => CostAST::PayMana {
                        mana: ManaCostDSL::parse(term).ok()?,
                    },
                })
            })
            .collect::<Option<Vec<_>>>();
        // CR 605.1a. Expose each colour choice as a distinct production
        // vector on the same permanent, with the same activation costs.
        let symbols: &[&str] = match effect {
            "Add one mana of any color." => &["W", "U", "B", "R", "G"],
            "Add {R} or {G}." => &["R", "G"],
            "Add {C}. This mana can’t be spent to cast a nonartifact spell." => &["C"],
            _ => &[],
        };
        if let Some(cost) = &cost
            && !symbols.is_empty()
        {
            return symbols
                .iter()
                .map(|symbol| {
                    let mut base = AbilityBase::new(format!("token{i}:{symbol}"));
                    base.is_mana_ability = Some(true);
                    let mut native =
                        fineprint_dsl::effect::NativeEffectAST::new("native.mana.add", 1);
                    native
                        .params
                        .insert("mana".into(), format!("{{{symbol}}}").into());
                    if *symbol == "C" {
                        native
                            .params
                            .insert("exceptNonartifactSpells".into(), true.into());
                    }
                    AbilityAST::Activated(ActivatedAbilityAST {
                        base,
                        cost: cost.clone(),
                        timing: None,
                        limits: None,
                        activate_only_if: None,
                        is_loyalty: None,
                        targets: None,
                        modes: None,
                        effect: vec![Instruction::NativeEffect(native)],
                    })
                })
                .collect();
        }
        if let Some(cost) = cost
            && let Some((timing, targets, effect)) = token_effect(effect, player, this, one)
        {
            return vec![AbilityAST::Activated(ActivatedAbilityAST {
                base,
                cost,
                timing,
                limits: None,
                activate_only_if: None,
                is_loyalty: None,
                targets,
                modes: None,
                effect,
            })];
        }
    }
    vec![AbilityAST::Keyword(KeywordInstanceAST::new(
        base,
        text.to_ascii_uppercase().replace(' ', "_"),
    ))]
}

use fineprint_dsl::ability::{ActivationTiming, TargetSlotAST};
use fineprint_dsl::expr::{PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, Zone};

type TokenEffect = (
    Option<ActivationTiming>,
    Option<Vec<TargetSlotAST>>,
    Vec<Instruction>,
);

fn token_effect(
    text: &str,
    player: PlayerSelectorAST,
    this: ObjectSelectorAST,
    one: ValueExpressionAST,
) -> Option<TokenEffect> {
    let (text, timing) = text
        .strip_suffix(" Activate only as a sorcery.")
        .map_or((text, None), |t| (t, Some(ActivationTiming::Sorcery)));
    let mut targets = None;
    let effect = match text {
        "Transform this token." => vec![Instruction::Transform { objects: this }],
        "Draw a card." => vec![Instruction::Draw { player, count: one }],
        "You gain 3 life." => vec![Instruction::GainLife {
            player,
            amount: ValueExpressionAST::Literal(3),
        }],
        "Exile the top card of your library. You may play that card this turn." => {
            use fineprint_dsl::expr::{Direction, OrderKey, Ordering};
            let top = ObjectSelectorAST::Filter(SelectorFilter {
                zones: Some(vec![Zone::Library]),
                count: Some(Box::new(one)),
                ordering: Some(Ordering {
                    by: OrderKey::ZonePosition,
                    direction: Direction::Asc,
                }),
                predicate: Some(Box::new(PredicateAST::OwnedBy {
                    player: player.clone(),
                })),
            });
            vec![
                Instruction::Move {
                    objects: top,
                    to_zone: Zone::Exile,
                    position: None,
                    face_down: None,
                    tapped: None,
                    under_control_of: None,
                    transformed: None,
                    choice: None,
                },
                Instruction::PlayPermissionGrant {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                        var: "$newlyMoved".into(),
                    }),
                    duration: fineprint_dsl::effect::DurationAST::UntilEndOfTurn,
                    who: player,
                    also_as: None,
                },
            ]
        }
        "Search your library for a basic land card, put it onto the battlefield tapped, then shuffle." =>
        {
            let basic = PredicateAST::HasSupertype {
                value: fineprint_dsl::expr::WordRef::Name("Basic".into()),
            };
            let selector = ObjectSelectorAST::Filter(SelectorFilter {
                zones: Some(vec![Zone::Library]),
                count: None,
                ordering: None,
                predicate: Some(Box::new(PredicateAST::And(vec![
                    PredicateAST::IsLand,
                    basic,
                ]))),
            });
            vec![
                Instruction::SearchLibrary {
                    player: player.clone(),
                    selector,
                    count: one,
                    to_zone: Zone::Battlefield,
                    position: None,
                    choice: None,
                },
                Instruction::TapOrUntap {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                        var: "$newlyMoved".into(),
                    }),
                    action: fineprint_dsl::effect::TapAction::Tap,
                },
                Instruction::Shuffle { player },
            ]
        }
        "Scry 1, then draw a card." => {
            let mut k = KeywordInstanceAST::new(AbilityBase::new("look"), "SCRY");
            k.params = Some([("n".into(), 1.into())].into());
            let mut steps = crate::keywords::expand_action(&k).ok()?;
            steps.push(Instruction::Draw { player, count: one });
            steps
        }
        "Target creature you control explores." | "Put a +1/+1 counter on target creature." => {
            let explore = text.starts_with("Target");
            let pred = if explore {
                PredicateAST::And(vec![
                    PredicateAST::IsCreature,
                    PredicateAST::ControlledBy { player },
                ])
            } else {
                PredicateAST::IsCreature
            };
            targets = Some(vec![TargetSlotAST {
                slot: 0,
                min: 1,
                max: 1,
                selector: ObjectSelectorAST::Filter(SelectorFilter {
                    zones: Some(vec![Zone::Battlefield]),
                    count: None,
                    ordering: None,
                    predicate: Some(Box::new(pred)),
                }),
            }]);
            let objects = ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 });
            vec![if explore {
                Instruction::Explore { objects }
            } else {
                Instruction::PutCounters {
                    objects,
                    kind: "+1/+1".into(),
                    count: one,
                }
            }]
        }
        _ => return None,
    };
    Some((timing, targets, effect))
}

fn inline(f: &TokenFaceSpec) -> CardFaceDSL {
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
    CardFaceDSL {
        face_kind: FaceKind::Main,
        name: f.name.clone(),
        mana_cost: None,
        color_indicator: ColorBitmask::new(colors),
        card_types: f.card_types.clone(),
        supertypes: f.supertypes.clone(),
        subtypes: f.subtypes.clone(),
        text: Default::default(),
        abilities: f
            .abilities
            .iter()
            .enumerate()
            .flat_map(|(i, s)| token_abilities(i, s))
            .collect(),
        power: f.power.map(ValueExpressionAST::Literal),
        toughness: f.toughness.map(ValueExpressionAST::Literal),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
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

fn definition(
    layout: LayoutBehavior,
    front: CardFaceDSL,
    back: Option<CardFaceDSL>,
) -> Result<CardDefinitionDSL, ChoiceError> {
    let error = |e: String| ChoiceError::Procedure(format!("invalid token: {e}"));
    let colors = front.color_indicator.unwrap_or(ColorBitmask::NONE);
    let mut def:CardDefinitionDSL=serde_json::from_value(serde_json::json!({
        "cardDefId":"inline","definitionHash":"","dslVersion":fineprint_dsl::card::DSL_VERSION,
        "source":{"oracleTextHash":"0".repeat(64),"origin":"PARSER","rulesBaseline":crate::format::RULES_BASELINE},
        "supportStatus":"AUTO_PARSED","layout":layout,"colorIdentity":colors,"digitalOnly":false,"legalities":{},
        "faces":[front]
    })).map_err(|e|error(e.to_string()))?;
    if let Some(mut other) = back {
        other.face_kind = FaceKind::Back;
        def.layout = LayoutBehavior::DfcNonmodal;
        def.faces.push(other);
    }
    def.card_def_id = format!(
        "inline.{}",
        def.compute_hash().map_err(|e| error(e.to_string()))?
    );
    def.seal().map_err(|e| error(e.to_string()))
}

impl TokenHost for World {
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
            None => definition(
                LayoutBehavior::Token,
                inline(&spec.front),
                spec.back.as_ref().map(inline),
            )?,
        };
        self.issue_token(def)
    }
    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        let Some(record) = self.zones.object(source) else {
            return Ok(None);
        };
        // CR 707.2, 707.9. Freeze layer one only. Never clone the hidden
        // definition, counters or physical status of the original object.
        let snapshot = |world: &World| {
            let board = Board::of(world);
            let env = GameEnvironment::new(&world.game, &board);
            let values = copiable_values(world.game.effects(), &env, source)
                .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
            Ok::<_, ChoiceError>(values.copy_with(&values.characteristics, exceptions))
        };
        let values = snapshot(self)?;
        let mut front = copy_face(&values);
        let mut back = None;
        let mut transformed = false;
        // CR 707.8a: a copy of a transforming permanent copies both faces.
        if let Some(perm) = self.permanents.get(source)
            && !perm.status().face_down
            && self
                .defs
                .get(&record.card)
                .is_some_and(|d| d.layout == LayoutBehavior::DfcNonmodal)
        {
            transformed = perm.transformed;
            let mut other = self.clone();
            other
                .permanents
                .get_mut(source)
                .map_err(|e| ChoiceError::Procedure(e.to_string()))?
                .transformed = !transformed;
            let mut other_face = copy_face(&snapshot(&other)?);
            if transformed {
                std::mem::swap(&mut front, &mut other_face)
            }
            back = Some(other_face);
        }
        let fixed = back.is_none().then_some(values);
        let card = self.issue_token(definition(LayoutBehavior::Token, front, back)?)?;
        self.play
            .hooks
            .token_copies
            .insert(card, (fixed, transformed));
        Ok(Some(card))
    }
    fn grant_subtype(&mut self, id: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        use crate::layers::{Affected, ContinuousEffect, LayerModification};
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
        definition(LayoutBehavior::Normal, copy_face(&values), None)
            .map_err(|e| failure(e.to_string()))
    }

    fn issue_token(&mut self, def: CardDefinitionDSL) -> Result<CardId, ChoiceError> {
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
            if let Some(values) = fixed {
                let timestamp = self
                    .game
                    .stamp_resolved_effect()
                    .map_err(|e| failure(e.to_string()))?;
                let effect = crate::layers::copiable_effect(
                    &values,
                    None,
                    controller,
                    EffectOrigin::Resolved,
                    timestamp,
                    [id].into(),
                );
                self.game
                    .register_effect(effect, None)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        Ok(())
    }
}
