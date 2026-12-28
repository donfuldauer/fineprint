// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Battlefield STATIC CHAR adapter (REQ-TEST-001, REQ-LAYER-001/002/003).
//! The host compiles DSL payloads, never the layer ordering or the lock-in rules.

use fineprint_dsl::ability::{
    AbilityBase, Affected as DslAffected, CharacteristicEffect, KeywordInstanceAST, Layer,
    Modification, PtValue, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{
    PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, Zone,
};

use super::lockin::{Flaw, PartView, judge_group};
use crate::events::History;
use crate::interp::{
    EvalContext, InterpEnv, ObjectView, PlayerStat, Referent, eval_predicate_object, eval_value,
};
use crate::layers::{
    Affected, ContinuousEffect, EffectOrigin, Evaluated, LayerModification, compile_text_effect,
    evaluate_listed, resolve_selector_words,
};
use crate::layers::{MatchContext, evaluate};
use crate::permanent::Permanents;
use crate::state::GeneratingAbility;
use crate::state::{GameEnvironment, GameState, ObjectWorld};
use crate::zones::{ZoneKind, Zones};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::{card::AbilityAST, expr::ObjectSelectorAST};
use std::collections::{BTreeMap, BTreeSet};

/// Inputs shared by scenario, match and view boards. Candidate characteristics
/// always come from the evolving layer pass, never a recursive board evaluation.
pub(crate) struct Board<'a> {
    pub(crate) world: &'a dyn ObjectWorld,
    pub(crate) game: &'a GameState,
    pub(crate) zones: &'a Zones,
    pub(crate) permanents: &'a Permanents,
    pub(crate) history: &'a History,
}

fn unsupported(what: impl std::fmt::Display) -> String {
    what.to_string()
}
// Restrict the interpreter to data available without recursive layer evaluation.
// Characteristics for the candidate come from MatchContext, never its base (CR 613.5).
fn supported(p: &PredicateAST) -> bool {
    use PredicateAST as P;
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(supported),
        P::Not(inner) => supported(inner),
        P::HasCounter { compare, .. } => compare
            .as_ref()
            .is_none_or(|(_, value)| matches!(value.as_ref(), ValueExpressionAST::Literal(_))),
        P::IsCreature
        | P::IsLand
        | P::HasCardType { .. }
        | P::HasSubtype { .. }
        | P::HasSupertype { .. }
        | P::HasColor { .. }
        | P::SameAs {
            reference: ReferenceAST::SelfRef,
        }
        | P::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        }
        | P::OwnedBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        } => true,
        _ => false,
    }
}

fn selector(
    sel: &ObjectSelectorAST,
    zone: Zone,
    text: &TextTokenStream,
) -> Result<ObjectSelectorAST, String> {
    match sel {
        ObjectSelectorAST::Ref(
            ReferenceAST::SelfRef | ReferenceAST::Equipped | ReferenceAST::Enchanted,
        ) if zone == Zone::Battlefield => {}
        ObjectSelectorAST::Filter(f)
            if f.count.is_none()
                && f.ordering.is_none()
                && f.zones.as_deref().unwrap_or(&[Zone::Battlefield]) == [zone]
                && f.predicate.as_deref().is_none_or(supported) => {}
        _ => return Err(unsupported("STATIC selector")),
    }
    resolve_selector_words(sel, text).map_err(|e| unsupported(format!("STATIC selector: {e}")))
}

