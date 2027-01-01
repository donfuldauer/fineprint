// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

mod sheets;

use super::*;
use crate::layout::TokenKind;
use crate::{
    layout::{LayoutOutcome, map_layout},
    tokenize::{AbilityKind, TokenizedAbility},
};
use fineprint_dsl::card::{
    AbilityAST, CardFaceDSL, DSL_VERSION, LayoutBehavior, Legality, TextTokenStream,
    ValueExpressionAST,
};
use std::collections::BTreeSet;

pub(super) struct Parsed {
    pub definition: CardDefinitionDSL,
    pub missing: Vec<(usize, (u32, u32), String)>,
    pub unknown_keyword: bool,
}

/// Card definition ids of the batch's meld records by name, for `meldPartner` (SRS §4.2).
pub(super) type MeldIds<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

pub(super) fn meld_ids(records: &[NormalizedCardRecord]) -> MeldIds<'_> {
    let mut ids = MeldIds::new();
    for r in records.iter().filter(|r| r.layout == "meld") {
        ids.entry(&r.name).or_default().insert(&r.card_def_id);
    }
    ids
}

/// The `card_def_id` of the other card of the meld pair (CR 701.42b, 713.1). The melded result
/// is no half of a pair, so its own record has no partner.
fn meld_partner(
    record: &NormalizedCardRecord,
    ids: &MeldIds<'_>,
) -> Result<Option<String>, String> {
    let named = |component: &str| {
        record
            .all_parts
            .iter()
            .filter(|p| p.component.as_deref() == Some(component))
            .filter_map(|p| p.name.as_deref())
            .collect::<BTreeSet<_>>()
    };
    if record.layout != "meld" || named("meld_result").contains(record.name.as_str()) {
        return Ok(None);
    }
    let mut parts = named("meld_part");
    parts.remove(record.name.as_str());
    let mut parts = parts.into_iter();
    let (Some(name), None) = (parts.next(), parts.next()) else {
        return Err("meld partner: expected one other meld part".into());
    };
    let mut found = ids.get(name).into_iter().flatten();
    match (found.next(), found.next()) {
        (Some(id), None) => Ok(Some((*id).to_owned())),
        (None, _) => Err(format!("meld partner not in the import: {name}")),
        _ => Err(format!("ambiguous meld partner: {name}")),
    }
}

/// The faces with the ability ids that they have as the second face of a definition: ids are
/// unique within a definition, and some instructions refer to them.
fn moved_faces(faces: &[CardFaceDSL]) -> Result<Vec<CardFaceDSL>, String> {
    let mut nodes = serde_json::to_value(faces).map_err(|e| e.to_string())?;
    let mut work = vec![&mut nodes];
    while let Some(node) = work.pop() {
        match node {
            serde_json::Value::String(text) => {
                let numbered = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
                if text.strip_prefix("kw").is_some_and(numbered) {
                    text.insert_str(0, "f1");
                }
                // An id also occurs inside of a link such as "action.linked.exiled.f0a1".
                let at: Vec<_> = text
                    .match_indices("f0a")
                    .map(|(i, found)| (i, i + found.len()))
                    .filter(|&(i, end)| {
                        (i == 0 || text[..i].ends_with('.')) && numbered(&text[end..])
                    })
                    .map(|(i, _)| i)
                    .collect();
                for i in at {
                    text.replace_range(i..i + 2, "f1");
                }
            }
            serde_json::Value::Array(items) => work.extend(items),
            serde_json::Value::Object(fields) => work.extend(fields.values_mut()),
            _ => {}
        }
    }
    serde_json::from_value(nodes).map_err(|e| e.to_string())
}

