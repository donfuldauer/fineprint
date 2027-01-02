// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Temporary changes to characteristics, frozen at resolution (CR 611.2c).
use super::{
    modal, selection,
    semantic::{Rule, Targets},
};
use crate::keywords::{Binder, Binding};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::iterators::Pair;
use serde_json::{Value, json};

fn part(target: &Value, layer: &str, modification: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":target,"modification":modification})
}

// CR 608.2d, 611.2c. Announce one set of targets. The controller chooses
// one color during resolution, shared by every member of the affected set.
// A second independent decision or an unbound reference is not this form.
#[derive(Default)]
pub(super) struct ColorGrant {
    declaration: bool,
    index: Option<usize>,
    appearance: Option<usize>,
    /// What can be chosen instead of a color: its name and the keyword's parameters.
    other: Option<(String, Value)>,
}

impl ColorGrant {
    pub(super) fn finish(self, duration: Value, mut effects: Vec<Value>) -> Option<Value> {
        let lasting = |effects: &[Value]| json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":effects});
        if self.index.is_none() && self.appearance.is_none() {
            return (!self.declaration).then(|| lasting(&effects));
        }
        let mut modes = Vec::new();
        if let (Some(i), Some((name, params))) = (self.index, &self.other) {
            effects[i]["modification"]["ability"]["params"] = params.clone();
            modes.push(json!({"id":name,"effect":[lasting(&effects)]}));
        }
        for (color, symbol) in [
            ("white", "W"),
            ("blue", "U"),
            ("black", "B"),
            ("red", "R"),
            ("green", "G"),
        ] {
            if let Some(i) = self.appearance {
                effects[i]["modification"]["colors"] = json!([symbol]);
            }
            if let Some(i) = self.index {
                effects[i]["modification"]["ability"]["params"] =
                    json!({"from":[{"pred":"HAS_COLOR","value":{"name":color}}]});
            }
            modes.push(json!({"id":color,"effect":[lasting(&effects)]}));
        }
        // The color is chosen on resolution (CR 608.2d): the spell isn't modal.
        Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
            {"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]}))
    }
}

/// The caller already checked name references in the original token
/// stream. Inside the quotes "this creature" refers to the new source.
/// A granted ability has a fresh identity and its own targets and costs.
/// An ability quoted inside a quoted ability is printed in single quotes. The apostrophes of
/// possessives stay: only the pair around the last sentence is a quotation.
fn inner_quote(text: &str) -> Option<String> {
    let (at, mark) = text
        .find(" with '")
        .map(|at| (at + 6, "'"))
        .or_else(|| text.find(" with \u{2018}").map(|at| (at + 6, "\u{2019}")))?;
    let (head, rest) = text.split_at(at);
    let mut body = rest.chars();
    body.next();
    let (body, tail) = body.as_str().rsplit_once(mark)?;
    (matches!(tail, "" | ".") && !body.contains(mark)).then(|| format!("{head}\"{body}\"{tail}"))
}

pub(super) fn quoted(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    printed: &str,
) -> Option<Vec<AbilityAST>> {
    let text = printed.strip_prefix('"')?.strip_suffix('"')?;
    if text.contains('"') {
        return None;
    }
    let inner = inner_quote(text);
    let text = inner.as_deref().unwrap_or(text);
    // CR 603.2. Each independently matching event is its own listener.
    // Shared trigger limits require a common key and cannot be split.
    if let Some((clause, body)) = text.split_once(", ")
        && !body.contains("this ability triggers")
        && !body.contains("this ability has resolved this turn")
        && let Some(heads) = super::trigger::disjoint_heads(clause)
    {
        return heads
            .iter()
            .enumerate()
            .map(|(i, head)| {
                let ability = super::semantic::compile(
                    vocab,
                    &format!("{id}e{i}"),
                    span,
                    None,
                    &format!("{head}, {body}"),
                    (None, None),
                )?;
                matches!(ability, AbilityAST::Triggered(_)).then_some(ability)
            })
            .collect::<Option<_>>()
            .and_then(|halves| super::trigger::one_decision(id, halves));
    }
    // CR 606.2. A granted loyalty ability can print the loyalty symbol
    // inside brackets. Only normalize that symbol, leaving its full
    // effect, targets and timing to the ordinary activated production.
    let normalized;
    let text = if let Some(start) = text.strip_prefix('[') {
        let (symbol, ability) = start.split_once("]: ")?;
        if !matches!(symbol, "0" | "-x")
            && !symbol
                .strip_prefix(['+', '-'])
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        normalized = format!("{symbol}: {ability}");
        normalized.as_str()
    } else {
        text
    };
    let parsed = if let Binding::Ability(keyword) = Binder::new(vocab).bind(text, id) {
        vec![AbilityAST::Keyword(keyword)]
    } else {
        super::activated::mana_choices(vocab, id, span, text).or_else(|| {
            super::semantic::compile(vocab, id, span, None, text, (None, None)).map(|a| vec![a])
        })?
    };
    (!parsed.is_empty() && parsed.iter().all(|a| !matches!(a, AbilityAST::Spell(_))))
        .then_some(parsed)
}

pub(super) fn grant(
    vocab: &RulesVocabulary,
    word: Pair<'_, Rule>,
    target: &Value,
    offset: usize,
    effects: &mut Vec<Value>,
    choice: &mut ColorGrant,
) -> Option<()> {
    let id = format!("grant.{offset}.{}", effects.len());
    if word.as_rule() == Rule::quoted_grant {
        for node in quoted(vocab, &id, (0, 0), word.as_str())? {
            let mut ability = serde_json::to_value(node).ok()?;
            ability.as_object_mut()?.remove("textSpan");
            effects.push(part(
                target,
                "6",
                json!({"op":"ADD_ABILITY","ability":ability}),
            ));
        }
        return Some(());
    }
    let ability = if word.as_rule() == Rule::color_grant {
        let bound = if word.as_str().ends_with("that color") {
            choice.appearance.is_some()
        } else if word.as_str().ends_with("the chosen color") {
            choice.declaration
        } else {
            !choice.declaration && choice.appearance.is_none()
        };
        if choice.index.is_some() || !bound {
            return None;
        }
        choice.index = Some(effects.len());
        let keyword = word.as_str().split_once(' ')?.0.to_ascii_uppercase();
        if let Some(other) = word.into_inner().next() {
            // "Protection from colorless or from the color of your choice".
            let printed = format!("{} from {}", keyword.to_ascii_lowercase(), other.as_str());
            let Binding::Ability(k) = Binder::new(vocab).bind(&printed, &id) else {
                return None;
            };
            let ability = serde_json::to_value(AbilityAST::Keyword(k)).ok()?;
            choice.other = Some((other.as_str().to_owned(), ability.get("params")?.clone()));
        }
        json!({"abilityId":id,"kind":"KEYWORD","keyword":keyword})
    } else if word.as_rule() == Rule::parameter_grant {
        let Binding::Ability(k) = Binder::new(vocab).bind(word.as_str(), &id) else {
            return None;
        };
        serde_json::to_value(AbilityAST::Keyword(k)).ok()?
    } else {
        let keyword = word.as_str().replace(' ', "_").to_ascii_uppercase();
        json!({"abilityId":id,"kind":"KEYWORD","keyword":keyword})
    };
    effects.push(part(
        target,
        "6",
        json!({"op":"ADD_ABILITY","ability":ability}),
    ));
    Some(())
}

fn pt(subject: &Value, printed: &str) -> Option<Value> {
    let (p, t) = printed
        .rsplit_once(' ')
        .map_or(printed, |(_, last)| last)
        .split_once('/')?;
    let stat = |text: &str| {
        if text == "x" {
            Some(json!({"MATH":{"op":"MUL","lhs":{"LITERAL":1},"rhs":"X"}}))
        } else {
            text.parse::<i32>().ok().map(Value::from)
        }
    };
    Some(part(
        subject,
        "7b",
        json!({"op":"SET_BASE_PT","power":stat(p)?,"toughness":stat(t)?}),
    ))
}

fn colors(pair: Pair<'_, Rule>, add: bool, subject: &Value) -> Option<Value> {
    let mut result = Vec::new();
    let mut colorless = false;
    for word in pair.into_inner() {
        let c = match word.as_str() {
            "white" => "W",
            "blue" => "U",
            "black" => "B",
            "red" => "R",
            "green" => "G",
            "colorless" => {
                colorless = true;
                continue;
            }
            _ => return None,
        };
        result.push(c);
    }
    if colorless && (add || !result.is_empty()) {
        return None;
    }
    let op = if add { "ADD_COLORS" } else { "SET_COLORS" };
    Some(part(subject, "5", json!({"op":op,"colors":result})))
}

// CR 205.1a-b. An artifact creature keeps its noncreature types.
// An explicit "still a land" or "in addition" retains all old types.
fn shape(
    vocab: &RulesVocabulary,
    pair: Pair<'_, Rule>,
    keep: bool,
    subject: &Value,
    effects: &mut Vec<Value>,
) -> Option<()> {
    let mut added = Vec::new();
    let mut subtypes = Vec::new();
    let combined = pair.as_str().replace("time keeper", "time_keeper");
    for word in combined.split_whitespace() {
        let kind = match word {
            "creature" | "creatures" => "Creature",
            "artifact" | "artifacts" => "Artifact",
            "land" | "lands" => "Land",
            "enchantment" | "enchantments" => "Enchantment",
            _ => {
                let name = selection::subtype(&word.replace('_', " "))?;
                if !vocab.is_subtype_of("Creature", name) {
                    return None;
                }
                subtypes.push(name);
                continue;
            }
        };
        if added.contains(&kind) {
            return None;
        }
        added.push(kind);
    }
    if added.is_empty() && subtypes.is_empty() {
        return None;
    }
    if !added.is_empty() && !subtypes.is_empty() && !added.contains(&"Creature") {
        return None;
    }
    let artifact = added.contains(&"Creature") && added.contains(&"Artifact");
    let mut m = json!({"op":if keep || artifact {"ADD_TYPES"} else {"SET_TYPES"}});
    if !added.is_empty() {
        m["cardTypes"] = json!(added);
    }
    if !subtypes.is_empty() && !keep && artifact {
        effects.push(part(subject, "4", m));
        m = json!({"op":"SET_TYPES"});
    }
    if !subtypes.is_empty() || !added.is_empty() && !keep && !artifact {
        m["subtypes"] = json!(subtypes);
    }
    effects.push(part(subject, "4", m));
    Some(())
}

impl Targets {
    // CR 608.2d, 700.2. These alternatives share one announced target.
    // As for "tap or untap", keep this instruction within the resolution
    // body rather than listing spell modes with separate target slots.
    pub(super) fn resolution_options(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let first = parts.next()?;
        let mut choices = Vec::new();
        match first.as_rule() {
            Rule::token_options => {
                for option in first.into_inner() {
                    let mut words = option.into_inner();
                    let count = super::semantic::literal(words.next()?)?;
                    let kind = words.next()?.as_str();
                    choices.push((kind, super::tokens::predefined(vocab, kind, true, &count)?));
                }
            }
            Rule::counter_options => {
                let mut options = first.into_inner().peekable();
                let common = options.next_if(|part| part.as_rule() == Rule::quantity);
                let recipient = options.next_back()?;
                let object = self.singular_source(recipient.as_str())?;
                for option in options {
                    let label = option.as_str();
                    let (count, kind) = if let Some(n) = common.clone() {
                        (n, option)
                    } else {
                        let mut fields = option.into_inner();
                        (fields.next()?, fields.next()?)
                    };
                    let n = super::semantic::literal(count)?;
                    choices.push((label,json!({"op":"PUT_COUNTERS","kind":kind.as_str(),"objects":object,"count":n})));
                }
            }
            _ => {
                let object = self.singular_source(first.as_str())?;
                let alternatives = parts.next()?;
                let remove = alternatives.as_str().contains(" loses ");
                let duration = modal::duration(parts.next()?)?;
                let stats = |pair: Pair<'_, Rule>| {
                    let mut values = pair.into_inner();
                    let (power, toughness) = super::amounts::boost_for(
                        self.one_object(&object),
                        values.next()?,
                        values.next()?,
                        values.next(),
                        None,
                    )?;
                    Some(part(
                        &object,
                        "7c",
                        json!({"op":"MODIFY_PT","power":power,"toughness":toughness}),
                    ))
                };
                let mut shared = Vec::new();
                for option in alternatives.into_inner() {
                    let label = option.as_str();
                    let mut effects = shared.clone();
                    match option.as_rule() {
                        Rule::stats => {
                            shared.push(stats(option)?);
                            continue;
                        }
                        Rule::stat_option => effects.push(stats(option)?),
                        Rule::static_keyword if remove => {
                            let keyword = label.replace(' ', "_").to_ascii_uppercase();
                            effects.push(part(&object,"6",json!({"op":"REMOVE_KEYWORD","keyword":keyword,"allInstances":true})));
                        }
                        Rule::static_keyword => {
                            let offset = option.as_span().start();
                            grant(
                                vocab,
                                option,
                                &object,
                                offset,
                                &mut effects,
                                &mut ColorGrant::default(),
                            )?;
                        }
                        _ => return None,
                    }
                    choices.push((label,json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":effects,"duration":duration})));
                }
            }
        }
        let mut modes = Vec::new();
        for (label, action) in choices {
            if modes.iter().any(|m: &Value| m["id"] == label) {
                return None;
            }
            modes.push(json!({"id":label,"effect":[action]}));
        }
        Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
            {"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]}))
    }

    pub(super) fn exile_grant(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let offset = pair.as_span().start();
        let mut fields = pair.into_inner();
        let subject = self.reference(fields.next()?.as_str())?;
        let mut effects = vec![];
        let mut choice = ColorGrant::default();
        for word in fields.next()?.into_inner() {
            grant(vocab, word, &subject, offset, &mut effects, &mut choice)?;
        }
        if effects.is_empty() {
            return None;
        }
        for e in &mut effects {
            if e["modification"]["op"] != "ADD_ABILITY" {
                return None;
            }
            e["modification"]["untilSourceCastFromExile"] = json!(true);
        }
        let mut result = vec![choice.finish(json!({"kind":"PERMANENT"}), effects)?];
        if fields.next().is_some() {
            result.push(json!({"op":"PLAY_PERMISSION_GRANT",
                "objects":{"pred":"SAME_AS","ref":"SELF","zones":["EXILE"]},
                "who":{"ref":"CONTROLLER"},"duration":{"kind":"PERMANENT"},"alsoAs":"CAST_ONLY"}));
        }
        Some(result)
    }

    // CR 116.2c, 303.4, 611.2c, 613.1. Keep all shape changes in
    // one continuous effect. Attaching is a subsequent instruction.
    pub(super) fn reversible_form(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
        id: &str,
    ) -> Option<Vec<Value>> {
        use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
        let mut fields = pair.clone().into_inner();
        let subject = self.reference(fields.next()?.as_str())?;
        let change = fields.next()?;
        let mut remove = json!({"op":"REMOVE_ABILITY","abilityId":id});
        if let Some(end) = fields.next() {
            let mana =
                ManaCostDSL::parse(&end.into_inner().next()?.as_str().to_ascii_uppercase()).ok()?;
            if mana.symbols().is_empty()
                || mana
                    .symbols()
                    .iter()
                    .any(|s| matches!(s, ManaSymbol::Variable(_)))
            {
                return None;
            }
            remove["endCost"] = json!(mana);
        }
        let mut attach = None;
        let mut effect = if change.as_rule() == Rule::aura_form {
            let mut fields = change.into_inner();
            let noun = fields.next()?.as_str();
            let allowed = selection::live_filter(noun, false)?;
            let target = fields.next()?.as_str();
            if target.strip_prefix("target ")? != noun {
                return None;
            }
            let to = self.reference(target)?;
            attach = Some(json!({"op":"ATTACH","objects":subject,"to":to}));
            json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"},"effects":[
                part(&subject,"4",json!({"op":"SET_TYPES","cardTypes":["Enchantment"],"subtypes":["Aura"]})),
                part(&subject,"6",json!({"op":"ADD_KEYWORD","keyword":"ENCHANT","params":{"object":allowed}}))
            ]})
        } else {
            self.temporary_form(vocab, pair)?
        };
        effect
            .get_mut("effects")?
            .as_array_mut()?
            .push(part(&subject, "6", remove));
        let mut result = vec![effect];
        result.extend(attach);
        Some(result)
    }