/// A conservative candidate set for the live adapter's `matches` below.
/// These bounds depend only on immutable zone and attachment relationships.
/// In particular, don't pre-test a filter against *current* characteristics:
/// another step in the layer can change which objects match it.
pub(super) fn include_candidates(board: &Board<'_>, needed: &mut BTreeSet<ObjectId>) -> bool {
    use crate::permanent::AttachTarget;
    for (_, effect) in board.game.effects().iter() {
        match &effect.affected {
            Affected::Objects(ids) => needed.extend(ids),
            Affected::SameAsLayer(_) => return false,
            Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)) => {
                let Some(source) = effect.source else {
                    return false;
                };
                needed.insert(source);
            }
            Affected::Selector(ObjectSelectorAST::Ref(
                ReferenceAST::Equipped | ReferenceAST::Enchanted,
            )) => {
                let Some(source) = effect.source else {
                    return false;
                };
                if let Some(AttachTarget::Permanent(target)) = board.permanents.attached_to(source)
                {
                    needed.insert(target);
                }
            }
            Affected::Selector(ObjectSelectorAST::Filter(filter)) => {
                match filter.zones.as_deref() {
                    None | Some([Zone::Battlefield]) => needed.extend(board.permanents.ids()),
                    Some([Zone::Graveyard]) => {
                        needed.extend(board.zones.all_object_ids().into_iter().filter(|&id| {
                            board
                                .zones
                                .object(id)
                                .is_some_and(|record| record.zone.kind() == ZoneKind::Graveyard)
                        }))
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    true
}

pub(crate) fn matches(
    board: &Board<'_>,
    selector: &ObjectSelectorAST,
    ctx: &MatchContext<'_>,
) -> bool {
    let id = ctx.candidate;
    let graveyard = matches!(selector,ObjectSelectorAST::Filter(f) if f.zones.as_deref()==Some(&[Zone::Graveyard]));
    if graveyard {
        if board
            .zones
            .object(id)
            .is_none_or(|o| o.zone.kind() != ZoneKind::Graveyard)
        {
            return false;
        }
    } else if board
        .permanents
        .get(id)
        .is_none_or(|p| p.status().phased_out)
    {
        return false;
    }
    match selector {
        ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => Some(id) == ctx.source,
        ObjectSelectorAST::Ref(ReferenceAST::Equipped | ReferenceAST::Enchanted) => {
            ctx.source.and_then(|s| board.permanents.attached_to(s))
                == Some(crate::permanent::AttachTarget::Permanent(id))
        }
        ObjectSelectorAST::Ref(_) => false,
        ObjectSelectorAST::Filter(f) => {
            let Some(record) = board.zones.object(id) else {
                return false;
            };
            let Some(p) = &f.predicate else { return true };
            let mut subject = ObjectView::new(
                id,
                if graveyard {
                    Zone::Graveyard
                } else {
                    Zone::Battlefield
                },
                record.owner,
                ctx.candidate_view.characteristics.clone(),
            );
            subject.controller = ctx.candidate_view.controller;
            subject.counters = board.world.counters(id);
            let mut eval = EvalContext::new(ctx.effect_controller);
            eval.source = ctx.source;
            // Only total predicates with all word references resolved are registered.
            let env = StaticEnv {
                board,
                values: None,
            };
            eval_predicate_object(&env, &eval, p, &subject) == Ok(true)
        }
    }
}

/// The layer results a P/T `COUNT` reads (CR 604.7, 613.5).
pub(crate) type CountValues = BTreeMap<ObjectId, Evaluated>;

/// Evaluates the objects a `COUNT` can enumerate under the board's current effects.
/// `supported` admits nothing decided in layer 7, so the P/T operands of the
/// counting effects themselves never change what a predicate reads here.
pub(crate) fn count_values(board: &Board<'_>) -> CountValues {
    let ids: Vec<_> = board
        .zones
        .all_object_ids()
        .into_iter()
        .filter(|&id| {
            board.zones.object(id).is_some_and(|o| {
                matches!(o.zone.kind(), ZoneKind::Battlefield | ZoneKind::Graveyard)
            })
        })
        .collect();
    let env = GameEnvironment::new(board.game, board.world);
    evaluate_listed(board.game.effects(), &env, &ids)
}

// COUNT enumerates only the battlefield or the graveyards, as admitted by selector().
// Selector matching during a layer pass needs only SELF identity and the controller,
// so it carries no `values` and can never start a nested evaluation.
// No accepted expression can read another statistic, a history query or LKI.
struct StaticEnv<'a> {
    board: &'a Board<'a>,
    values: Option<&'a CountValues>,
}

impl InterpEnv for StaticEnv<'_> {
    // CR 107.2. A static ability has no X that anyone chose.
    fn undetermined(&self) -> Option<i64> {
        Some(0)
    }
    fn opponents(&self, first: PlayerId, second: PlayerId) -> bool {
        !crate::format::paired::allied(self.board.game, first, second)
    }
    fn players(&self) -> Vec<PlayerId> {
        self.board.game.turn_order().to_vec()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.board.game.turn().active_player()
    }
    fn turn_number(&self) -> u64 {
        self.board.game.turn().turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.board
            .world
            .objects()
            .into_iter()
            .filter(|&id| {
                self.board.zones.object(id).is_some_and(|o| {
                    matches!(
                        (zone, o.zone.kind()),
                        (Zone::Graveyard, ZoneKind::Graveyard)
                            | (Zone::Battlefield, ZoneKind::Battlefield)
                    )
                })
            })
            .collect()
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let record = self.board.zones.object(id)?;
        let zone = match record.zone.kind() {
            ZoneKind::Graveyard => Zone::Graveyard,
            ZoneKind::Battlefield if !self.board.permanents.get(id)?.status().phased_out => {
                Zone::Battlefield
            }
            _ => return None,
        };
        let (characteristics, controller) = match self.values.and_then(|v| v.get(&id)) {
            Some(value) => (value.characteristics.clone(), value.controller),
            None => {
                let base = self.board.world.base(id)?;
                (base.characteristics, base.controller)
            }
        };
        let mut result = ObjectView::new(id, zone, record.owner, characteristics);
        result.controller = controller;
        result.counters = self.board.world.counters(id);
        Some(result)
    }
    // CR 604.7: a static ability never reads LKI.
    fn lki(&self, _: ObjectId) -> Option<ObjectView> {
        None
    }
    fn history(&self) -> &crate::events::History {
        self.board.history
    }
    fn player_stat(&self, _: PlayerId, _: &PlayerStat) -> Option<i64> {
        None
    }
    fn devotion(&self, _: PlayerId, _: &[String]) -> i64 {
        0
    }
    fn has_max_speed(&self, _: PlayerId) -> bool {
        false
    }
    fn attached_to(&self, _: ObjectId) -> Option<Referent> {
        None
    }
    fn defending_player(&self, _: ObjectId) -> Option<PlayerId> {
        None
    }
    fn memory(&self, _: ObjectId) -> Option<&crate::memory::Memory> {
        None
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        Vec::new()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        Vec::new()
    }
    fn mana_spent_to_cast(&self, _: ObjectId, _: Option<&str>) -> i64 {
        0
    }
    fn text_token_value(&self, _: ObjectId, _: &str) -> Option<String> {
        None
    }
}

/// The supported P/T operands: a number, or a count over the battlefield or the graveyards.
fn pt_expression(
    v: Option<&PtValue>,
    text: &TextTokenStream,
) -> Result<ValueExpressionAST, String> {
    Ok(match v {
        Some(PtValue::Int(n)) => ValueExpressionAST::Literal(*n),
        Some(PtValue::Expr(ValueExpressionAST::Literal(n))) => ValueExpressionAST::Literal(*n),
        Some(PtValue::Expr(ValueExpressionAST::Count(s))) => {
            let zone = if matches!(s.as_ref(),ObjectSelectorAST::Filter(f) if f.zones.as_deref()==Some(&[Zone::Graveyard]))
            {
                Zone::Graveyard
            } else {
                Zone::Battlefield
            };
            ValueExpressionAST::Count(Box::new(selector(s, zone, text)?))
        }
        _ => return Err(unsupported("STATIC P/T value")),
    })
}

fn pt(
    board: &Board<'_>,
    ctx: &EvalContext,
    text: &TextTokenStream,
    values: Option<&CountValues>,
    v: Option<&PtValue>,
) -> Result<i64, String> {
    let expr = pt_expression(v, text)?;
    eval_value(&StaticEnv { board, values }, ctx, &expr)
        .map_err(|e| unsupported(format!("STATIC P/T: {e}")))
}

fn words(m: &Modification, key: &str) -> Result<Option<BTreeSet<String>>, String> {
    m.params
        .get(key)
        .map(|value| {
            serde_json::from_value::<BTreeSet<String>>(value.clone())
                .ok()
                .filter(|set| !set.iter().any(String::is_empty))
                .ok_or_else(|| unsupported(format!("STATIC {} {key}", m.op)))
        })
        .transpose()
}

/// CR 702.148a-b, 612. Preserve surviving token identities across
/// delimiters inside literals, including spans containing rewritable words.
pub(crate) fn cleaved_text(stream: &TextTokenStream) -> Result<TextTokenStream, String> {
    use fineprint_dsl::text::TextToken;
    let mut depth = 0usize;
    let mut out = Vec::new();
    for token in stream.tokens() {
        if let TextToken::Literal { id, text } = token {
            let mut visible = String::new();
            for ch in text.chars() {
                match ch {
                    '[' => depth += 1,
                    ']' => {
                        depth = depth
                            .checked_sub(1)
                            .ok_or_else(|| unsupported("unmatched closing bracket"))?
                    }
                    _ if depth == 0 => visible.push(ch),
                    _ => {}
                }
            }
            if !visible.is_empty() {
                out.push(TextToken::Literal {
                    id: id.clone(),
                    text: visible,
                });
            }
        } else if depth == 0 {
            out.push(token.clone());
        }
    }
    if depth != 0 {
        return Err(unsupported("unmatched opening bracket"));
    }
    TextTokenStream::new(out).map_err(|e| unsupported(format!("cleave: {e:?}")))
}

/// What a modification or a group leaves open in the definition and only play knows. Everything
/// else is decided by the same code in play and at registration (REQ-ING-007, REQ-ING-008).
trait Known {
    /// The power or toughness `value`.
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String>;
    /// The rules text without its bracketed parts (CR 702.148b).
    fn unbracketed(&self) -> Result<TextTokenStream, String>;
    /// The selector of an effect of a static ability, with the words of the text put in.
    fn selector(&self, selector: &ObjectSelectorAST) -> Result<ObjectSelectorAST, String>;
}

/// Play: the values come from the board and from the text of the source.
struct Live<'a> {
    board: &'a Board<'a>,
    ctx: &'a EvalContext,
    text: &'a TextTokenStream,
    values: Option<&'a CountValues>,
}