/// CR 713.5c. The back faces of a pair form one combined face. The card whose text melds the
/// pair carries it, so exactly one of the two definitions does. Its gaps are gaps of that card.
pub(super) fn attach_meld_result(
    parsed: &mut Parsed,
    record: &NormalizedCardRecord,
    records: &[NormalizedCardRecord],
    ids: &MeldIds<'_>,
    grammar: &Grammar<'_>,
) {
    let melds = |face: &crate::import::normalize::NormalizedFace| {
        face.rules_text
            .as_deref()
            .is_some_and(|text| text.contains("meld them into "))
    };
    if record.layout != "meld" || !record.faces.iter().any(melds) {
        return;
    }
    let names = record
        .all_parts
        .iter()
        .filter(|p| p.component.as_deref() == Some("meld_result"))
        .filter_map(|p| p.name.as_deref())
        .collect::<BTreeSet<_>>();
    let mut found = records
        .iter()
        .filter(|r| r.layout == "meld" && names.contains(r.name.as_str()));
    let mut gaps = Vec::new();
    match (found.next(), found.next()) {
        (Some(result), None) => match candidate(result, ids, grammar)
            .and_then(|other| Ok((moved_faces(&other.definition.faces)?, other)))
        {
            Ok((mut faces, other)) => {
                let index = parsed.definition.faces.len();
                if let [face] = faces.as_mut_slice() {
                    face.face_kind = fineprint_dsl::card::FaceKind::MeldResult;
                    for (_, bounds, gap) in other.missing {
                        parsed
                            .missing
                            .push((index, bounds, format!("meld result {gap}")));
                    }
                    let known = other.definition.known_gaps.unwrap_or_default();
                    gaps.extend(known.into_iter().map(|gap| format!("meld result {gap}")));
                    parsed.unknown_keyword |= other.unknown_keyword;
                    parsed.definition.faces.append(&mut faces);
                } else {
                    gaps.push("meld result: expected one face".into());
                }
            }
            Err(reason) => gaps.push(format!("meld result: {reason}")),
        },
        (None, _) => gaps.push(format!("meld result not in the import: {names:?}")),
        _ => gaps.push(format!("ambiguous meld result: {names:?}")),
    }
    if gaps.is_empty() {
        return;
    }
    let d = &mut parsed.definition;
    d.known_gaps.get_or_insert_default().append(&mut gaps);
    d.support_status = if parsed.unknown_keyword {
        SupportStatus::Unsupported
    } else {
        SupportStatus::Partial
    };
}

fn token_count(line: &TokenizedAbility) -> Result<u32, String> {
    let mut count = line.body.tokens.len();
    if let AbilityKind::Modal { modes } = &line.kind {
        count += modes.iter().map(|m| m.tokens.len()).sum::<usize>();
    }
    u32::try_from(count).map_err(|_| "excess tokens".into())
}

/// The ability with its text span `by` tokens further up, where lines before it were left out.
fn moved_up(ability: &AbilityAST, by: u32) -> Result<AbilityAST, String> {
    let Some((start, end)) = ability.base().text_span.filter(|_| by > 0) else {
        return Ok(ability.clone());
    };
    let (Some(start), Some(end)) = (start.checked_sub(by), end.checked_sub(by)) else {
        return Err("text span before the text".into());
    };
    let mut value = serde_json::to_value(ability).map_err(|e| e.to_string())?;
    value["textSpan"] = serde_json::json!([start, end]);
    serde_json::from_value(value).map_err(|e| e.to_string())
}