    pub(super) fn temporary_form(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let reversible = pair.as_rule() == Rule::reversible_form;
        let offset = pair.as_span().start();
        let mut clauses = pair.into_inner().peekable();
        let declared = clauses.next_if(|p| p.as_rule() == Rule::type_declaration);
        let mut choice = ColorGrant {
            declaration: clauses
                .next_if(|p| p.as_rule() == Rule::color_declaration)
                .is_some(),
            index: None,
            appearance: None,
            other: None,
        };
        let retained = clauses.clone().any(|p| p.as_rule() == Rule::still_type);
        let mut duration = if let Some(d) = clauses.next_if(|p| p.as_rule() == Rule::duration) {
            Some(modal::duration(d)?)
        } else {
            None
        };
        let target = clauses.next()?;
        let other = clauses
            .next_if(|p| p.as_rule() == Rule::other_than_source)
            .is_some();
        let subject = if target.as_rule() == Rule::spell_permanent {
            self.spell_or_permanent(target.as_str())?
        } else if target.as_rule() == Rule::target_controlled_change {
            if other {
                return None;
            }
            self.target_controlled_change(target.as_str())?
        } else if target.as_rule() == Rule::creature_group {
            let name = target.as_str();
            // CR 303.4m. A singular enchanted subtype identifies the
            // attachment. A plural group still uses its live selector.
            if !other
                && name.strip_prefix("enchanted ").is_some_and(|noun| {
                    vocab.subtype_groups.iter().any(|group| {
                        group
                            .subtypes
                            .iter()
                            .any(|ty| ty.eq_ignore_ascii_case(noun))
                    })
                })
            {
                json!({"ref":"ENCHANTED"})
            } else {
                selection::live_filter(name.strip_prefix("all ").unwrap_or(name), other)?
            }
        } else if other {
            self.reference(&format!("another {}", target.as_str()))?
        } else {
            self.reference(target.as_str())?
        };
        let mut effects = Vec::new();
        let mut became = false;
        let mut lasting = false;
        for clause in clauses {
            match clause.as_rule() {
                Rule::duration if duration.is_none() => duration = Some(modal::duration(clause)?),
                Rule::still_type if became => (),
                Rule::quantity_base => effects.push(part(
                    &subject,
                    "7b",
                    json!({"op":"SET_BASE_PT","power":"X","toughness":"X"}),
                )),
                Rule::set_stats => effects.push(pt(&subject, clause.as_str())?),
                Rule::single_stat => effects.push(super::statics::single_stat(&subject, clause)?),
                Rule::strip_abilities => {
                    effects.push(part(&subject, "6", json!({"op":"REMOVE_ALL_ABILITIES"})))
                }
                Rule::form_boost => {
                    let mut changes = clause.into_inner();
                    let (power, toughness) = super::amounts::boost_for(
                        self.one_object(&subject),
                        changes.next()?,
                        changes.next()?,
                        changes.next(),
                        None,
                    )?;
                    effects.push(part(
                        &subject,
                        "7c",
                        json!({"op":"MODIFY_PT","power":power,"toughness":toughness}),
                    ));
                }
                Rule::forbid_keyword => {
                    effects.push(super::statics::forbid_keyword(&subject, clause)?)
                }
                Rule::strip_keyword => {
                    for key in clause.into_inner() {
                        let keyword = super::statics::remove_keyword_id(key);
                        effects.push(part(
                            &subject,
                            "6",
                            json!({"op":"REMOVE_KEYWORD","keyword":keyword,"allInstances":true}),
                        ));
                    }
                }
                Rule::grants | Rule::temp_has => {
                    for item in clause.into_inner() {
                        grant(vocab, item, &subject, offset, &mut effects, &mut choice)?;
                    }
                }
                Rule::paid_end if reversible => (),
                Rule::fixed_color if !became => {
                    became = true;
                    lasting = true;
                    let add = clause.as_str().contains(" in addition ");
                    if clause.as_str().contains("all colors") {
                        if add {
                            return None;
                        }
                        effects.push(part(
                            &subject,
                            "5",
                            json!({"op":"SET_COLORS","colors":["W","U","B","R","G"]}),
                        ));
                    } else {
                        effects.push(colors(clause.into_inner().next()?, add, &subject)?);
                    }
                }
                Rule::declared_type_change if !became => {
                    became = true;
                    lasting = true;
                    let declaration = declared.clone()?;
                    let op = if declaration.as_str().contains("basic land type") {
                        "CHOOSE_BASIC_LAND_TYPE"
                    } else {
                        "CHOOSE_CREATURE_TYPE"
                    };
                    let mut change =
                        json!({"op":op,"keep":clause.as_str().contains(" in addition ")});
                    if let Some(word) = declaration.into_inner().next() {
                        let name = selection::subtype(word.as_str())?;
                        if !vocab.is_subtype_of("Creature", name) {
                            return None;
                        }
                        change["except"] = json!(name);
                    }
                    effects.push(part(&subject, "4", change));
                }
                Rule::form_appearance => {
                    let add = clause.as_str().contains(" in addition ");
                    effects.push(colors(clause.into_inner().next()?, add, &subject)?);
                }
                Rule::land_setting if !became => {
                    became = true;
                    lasting = true;
                    let keep = clause.as_str().contains(" in addition ");
                    let names = clause
                        .into_inner()
                        .map(|token| selection::subtype(token.as_str()))
                        .collect::<Option<Vec<_>>>()?;
                    if names
                        .iter()
                        .enumerate()
                        .any(|(i, name)| names[..i].contains(name))
                    {
                        return None;
                    }
                    let modification = match names.len() {
                        0 => json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":keep}),
                        1 => json!({"op":if keep {"ADD_TYPES"}else{"SET_TYPES"},"subtypes":names}),
                        _ => json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":keep,"options":names}),
                    };
                    effects.push(part(&subject, "4", modification));
                }
                Rule::type_setting if !became => {
                    became = true;
                    lasting = true;
                    let keep = clause.as_str().ends_with(" other types");
                    effects.push(part(
                        &subject,
                        "4",
                        json!({"op":"CHOOSE_CREATURE_TYPE","keep":keep}),
                    ));
                }
                Rule::color_setting if !became && choice.index.is_none() => {
                    if choice.declaration != clause.as_str().ends_with("the chosen color") {
                        return None;
                    }
                    became = true;
                    choice.appearance = Some(effects.len());
                    effects.push(part(&subject, "5", json!({"op":"SET_COLORS"})));
                }
                Rule::become_form if !became => {
                    became = true;
                    let fields = clause.into_inner();
                    let preserve = fields
                        .clone()
                        .find(|p| p.as_rule() == Rule::preserve_form)
                        .map_or("", |p| p.as_str());
                    if fields
                        .clone()
                        .filter(|p| p.as_rule() == Rule::form_pt)
                        .count()
                        > 1
                    {
                        return None;
                    }
                    let still_land = preserve.contains(" still ");
                    // CR 611.2a. A resolving effect without a stated
                    // duration lasts for the rest of the game.
                    lasting = true;
                    for item in fields {
                        match item.as_rule() {
                            Rule::form_pt => effects.push(pt(&subject, item.as_str())?),
                            Rule::form_types => shape(
                                vocab,
                                item,
                                retained || still_land || preserve.contains("types"),
                                &subject,
                                &mut effects,
                            )?,
                            Rule::temp_colors => {
                                effects.push(colors(item, preserve.contains("colors"), &subject)?)
                            }
                            Rule::form_grants => {
                                for grant_word in item.into_inner() {
                                    grant(
                                        vocab,
                                        grant_word,
                                        &subject,
                                        offset,
                                        &mut effects,
                                        &mut choice,
                                    )?;
                                }
                            }
                            Rule::preserve_form => (),
                            _ => return None,
                        }
                    }
                }
                _ => return None,
            }
        }
        if effects.is_empty() {
            return None;
        }
        if reversible {
            duration = Some(json!({"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}));
        }
        if duration.is_none() && (choice.appearance.is_some() || lasting) {
            duration = Some(json!({"kind":"PERMANENT"}));
        }
        choice.finish(duration?, effects)
    }
}

#[cfg(test)]
mod choice_tests {
    use super::super::tests::{reject, snapshot};

    /// REQ-ING-006, REQ-DSL-008. CR 205.1, 305.7, 608.2d.
    #[test]
    fn req_ing_006_land_subtype_domains_and_animation_riders() {
        for (line, op, named) in [
            (
                "{4}: Target land becomes a Swamp until end of turn.",
                "SET_TYPES",
                true,
            ),
            (
                "Target land becomes a Mountain in addition to its other types.",
                "ADD_TYPES",
                true,
            ),
            (
                "When Synthetic Probe enters, target land becomes the basic land type of your choice until end of turn.",
                "CHOOSE_BASIC_LAND_TYPE",
                false,
            ),
            (
                "Target land becomes a Forest or a Mountain until end of turn.",
                "CHOOSE_BASIC_LAND_TYPE",
                false,
            ),
        ] {
            let ast = snapshot(line);
            let effect = &ast["effect"][0]["effects"][0];
            assert_eq!(effect["layer"], "4", "{ast}");
            assert_eq!(effect["modification"]["op"], op, "{ast}");
            assert_eq!(effect["modification"]["subtypes"].is_array(), named);
            if line.contains(" or ") {
                assert_eq!(
                    effect["modification"]["options"],
                    serde_json::json!(["Forest", "Mountain"])
                );
            }
        }
        for line in [
            "Target land becomes a 3/5 Beast creature that's still a land.",
            "Lands you control become 3/5 Beast creatures that are still lands until end of turn.",
            "Target land becomes a 3/5 Beast creature. It's still a land.",
        ] {
            let a = snapshot(line);
            let effect = &a["effect"][0];
            let change = effect["effects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["layer"] == "4")
                .unwrap();
            assert_eq!(change["modification"]["op"], "ADD_TYPES", "{a}");
            assert_eq!(
                effect["duration"]["kind"],
                if line.contains("until") {
                    "UNTIL_END_OF_TURN"
                } else {
                    "PERMANENT"
                }
            );
        }
        reject(&[
            "Target land becomes a Forest or a Forest until end of turn.",
            "Target land becomes the basic land type of their choice.",
        ]);
    }

    /// REQ-ING-009. CR 608.2d, 700.2. One choice after one shared
    /// target, including when all outcomes share an additional effect.
    #[test]
    fn req_ing_009_resolution_options_keep_targets_and_common_changes() {
        let variants = |line: &str| {
            let a = snapshot(line);
            assert_eq!(a["effect"][0]["op"], "REPEAT", "{a}");
            assert!(a.get("modes").is_none());
            let choice = &a["effect"][0]["body"][0];
            assert_eq!(choice["op"], "CHOOSE_MODE");
            assert_eq!(choice["chooser"]["ref"], "CONTROLLER");
            assert_eq!(choice["min"], 1);
            assert_eq!(choice["max"], 1);
            choice["modes"].as_array().unwrap().clone()
        };
        let line = "Target creature gets +2/+4 and gains your choice of haste, reach, or double strike until end of turn.";
        let outcomes = variants(line);
        assert_eq!(snapshot(line)["targets"].as_array().unwrap().len(), 1);
        assert_eq!(outcomes.len(), 3);
        for (m, kw) in outcomes.iter().zip(["HASTE", "REACH", "DOUBLE_STRIKE"]) {
            let effects = &m["effect"][0]["effects"];
            assert_eq!(effects[0]["modification"]["power"], 2);
            assert_eq!(effects[1]["modification"]["ability"]["keyword"], kw);
            assert_eq!(effects[1]["affected"]["slot"], 0);
        }
        let lose = variants(
            "Enchanted creature loses your choice of trample or flying until end of combat.",
        );
        assert_eq!(
            lose[1]["effect"][0]["effects"][0]["modification"]["op"],
            "REMOVE_KEYWORD"
        );
        let stats = variants("{3}: Synthetic Probe gets +4/-2 or -2/+4 until end of turn.");
        assert_eq!(
            stats[1]["effect"][0]["effects"][0]["modification"]["power"],
            -2
        );
        let counters =
            variants("Put your choice of a +1/+1, menace, or reach counter on target creature.");
        assert_eq!(counters[2]["effect"][0]["kind"], "reach");
        let individual = variants(
            "Put your choice of a charge counter or three time counters on target artifact.",
        );
        assert_eq!(individual[1]["effect"][0]["count"]["LITERAL"], 3);
        let tokens = variants(
            "Create your choice of a Food token, two Clue tokens, or three Treasure tokens.",
        );
        assert_eq!(tokens[1]["effect"][0]["count"]["LITERAL"], 2);
        reject(&[
            "Target creature gains your choice of flying or flying until end of turn.",
            "Target creature gets +3/-2 or +2/+4 until the game ends.",
            "Create your choice of a Food token or a nonsense token.",
        ]);
    }

    /// REQ-ING-009. CR 608.2c, 611.2a. Follow the same object.
    #[test]
    fn req_ing_009_follow_an_animated_source() {
        for (subject, expected) in [
            ("Synthetic Probe", "SELF"),
            ("Equipped creature", "EQUIPPED"),
            ("Enchanted creature", "ENCHANTED"),
        ] {
            let a = snapshot(&format!(
                "{{5}}: {subject} becomes a 4/6 artifact creature. Put three +1/+1 counters on it."
            ));
            assert_eq!(a["effect"][1]["objects"]["ref"], expected, "{a}");
            assert!(a.get("targets").is_none(), "{a}");
        }
    }

    /// REQ-ING-006, REQ-DSL-008. CR 205.3m, 608.2d, 611.2a.
    #[test]
    fn req_ing_006_restricted_type_and_fixed_color_domains() {
        for (line, op, except) in [
            (
                "{5}: Choose a creature type other than Wizard. Target creature becomes that type until your next turn.",
                "CHOOSE_CREATURE_TYPE",
                Some("Wizard"),
            ),
            (
                "Choose a basic land type. Each land you control becomes that type until end of turn.",
                "CHOOSE_BASIC_LAND_TYPE",
                None,
            ),
            (
                "Choose a creature type. Each creature becomes that type in addition to its other types.",
                "CHOOSE_CREATURE_TYPE",
                None,
            ),
        ] {
            let a = snapshot(line);
            let m = &a["effect"][0]["effects"][0]["modification"];
            assert_eq!(m["op"], op, "{a}");
            assert_eq!(m.get("except").and_then(|v| v.as_str()), except);
            assert_eq!(m["keep"], line.contains("in addition"));
        }
        for line in [
            "Target permanent becomes all colors until your next turn.",
            "Until end of turn, target permanent becomes all colors.",
        ] {
            let a = snapshot(line);
            let m = &a["effect"][0]["effects"][0]["modification"];
            assert_eq!(m["op"], "SET_COLORS");
            assert_eq!(m["colors"], serde_json::json!(["W", "U", "B", "R", "G"]));
        }
        let a = snapshot("{4}: Synthetic Probe becomes a 7/8 artifact creature.");
        assert_eq!(a["effect"][0]["duration"]["kind"], "PERMANENT");
        reject(&[
            "Choose a creature type other than Island. Target creature becomes that type until end of turn.",
            "Target creature becomes that type until end of turn.",
            "Choose a basic land type. Target land becomes the creature type of your choice.",
            "Target creature becomes colorless and red until end of turn.",
        ]);
    }

    /// REQ-ING-006, REQ-DSL-008. CR 205.1a-b, 608.2d.
    #[test]
    fn req_ing_006_choosing_a_creature_type_preserves_other_groups() {
        for (line, keep, duration) in [
            (
                "{2}: Synthetic Probe becomes the creature type of your choice until end of turn.",
                false,
                "UNTIL_END_OF_TURN",
            ),
            (
                "Target creature becomes the creature type of your choice in addition to its other types until end of turn.",
                true,
                "UNTIL_END_OF_TURN",
            ),
            (
                "When Synthetic Probe enters, it becomes the creature type of your choice.",
                false,
                "PERMANENT",
            ),
        ] {
            let a = snapshot(line);
            let effect = &a["effect"][0];
            assert_eq!(effect["duration"]["kind"], duration, "{a}");
            assert_eq!(effect["effects"][0]["layer"], "4");
            assert_eq!(
                effect["effects"][0]["modification"]["op"],
                "CHOOSE_CREATURE_TYPE"
            );
            assert_eq!(effect["effects"][0]["modification"]["keep"], keep);
        }
        reject(&[
            "Target creature becomes the creature type of your opponent's choice until end of turn.",
            "Target creature becomes the creature type of your choice in addition to its other colors until end of turn.",
        ]);
    }

    /// REQ-ING-006, REQ-ING-009. CR 105.4, 608.2d, 613.1e-f.
    #[test]
    fn req_ing_009_appearance_is_one_resolution_choice() {
        for line in [
            "{2}: Synthetic Probe becomes the color of your choice until end of turn.",
            "Any number of target creatures become the color of your choice until end of turn.",
            "Target permanent you control becomes the color of your choice.",
        ] {
            let a = snapshot(line);
            assert_eq!(a["effect"][0]["op"], "REPEAT", "{a}");
            let choose = &a["effect"][0]["body"][0];
            assert_eq!(choose["op"], "CHOOSE_MODE", "{a}");
            assert_eq!(choose["modes"].as_array().unwrap().len(), 5);
            let change = &choose["modes"][1]["effect"][0];
            assert_eq!(
                change["duration"]["kind"],
                if line.ends_with("turn.") {
                    "UNTIL_END_OF_TURN"
                } else {
                    "PERMANENT"
                }
            );
            assert_eq!(change["effects"][0]["modification"]["op"], "SET_COLORS");
            assert_eq!(change["effects"][0]["modification"]["colors"][0], "U");
        }
        let a = snapshot(
            "Until end of turn, target creature becomes the color of your choice and gains hexproof from that color.",
        );
        let effects = &a["effect"][0]["body"][0]["modes"][2]["effect"][0]["effects"];
        assert_eq!(effects[0]["modification"]["colors"][0], "B");
        assert_eq!(
            effects[1]["modification"]["ability"]["params"]["from"][0]["value"]["name"],
            "black"
        );
        reject(&[
            "Target creature gains hexproof from that color until end of turn.",
            "Target creature becomes the chosen color until end of turn.",
            "Target creature becomes the color of your choice and gains protection from a color of your choice until end of turn.",
            "Target creature becomes two colors of your choice until end of turn.",
        ]);
    }
}