impl Known for Live<'_> {
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String> {
        pt(self.board, self.ctx, self.text, self.values, value)
    }
    fn unbracketed(&self) -> Result<TextTokenStream, String> {
        cleaved_text(self.text)
    }
    fn selector(&self, sel: &ObjectSelectorAST) -> Result<ObjectSelectorAST, String> {
        selector(sel, Zone::Battlefield, self.text)
    }
}

/// Registration: there is no board and no object, so what they decide is taken to work. Only a
/// power or toughness that the definition doesn't state is missing in play too.
struct Definition;

impl Known for Definition {
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String> {
        value
            .map(|_| 0)
            .ok_or_else(|| "no power or toughness".into())
    }
    fn unbracketed(&self) -> Result<TextTokenStream, String> {
        Ok(TextTokenStream::default())
    }
    fn selector(&self, sel: &ObjectSelectorAST) -> Result<ObjectSelectorAST, String> {
        Ok(sel.clone())
    }
}

/// CR 613.1f. The single grants that an `ADD_ABILITIES` stands for, or `None` for any other
/// operation. Static abilities, resolved effects and the check at registration all split it here.
pub(crate) fn split_grants(
    part: &CharacteristicEffect,
) -> Result<Option<Vec<CharacteristicEffect>>, String> {
    if part.modification.op != "ADD_ABILITIES" {
        return Ok(None);
    }
    let params = &part.modification.params;
    let items = params
        .get("abilities")
        .and_then(|v| v.as_array())
        .filter(|v| !v.is_empty() && params.len() == 1)
        .ok_or_else(|| unsupported("STATIC modification ADD_ABILITIES"))?;
    let single = |ability: &serde_json::Value| {
        let mut one = CharacteristicEffect {
            layer: part.layer,
            affected: part.affected.clone(),
            modification: Modification::new("ADD_ABILITY"),
            is_cda: part.is_cda,
        };
        let params = &mut one.modification.params;
        params.insert("ability".into(), ability.clone());
        one
    };
    Ok(Some(items.iter().map(single).collect()))
}