pub(super) fn candidate(
    record: &NormalizedCardRecord,
    meld_ids: &MeldIds<'_>,
    grammar: &Grammar<'_>,
) -> Result<Parsed, String> {
    if sheets::is_sheet(record) {
        return sheets::candidate(record, meld_ids, grammar);
    }
    let mapping = match map_layout(record) {
        Ok(LayoutOutcome::Mapped(mapping)) if mapping.face_kinds.len() == record.faces.len() => {
            mapping
        }
        other => return Err(format!("unavailable layout: {other:?}")),
    };
    let parsed = grammar.parse(record);
    let mut gaps = Vec::new();
    let mut missing = Vec::new();
    let mut faces = Vec::new();
    let unknown_keyword = !parsed.keywords.unsupported.is_empty();
    if unknown_keyword {
        gaps.push(format!(
            "unsupported keywords: {:?}",
            parsed.keywords.unsupported
        ));
    }
    for (i, (face, face_kind)) in record.faces.iter().zip(mapping.face_kinds).enumerate() {
        let text = &parsed.faces[i];
        let mut tokens = Vec::new();
        let mut abilities = Vec::new();
        if text.truncated || !text.sections.is_empty() {
            gaps.push(format!("face {i}: truncated or structured text"));
        }
        let mut left_out = 0;
        for (a, (line, output)) in text.abilities.iter().zip(&parsed.abilities[i]).enumerate() {
            // CR 207.2a. Reminder text is no part of the definition's text, also over several lines.
            if output.reads_reminder(line) {
                left_out += token_count(line)?;
                continue;
            }
            let start = tokens.len();
            tokens.extend_from_slice(line.body.tokens.tokens());
            if let AbilityKind::Modal { modes } = &line.kind {
                for mode in modes {
                    tokens.extend_from_slice(mode.tokens.tokens());
                }
            }
            if output.ast.is_empty() || !output.residue.is_empty() {
                let gap = format!("f{i}a{a}: {}", output.residue);
                if tokens.len() > start {
                    let bounds = (
                        u32::try_from(start).map_err(|_| "excess tokens")?,
                        u32::try_from(tokens.len() - 1).map_err(|_| "excess tokens")?,
                    );
                    missing.push((i, bounds, gap.clone()));
                }
                gaps.push(gap);
            }
            if !output.supports_native() || !output.attached_mode_costs() {
                gaps.push(format!("f{i}a{a}: unsupported operations"));
            }
            let first = abilities.len();
            for ability in &output.ast {
                abilities.push(moved_up(ability, left_out)?);
            }
            // CR 901.7, 902.5, 904.8. Supplementary cards function from
            // the command zone instead of the ordinary permanent default.
            if mapping.token_kind == Some(TokenKind::Emblem)
                || matches!(
                    mapping.behavior,
                    LayoutBehavior::Planar
                        | LayoutBehavior::Persona
                        | LayoutBehavior::Scheme
                        | LayoutBehavior::Intrigue
                        | LayoutBehavior::Dungeon
                )
            {
                use fineprint_dsl::expr::Zone;
                for ability in &mut abilities[first..] {
                    if let AbilityAST::Triggered(trigger) = ability
                        && trigger.base.functions_in.as_deref() == Some(&[Zone::Battlefield])
                    {
                        trigger.base.functions_in = Some(vec![Zone::Command]);
                    }
                }
            }
        }
        // CR 313.6, 313.7: every persona has both modifiers, so a missing one is lost data.
        if mapping.behavior == LayoutBehavior::Persona {
            for (field, label) in [
                (&face.hand_modifier, "hand modifier"),
                (&face.life_modifier, "life modifier"),
            ] {
                if field.is_none() {
                    gaps.push(format!("face {i}: missing {label}"));
                }
            }
        }
        // CR 107.3m, 306.5b. A printed loyalty of X is the X that was paid for the spell.
        let paid_loyalty = face.loyalty.as_deref() == Some("X")
            && face
                .mana_cost_text
                .as_deref()
                .is_some_and(|c| c.contains("{X}"));
        if paid_loyalty {
            let entry = serde_json::json!({"kind":"REPLACEMENT","abilityId":format!("f{i}loyalty"),
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT",
                    "set":{"counterCountFrom":"X","counterKind":"loyalty"}}]});
            abilities.push(serde_json::from_value(entry).map_err(|e| e.to_string())?);
        }
        // A characteristic-defining ability may supply printed star values.
        // Only the typed, unconditional base-stat rule on this face qualifies.
        let has_base_stats = defines_stats(&abilities);
        let mut number = |field: &Option<String>, label: &str| {
            field.as_ref().and_then(|v| {
                let defined = match label {
                    "power" => has_base_stats || entry_sizes(&abilities, "basePower"),
                    "toughness" => has_base_stats || entry_sizes(&abilities, "baseToughness"),
                    _ => false,
                };
                if (defined && v.contains('*')) || (label == "loyalty" && paid_loyalty) {
                    return None;
                }
                v.parse::<i64>()
                    .map_err(|_| gaps.push(format!("face {i}: {label} {v}")))
                    .ok()
            })
        };
        // CR 111.1. Token is a layout label, not a card type. Preserve
        // actual types and the original source fingerprint independently.
        let mut card_types = face.card_types.clone();
        if mapping.token_kind == Some(TokenKind::Token) {
            card_types.retain(|ty| ty != "Token");
        }
        // CR 205.3m. The tokenizer retains individual words, while
        // characteristics and the leader rules expect this two-word subtype.
        let mut subtypes = Vec::new();
        let mut words = face.subtypes.iter().peekable();
        while let Some(word) = words.next() {
            if word == "Time"
                && words.peek().is_some_and(|next| *next == "Keeper")
                && card_types
                    .iter()
                    .any(|ty| matches!(ty.as_str(), "Creature" | "Kindred"))
            {
                words.next();
                subtypes.push("Time Keeper".into());
            } else {
                subtypes.push(word.clone());
            }
        }
        faces.push(CardFaceDSL {
            face_kind,
            name: face.name.clone(),
            mana_cost: face.mana_cost.clone(),
            color_indicator: face.color_indicator,
            supertypes: face.supertypes.clone(),
            card_types,
            subtypes,
            power: number(&face.power, "power").map(ValueExpressionAST::Literal),
            toughness: number(&face.toughness, "toughness").map(ValueExpressionAST::Literal),
            loyalty: number(&face.loyalty, "loyalty"),
            defense: number(&face.defense, "defense"),
            hand_modifier: number(&face.hand_modifier, "hand modifier"),
            life_modifier: number(&face.life_modifier, "life modifier"),
            text: TextTokenStream::new(tokens).map_err(|e| e.to_string())?,
            abilities,
        });
    }
    if mapping.behavior == LayoutBehavior::Prototype {
        if let Some(other) = prototype_face(&faces[0]) {
            faces.push(other);
        } else {
            gaps.push("missing prototype cost or statistics".into());
        }
    }
    let meld_partner = meld_partner(record, meld_ids).unwrap_or_else(|gap| {
        gaps.push(gap);
        None
    });
    if !parsed.fully_parsed() && gaps.is_empty() {
        gaps.push("incomplete parse".into());
    }
    let mut source = parsed.source;
    source.rules_text_hash = rules_text_hash(&record.faces);
    let leader_eligibility = faces.first().and_then(|face| {
        face.abilities
            .iter()
            .any(|a| {
                matches!(a,fineprint_dsl::ability::AbilityAST::Keyword(k)
            if k.keyword=="LEADER_ELIGIBLE")
            })
            .then_some(fineprint_dsl::card::LeaderEligibilityDSL {
                eligible: true,
                partner_abilities: Vec::new(),
            })
    });
    let definition = CardDefinitionDSL {
        card_def_id: record.card_def_id.clone(),
        dsl_version: DSL_VERSION.into(),
        definition_hash: String::new(),
        source,
        support_status: if unknown_keyword {
            SupportStatus::Unsupported
        } else if gaps.is_empty() {
            SupportStatus::AutoParsed
        } else {
            SupportStatus::Partial
        },
        known_gaps: (!gaps.is_empty()).then_some(gaps),
        layout: mapping.behavior,
        faces,
        meld_partner,
        color_identity: record.color_identity,
        leader_eligibility,
        legalities: record
            .legalities
            .iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    match value.as_str() {
                        "legal" => Legality::Legal,
                        "restricted" => Legality::Restricted,
                        "banned" => Legality::Banned,
                        _ => Legality::NotLegal,
                    },
                )
            })
            .collect(),
        digital_only: record.digital_only,
        sticker_sheet: None,
        related_tokens: None,
    };
    Ok(Parsed {
        definition,
        missing,
        unknown_keyword,
    })
}