/// The layer modifications of `part`, which share one timestamp (CR 613.7a).
fn compile_parts(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<Vec<LayerModification>, String> {
    match split_grants(part)? {
        None => compile_with(known, part).map(|one| vec![one]),
        Some(grants) => grants
            .iter()
            .map(|one| compile_with(known, one))
            .collect::<Result<_, _>>()
            .map_err(|why| format!("ADD_ABILITIES: {why}")),
    }
}

// CR 613.1d-e: type and color changes that read nothing but their own parameters.
fn types_or_colors(m: &Modification) -> Result<LayerModification, String> {
    let only = |allowed: &[&str]| m.params.keys().all(|k| allowed.contains(&k.as_str()));
    let invalid = || unsupported(format!("STATIC modification {}", m.op));
    match m.op.as_str() {
        "ADD_TYPES" | "SET_TYPES"
            if !m.params.is_empty() && only(&["supertypes", "cardTypes", "subtypes"]) =>
        {
            let supertypes = words(m, "supertypes")?;
            let card_types = words(m, "cardTypes")?;
            let subtypes = words(m, "subtypes")?;
            Ok(if m.op == "SET_TYPES" {
                LayerModification::SetTypes {
                    supertypes,
                    card_types,
                    subtypes,
                }
            } else {
                LayerModification::AddTypes {
                    supertypes: supertypes.unwrap_or_default(),
                    card_types: card_types.unwrap_or_default(),
                    subtypes: subtypes.unwrap_or_default(),
                }
            })
        }
        "SET_COLORS" if only(&["colors"]) => {
            let mut bits = 0;
            for color in words(m, "colors")?.ok_or_else(invalid)? {
                bits |= match color.as_str() {
                    "W" => ColorBitmask::WHITE,
                    "U" => ColorBitmask::BLUE,
                    "B" => ColorBitmask::BLACK,
                    "R" => ColorBitmask::RED,
                    "G" => ColorBitmask::GREEN,
                    _ => return Err(invalid()),
                }
                .bits();
            }
            Ok(LayerModification::SetColors(
                ColorBitmask::new(bits).ok_or_else(invalid)?,
            ))
        }
        _ => Err(invalid()),
    }
}

/// One effect of a characteristic-defining ability of a card outside the battlefield.
pub(super) enum CdaPart {
    /// CR 613.1d-e, 613.3.
    Fixed(Box<LayerModification>),
    /// CR 613.4a: power and toughness.
    Pt(ValueExpressionAST, ValueExpressionAST),
}

/// CR 604.3, 113.6a: the effects of `ability` that define characteristics of the object it is
/// on, with their layers. `install` registers those of permanents; for every other object the
/// board pass applies them itself, as it has no installed effect. Anything `install` would
/// refuse gives nothing.
pub(super) fn cda_parts(ability: &AbilityAST, text: &TextTokenStream) -> Vec<(Layer, CdaPart)> {
    let AbilityAST::Static(a) = ability else {
        return Vec::new();
    };
    // CR 604.3a (5), 113.6b.
    if a.base.condition.is_some() || a.base.functions_in.is_some() {
        return Vec::new();
    }
    let cdas = || {
        a.effects.iter().filter_map(|e| match e {
            StaticEffect::Char(c) if c.is_cda == Some(true) => Some(c),
            _ => None,
        })
    };
    let on_self = |c: &CharacteristicEffect| {
        matches!(
            c.affected,
            DslAffected::Selector(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
    };
    cdas()
        .filter(|c| match &c.affected {
            DslAffected::SameAsLayer(l) => cdas().any(|o| o.layer == *l && on_self(o)),
            DslAffected::Selector(_) => on_self(c),
        })
        .filter_map(|c| {
            let m = &c.modification;
            let part = match (c.layer, m.op.as_str()) {
                (Layer::L4, "ADD_TYPES" | "SET_TYPES") | (Layer::L5, "SET_COLORS") => {
                    CdaPart::Fixed(Box::new(types_or_colors(m).ok()?))
                }
                (Layer::L7a, "SET_BASE_PT") if m.params.is_empty() => CdaPart::Pt(
                    pt_expression(m.power.as_ref(), text).ok()?,
                    pt_expression(m.toughness.as_ref(), text).ok()?,
                ),
                _ => return None,
            };
            Some((c.layer, part))
        })
        .collect()
}

/// Whether a card outside the battlefield defines its power or toughness by reading other
/// objects ([`cda_parts`]), so that its evaluation needs the whole board.
pub(super) fn cda_reads_board(abilities: &[AbilityAST]) -> bool {
    let reads = |v: &Option<PtValue>| matches!(v, Some(PtValue::Expr(e)) if !matches!(e, ValueExpressionAST::Literal(_)));
    abilities.iter().any(|a| {
        matches!(a, AbilityAST::Static(a) if a.effects.iter().any(|e| {
            matches!(e, StaticEffect::Char(c) if c.is_cda == Some(true)
                && (reads(&c.modification.power) || reads(&c.modification.toughness)))
        }))
    })
}

/// REQ-ING-007, REQ-ING-008. The keyword ability that an `ADD_KEYWORD` with the members `members`
/// (all but `op`) grants, or why it is refused. Play and the check at registration
/// ([`crate::api::check_inline_tokens`]) both use it, so neither accepts what the other refuses.
///
/// Whether the name and the parameters are well-formed is the DSL's decision: the ability is
/// serialized, as saving the match would do. Whether the keyword can work with these parameters is
/// decided by [`crate::keywords::check_instance`] (REQ-DSL-014).
pub(crate) fn granted_keyword(
    members: &BTreeMap<String, serde_json::Value>,
) -> Result<KeywordInstanceAST, String> {
    if let Some(extra) = members.keys().find(|k| *k != "keyword" && *k != "params") {
        return Err(format!("a granted keyword has no member {extra:?}"));
    }
    let name = members
        .get("keyword")
        .and_then(|v| v.as_str())
        .ok_or("a granted keyword needs a name")?;
    let mut k = KeywordInstanceAST::new(AbilityBase::new(format!("grant.{name}")), name);
    k.params = members
        .get("params")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| format!("the params of keyword {name:?} are not an object"))?;
    serde_json::to_value(&k).map_err(|e| e.to_string())?;
    crate::keywords::check_instance(&k)?;
    Ok(k)
}

/// REQ-ING-008. The operation and the error of the first effect in `ability` that the DSL can't
/// read, if that is why it can't read the ability. The parameters of an effect that it can read are
/// opaque to it, so they are never the reason.
fn unreadable_effect(ability: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    let mut todo = vec![ability];
    while let Some(v) = todo.pop() {
        let Some(op) = v.get("modification").and_then(|m| m.get("op")) else {
            match v {
                Value::Object(map) => todo.extend(map.values().rev()),
                Value::Array(items) => todo.extend(items.iter().rev()),
                _ => {}
            }
            continue;
        };
        if let (Some(op), Err(e)) = (
            op.as_str(),
            serde_json::from_value::<StaticEffect>(v.clone()),
        ) {
            return Some(format!("STATIC modification {op}: {e}"));
        }
    }
    None
}

/// REQ-DSL-014, REQ-ING-008. The ability that an `ADD_ABILITY` or a member of `ADD_ABILITIES`
/// grants, or why it is refused: the DSL can't read it (it is no object, has no id, or its keyword
/// has a malformed name), or it is a keyword that can't work ([`crate::keywords::check_instance`]).
fn granted_ability(ability: &serde_json::Value) -> Result<AbilityAST, String> {
    let ability = serde_json::from_value(ability.clone())
        .map_err(|e| unreadable_effect(ability).unwrap_or_else(|| e.to_string()))?;
    if let AbilityAST::Keyword(k) = &ability {
        crate::keywords::check_instance(k)?;
    }
    Ok(ability)
}

/// What `part` does in its layer, in play. The registry also checks that each operation belongs
/// to its declared layer.
pub(crate) fn compile(
    board: &Board<'_>,
    ctx: &EvalContext,
    text: &TextTokenStream,
    values: Option<&CountValues>,
    part: &CharacteristicEffect,
) -> Result<LayerModification, String> {
    let live = Live {
        board,
        ctx,
        text,
        values,
    };
    compile_with(&live, part)
}

// CR 613.1c-f, 613.4. Every operation that the engine carries out, for play and registration.
fn compile_with(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<LayerModification, String> {
    let m = &part.modification;
    let only = |allowed: &[&str]| m.params.keys().all(|k| allowed.contains(&k.as_str()));
    let invalid = || unsupported(format!("STATIC modification {}", m.op));
    match m.op.as_str() {
        "REMOVE_BRACKETED_TEXT" if m.params.is_empty() => {
            known.unbracketed().map(LayerModification::SetText)
        }
        Modification::REPLACE_TEXT_WORD => {
            compile_text_effect(part).map_err(|e| unsupported(format!("STATIC: {e}")))
        }
        "ADD_KEYWORD" => granted_keyword(&m.params)
            .map(|k| LayerModification::AddAbility(AbilityAST::Keyword(k)))
            .map_err(|why| unsupported(format!("STATIC modification {}: {why}", m.op))),
        "ADD_ABILITY" if only(&["ability"]) => {
            granted_ability(m.params.get("ability").ok_or_else(invalid)?)
                .map(LayerModification::AddAbility)
                .map_err(|why| unsupported(format!("STATIC modification {}: {why}", m.op)))
        }
        "REMOVE_ALL_ABILITIES" if m.params.is_empty() => Ok(LayerModification::RemoveAllAbilities),
        "SET_BASE_PT" | "MODIFY_PT" if m.params.is_empty() => {
            let named = |why: String| format!("{}: {why}", m.op);
            let power = known.number(m.power.as_ref()).map_err(named)?;
            let toughness = known.number(m.toughness.as_ref()).map_err(named)?;
            Ok(if m.op == "SET_BASE_PT" {
                LayerModification::SetPt {
                    power: Some(power),
                    toughness: Some(toughness),
                }
            } else {
                LayerModification::ModifyPt { power, toughness }
            })
        }
        "ADD_TYPES" | "SET_TYPES" | "SET_COLORS" => types_or_colors(m),
        _ => Err(invalid()),
    }
}

// CR 613.1f, 611.3a. Bind the characteristic change to a live zone selector
// so new graveyard objects and control changes are reflected at evaluation.
fn graveyard_selector(part: &StaticEffect) -> Option<Affected> {
    let StaticEffect::Rule(rule) = part else {
        return None;
    };
    if !crate::layers::RuleSet::removes_graveyard_abilities(rule) {
        return None;
    }
    let predicate = match rule.params.get("players") {
        Some(value) => Some(Box::new(PredicateAST::OwnedBy {
            player: serde_json::from_value(value.clone()).ok()?,
        })),
        None => None,
    };
    Some(Affected::Selector(ObjectSelectorAST::Filter(
        fineprint_dsl::expr::SelectorFilter {
            zones: Some(vec![Zone::Graveyard]),
            predicate,
            count: None,
            ordering: None,
        },
    )))
}

/// Whether the match host installs the graveyard effects of `a` with its characteristic effects,
/// for a source in `zone` ([`graveyard_selector`]).
fn has_zone_effect(a: &StaticAbilityAST, zone: Zone) -> bool {
    a.base.condition.is_none()
        && a.base.functions_in.as_deref().is_none_or(|z| z == [zone])
        && a.effects
            .iter()
            .any(|part| graveyard_selector(part).is_some())
}

/// The static abilities that can't be carried out, by object and ability id, with the reason.
/// Each was left out alone.
pub(crate) type Skipped = BTreeMap<(ObjectId, String), String>;

// CR 613.1. Control and type are known before ability grants and P/T
// bonuses. Restrict this pass to predicates that cannot read those bonuses.
fn controlled_selector(a: &StaticAbilityAST) -> Option<&ObjectSelectorAST> {
    let PredicateAST::Controls {
        selector: selected,
        player: None,
    } = a.base.condition.as_ref()?
    else {
        return None;
    };
    if !a.effects.iter().all(|e| {
        matches!(e, StaticEffect::Char(c)
        if matches!(c.layer, Layer::L6 | Layer::L7c))
    }) {
        return None;
    }
    match selected.as_ref() {
        ObjectSelectorAST::Filter(f)
            if f.count.is_none()
                && f.ordering.is_none()
                && f.zones.as_deref().unwrap_or(&[Zone::Battlefield]) == [Zone::Battlefield]
                && f.predicate.as_deref().is_none_or(supported) =>
        {
            Some(selected)
        }
        _ => None,
    }
}

// A currently false condition has no installed generator. Check the source
// too, so changes of control and type can turn an inactive bonus on.
fn needs_values(board: &Board<'_>, game: &GameState) -> bool {
    game.effect_generators()
        .values()
        .any(|link| counts_objects(&link.ability))
        || board.permanents.ids().into_iter().any(|id| {
            board.world.base(id).is_some_and(|base| {
                base.characteristics.abilities.iter().any(|ability|
                matches!(ability, AbilityAST::Static(a) if controlled_selector(a).is_some()))
            })
        })
}

// CR 611.3, 613.6, 613.7a: install each ability as a group with its source's final stamp.
// Rebuild after SBA batches so departed sources, text changes and counts never go stale.
// With `strict` the first ability that can't be carried out is the error. Otherwise only a
// broken invariant is one, and such abilities are left out one by one.
pub(crate) fn rebuild(board: &Board<'_>, strict: bool) -> Result<(GameState, Skipped), String> {
    let (game, mut skipped) = install(board, strict, None)?;
    if !needs_values(board, &game) {
        return Ok((game, skipped));
    }
    // CR 613.1, 613.4: a count applied in layer 7 reads its objects after layers 1-6 with every
    // static ability installed. Both installs start from `board.game`, so the ids are the same.
    let values = count_values(&Board {
        game: &game,
        ..*board
    });
    let (game, more) = install(board, strict, Some(&values))?;
    skipped.extend(more);
    Ok((game, skipped))
}

/// Whether a static ability has a P/T operand that counts objects.
fn counts_objects(ability: &AbilityAST) -> bool {
    let AbilityAST::Static(a) = ability else {
        return false;
    };
    a.effects.iter().any(|e| {
        let StaticEffect::Char(c) = e else {
            return false;
        };
        [&c.modification.power, &c.modification.toughness]
            .into_iter()
            .any(|v| matches!(v, Some(PtValue::Expr(ValueExpressionAST::Count(_)))))
    })
}

/// CR 611.3a, 613.5: a static count is never locked in. Recompiles when a control, type or
/// counter change without a zone change left an installed count out of date; `None` if every
/// installed effect is still correct (the state, its ids included, then stays as it is).
pub(crate) fn recount(board: &Board<'_>) -> Result<(Option<GameState>, Skipped), String> {
    if !needs_values(board, board.game) {
        return Ok((None, Skipped::new()));
    }
    reinstall(board)
}

/// CR 611.3a, 611.3b: brings the static effects up to date after `changed` permanents got
/// another face, controller, set of components or phased status with no zone change. Recompiles
/// only if one of them has or had a static effect, or a count may have changed. `None` as in
/// [`recount`].
pub(crate) fn refresh(
    board: &Board<'_>,
    changed: &[ObjectId],
) -> Result<(Option<GameState>, Skipped), String> {
    let had = board.game.effects().iter().any(|(_, e)| {
        matches!(e.origin, EffectOrigin::Static { granted_at: None })
            && e.source.is_some_and(|s| changed.contains(&s))
    });
    let has = |id: &ObjectId| {
        board.world.base(*id).is_some_and(|b| {
            let mut abilities = b.characteristics.abilities.iter();
            abilities.any(|a| matches!(a, AbilityAST::Static(_)))
        })
    };
    if had || changed.iter().any(has) {
        reinstall(board)
    } else {
        recount(board)
    }
}

/// [`rebuild`], or `None` if that installs exactly the effects installed now.
fn reinstall(board: &Board<'_>) -> Result<(Option<GameState>, Skipped), String> {
    let installed = |game: &GameState| -> Vec<ContinuousEffect> {
        game.effects()
            .iter()
            .filter(|(_, e)| matches!(e.origin, EffectOrigin::Static { granted_at: None }))
            .map(|(_, e)| e.clone())
            .collect()
    };
    let (game, skipped) = rebuild(board, false)?;
    let changed = installed(&game) != installed(board.game);
    Ok((changed.then_some(game), skipped))
}

/// Installs every static ability, reading counted objects from `values` (their base if absent).
fn install(
    board: &Board<'_>,
    strict: bool,
    values: Option<&CountValues>,
) -> Result<(GameState, Skipped), String> {
    let mut skipped = Skipped::new();
    let mut game = board.game.clone();
    for (id, effect) in board.game.effects().iter() {
        if matches!(effect.origin, EffectOrigin::Static { granted_at: None }) {
            game.remove_effect(id);
        }
    }
    // CR 612.1: read later selectors from the text after all layer 3 changes. No
    // earlier-layer operations or text-dependent layer 3 selectors are supported.
    for text_pass in [true, false] {
        let before = game.clone();
        let env = GameEnvironment::new(&before, board.world);
        // CR 901.7, 904.8. Only public supplementary objects function from command.
        let commands = board
            .zones
            .contents(crate::zones::ZoneId::Command)
            .into_iter()
            .filter(|&id| {
                !strict
                    && board.zones.object(id).is_some_and(|o| !o.face_down)
                    && board.world.base(id).is_some_and(|b| {
                        b.characteristics.card_types.iter().any(|ty| {
                            matches!(
                                ty.as_str(),
                                "Plane" | "Phenomenon" | "Scheme" | "Persona" | "Intrigue"
                            )
                        })
                    })
            });
        for source in board.permanents.ids().into_iter().chain(commands) {
            let permanent = board.permanents.get(source);
            if permanent.is_some_and(|p| p.status().phased_out) {
                continue;
            }
            let base = board
                .world
                .base(source)
                .ok_or_else(|| unsupported("STATIC source layout"))?;
            let source_zone = if permanent.is_some() {
                Zone::Battlefield
            } else {
                Zone::Command
            };
            let Some(controller) = permanent.map(|p| p.controller()).or(base.controller) else {
                continue;
            };
            let mut ctx = EvalContext::new(controller);
            ctx.source = Some(source);
            for ability in &base.characteristics.abilities {
                let AbilityAST::Static(a) = ability else {
                    continue;
                };
                // Non-characteristic effects are compiled by the match host's other passes.
                let zone_effect = !strict && has_zone_effect(a, source_zone);
                if !strict
                    && !zone_effect
                    && !a.effects.iter().any(|e| matches!(e, StaticEffect::Char(_)))
                {
                    continue;
                }
                // An ability that can't be carried out is left out alone.
                let mut leave_out = |why: String| {
                    if strict {
                        return Err(why);
                    }
                    skipped.insert((source, a.base.ability_id.clone()), why);
                    Ok(())
                };
                let gate = controlled_selector(a);
                if (a.base.condition.is_some()
                    && (gate.is_none() || source_zone != Zone::Battlefield))
                    || a.base
                        .functions_in
                        .as_deref()
                        .is_some_and(|z| z != [source_zone])
                    || a.effects.is_empty()
                {
                    leave_out(unsupported("STATIC condition, zone or empty effects"))?;
                    continue;
                }
                if a.effects.iter().any(changes_text) != text_pass {
                    continue;
                }
                let text = if text_pass || before.effects().is_empty() {
                    base.characteristics.rules_text.clone()
                } else {
                    evaluate(before.effects(), &env, source)
                        .map_err(|e| unsupported(format!("STATIC text: {e}")))?
                        .characteristics
                        .rules_text
                };
                if let Some(selected) = gate {
                    let Some(values) = values else { continue };
                    let cond = PredicateAST::Controls {
                        selector: Box::new(selector(selected, Zone::Battlefield, &text)?),
                        player: None,
                    };
                    let env = StaticEnv {
                        board,
                        values: Some(values),
                    };
                    let Some(subject) = env.object(source) else {
                        continue;
                    };
                    if !eval_predicate_object(&env, &ctx, &cond, &subject)
                        .map_err(|e| unsupported(format!("STATIC control condition: {e}")))?
                    {
                        continue;
                    }
                }
                let timestamp = game
                    .timestamps()
                    .object_timestamp(source)
                    .ok_or_else(|| unsupported("unstamped STATIC source"))?;
                let live = Live {
                    board,
                    ctx: &ctx,
                    text: &text,
                    values,
                };
                let how = Reading {
                    zone_effect,
                    text_pass: Some(text_pass),
                    strict,
                };
                let part = |p: Part<'_>| {
                    (
                        ContinuousEffect {
                            source: Some(source),
                            controller,
                            timestamp,
                            layer: p.layer,
                            is_cda: p.is_cda,
                            origin: EffectOrigin::Static { granted_at: None },
                            affected: p.affected,
                            modification: p.modification,
                        },
                        Some(GeneratingAbility::new(source, ability.clone())),
                    )
                };
                let parts = group_parts(&live, &a.effects, how)
                    .map(|parts| parts.into_iter().map(part).collect());
                let registered = parts.and_then(|parts| {
                    game.register_effect_group(&env, parts)
                        .map_err(|e| unsupported(format!("STATIC group: {e}")))
                });
                if let Err(why) = registered {
                    leave_out(why)?;
                }
            }
        }
    }
    Ok((game, skipped))
}

/// Whether `p` applies in layer 3 (CR 613.1c).
fn changes_text(p: &StaticEffect) -> bool {
    matches!(p, StaticEffect::Char(c) if c.layer == Layer::L3)
}

/// How the effects of one ability or instruction form a group (CR 613.6).
struct Reading {
    /// Whether [`graveyard_selector`] parts join it.
    zone_effect: bool,
    /// For a static ability, whether it is installed with those that change text. All of its
    /// effects must belong there. `None` for a resolved effect.
    text_pass: Option<bool>,
    /// Whether an effect that belongs to no layer is an error.
    strict: bool,
}

/// One effect in one layer.
struct Part<'a> {
    /// The operation that the definition names.
    op: &'a str,
    layer: Layer,
    is_cda: bool,
    affected: Affected,
    modification: LayerModification,
}

/// The parts of a group in the layers (CR 611.3, 613.6, 613.7a), or why it can't be carried out.
fn group_parts<'a>(
    known: &impl Known,
    effects: &'a [StaticEffect],
    how: Reading,
) -> Result<Vec<Part<'a>>, String> {
    let mut parts = Vec::new();
    for p in effects {
        if how.zone_effect
            && let Some(affected) = graveyard_selector(p)
        {
            parts.push(Part {
                op: "RULE",
                layer: Layer::L6,
                is_cda: false,
                affected,
                modification: LayerModification::RemoveAllAbilities,
            });
            continue;
        }
        let StaticEffect::Char(c) = p else {
            if how.strict {
                return Err(unsupported("non-CHAR STATIC effect"));
            }
            continue;
        };
        if how.text_pass.is_some_and(|text| changes_text(p) != text) {
            return Err(unsupported("STATIC group mixing text and other effects"));
        }
        let affected = match &c.affected {
            DslAffected::SameAsLayer(l) => Affected::SameAsLayer(*l),
            DslAffected::Selector(sel) => {
                let resolved = known.selector(sel)?;
                if how.text_pass == Some(true) && &resolved != sel {
                    return Err(unsupported("text-dependent STATIC layer 3 selector"));
                }
                Affected::Selector(resolved)
            }
        };
        for modification in compile_parts(known, c)? {
            parts.push(Part {
                op: &c.modification.op,
                layer: c.layer,
                is_cda: c.is_cda.unwrap_or(false),
                affected: affected.clone(),
                modification,
            });
        }
    }
    Ok(parts)
}

/// Why the registry would refuse the group `parts` ([`judge_group`], CR 613.1, 613.6).
fn check_group(parts: &[Part<'_>]) -> Result<(), String> {
    let views: Vec<_> = parts
        .iter()
        .map(|p| PartView {
            layer: p.layer,
            affected: &p.affected,
            modification: &p.modification,
        })
        .collect();
    let Err((at, flaw)) = judge_group(&views) else {
        return Ok(());
    };
    let Part { op, layer, .. } = &parts[at];
    Err(match flaw {
        Flaw::Layer => format!("STATIC modification {op} does not belong to layer {layer}"),
        Flaw::Text(e) => format!("STATIC modification {op}: {e}"),
        Flaw::Link => format!(
            "STATIC modification {op}: its sameAsLayer does not name the first layer of the \
             effect, or layer {layer} is not a later one"
        ),
    })
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003. Why play could never carry out the characteristic
/// effects of a CREATE_CONTINUOUS_EFFECT, as far as the definition alone tells. It reads them with
/// the functions of play. Values, selectors and the text are known only there, so none of them is
/// a reason.
pub(crate) fn check_resolved(effects: &[StaticEffect]) -> Result<(), String> {
    let how = Reading {
        zone_effect: false,
        text_pass: None,
        strict: false,
    };
    check_group(&group_parts(&Definition, effects, how)?)
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003. As [`check_resolved`], for the effects of a static
/// ability, which [`install`] leaves out for the same reasons.
pub(crate) fn check_static(a: &StaticAbilityAST) -> Result<(), String> {
    let zone = match a.base.functions_in.as_deref() {
        // CR 901.7, 904.8.
        Some([Zone::Command]) => Zone::Command,
        _ => Zone::Battlefield,
    };
    let how = Reading {
        zone_effect: has_zone_effect(a, zone),
        text_pass: Some(a.effects.iter().any(changes_text)),
        strict: false,
    };
    check_group(&group_parts(&Definition, &a.effects, how)?)
}

/// CR 604.3, 113.6a. Whether an object outside the battlefield applies every effect of `ability`
/// to itself ([`cda_parts`]). It isn't installed there, so its group is never judged.
pub(crate) fn defines_only_itself(ability: &AbilityAST, text: &TextTokenStream) -> bool {
    matches!(ability, AbilityAST::Static(a) if cda_parts(ability, text).len() == a.effects.len())
}

/// REQ-DSL-014, CR 702.148b. A bracketed span can cross token boundaries.
#[test]
fn req_dsl_014_action_cleave_text() {
    use fineprint_dsl::text::{NameRefKind, TextToken};
    let literal = |id: &str, text: &str| TextToken::Literal {
        id: id.into(),
        text: text.into(),
    };
    let stream = TextTokenStream::new(vec![
        literal("a", "A [B "),
        TextToken::NameRef {
            id: "name".into(),
            kind: NameRefKind::SelfRef,
            name: None,
        },
        literal("b", " C]D[E]F"),
    ])
    .unwrap();
    assert_eq!(
        cleaved_text(&stream).unwrap().tokens(),
        &[literal("a", "A "), literal("b", "DF")]
    );
    assert!(cleaved_text(&TextTokenStream::new(vec![literal("x", "[")]).unwrap()).is_err());
}

#[cfg(test)]
#[path = "statics_tests.rs"]
mod check_tests;