// Prototype has one printed face. The layout engine expects a second set of
// characteristics. Derive it from the validated keyword, never the annotation.
fn prototype_face(main: &CardFaceDSL) -> Option<CardFaceDSL> {
    use fineprint_dsl::card::{AbilityAST, FaceKind};
    let mut candidates = main.abilities.iter().filter_map(|a| match a {
        AbilityAST::Keyword(k) if k.keyword == "PROTOTYPE" => k.params.as_ref(),
        _ => None,
    });
    let params = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let cost = params.get("cost")?;
    if cost.get("cost")?.as_str()? != "PAY_MANA" {
        return None;
    }
    let mut face = main.clone();
    face.face_kind = FaceKind::Prototype;
    face.mana_cost =
        Some(fineprint_dsl::mana::ManaCostDSL::parse(cost.get("mana")?.as_str()?).ok()?);
    face.power = Some(ValueExpressionAST::Literal(params.get("power")?.as_i64()?));
    face.toughness = Some(ValueExpressionAST::Literal(
        params.get("toughness")?.as_i64()?,
    ));
    for a in &mut face.abilities {
        let base = match a {
            AbilityAST::Spell(a) => &mut a.base,
            AbilityAST::Activated(a) => &mut a.base,
            AbilityAST::Triggered(a) => &mut a.base,
            AbilityAST::Static(a) => &mut a.base,
            AbilityAST::Replacement(a) => &mut a.base,
            AbilityAST::Keyword(a) => &mut a.base,
        };
        base.ability_id.insert_str(0, "prototype.");
    }
    Some(face)
}

fn defines_stats(abilities: &[fineprint_dsl::card::AbilityAST]) -> bool {
    crate::grammar::defined_stats(abilities) == (1, 1) || abilities.iter().any(enters_with_stats)
}

/// CR 208.2b, 614.12a. Whether the permanent's own entry sets `member` from what was done then.
pub(super) fn entry_sizes(abilities: &[fineprint_dsl::card::AbilityAST], member: &str) -> bool {
    use fineprint_dsl::ability::{AbilityAST, EventKind, EventSubject, ReplacementOp};
    use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};
    abilities.iter().any(|a| {
        matches!(a, AbilityAST::Replacement(a)
        if a.base.condition.is_none()
            && a.optional != Some(true)
            && a.matcher.event == EventKind::Enters
            && a.matcher.affected
                == EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
            && a.replace_with.iter().any(|op| {
                matches!(op, ReplacementOp::ModifyEvent { set } if set.contains_key(member))
            }))
    })
}

/// CR 614.12. Whether the permanent enters as one of several forms, each with a power and a toughness.
fn enters_with_stats(ability: &fineprint_dsl::card::AbilityAST) -> bool {
    use fineprint_dsl::ability::{AbilityAST, ReplacementOp};
    // ENTER_AS is only valid in a replacement of the source's own entry.
    let AbilityAST::Replacement(a) = ability else {
        return false;
    };
    a.base.condition.is_none()
        && a.replace_with.iter().any(|op| {
            matches!(op, ReplacementOp::EnterAs { forms, .. } if forms.iter().all(|form| {
                ["power", "toughness"].iter().all(|key| form.except.contains_key(*key))
            }))
        })
}
