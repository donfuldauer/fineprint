// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Token creation, including entry state, copies and abilities printed in quotes.
use super::semantic::{Rule, Targets, quantity};
use crate::keywords::{Binder, Binding};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::iterators::{Pair, Pairs};
use serde_json::{Value, json};

fn inline(vocab: &RulesVocabulary, token: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = token.into_inner();
    let types = parts.next_back()?;
    if types.as_rule() != Rule::token_card_types {
        return None;
    }
    let kinds = types
        .as_str()
        .split(' ')
        .map(|word| {
            vocab
                .card_types
                .iter()
                .find(|name| name.eq_ignore_ascii_case(word))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut inline = json!({"cardTypes":kinds});
    let mut parts = parts.peekable();
    if parts
        .next_if(|p| p.as_rule() == Rule::token_legendary)
        .is_some()
    {
        inline["supertypes"] = json!(["Legendary"]);
    }
    if kinds.iter().any(|t| t.as_str() == "Creature") {
        for key in ["power", "toughness"] {
            // CR 604.3. Without numbers, an ability of the token has to define them.
            let Some(operand) = parts.next_if(|p| p.as_rule() == Rule::number) else {
                inline[key] = json!(0);
                inline["undefined"] = json!(true);
                continue;
            };
            let operand = operand.as_str();
            inline[key] = if operand == "x" {
                json!("X")
            } else {
                json!(quantity(operand)?)
            };
        }
    }
    let mut colors = Vec::new();
    let mut subtypes = Vec::new();
    let mut colorless = false;
    for part in parts {
        match part.as_rule() {
            Rule::color if part.as_str() == "colorless" && colors.is_empty() && !colorless => {
                colorless = true
            }
            Rule::color
                if part.as_str() != "colorless"
                    && !colorless
                    && !colors.contains(&part.as_str()) =>
            {
                colors.push(part.as_str())
            }
            Rule::token_subtype => {
                let subtype = kinds
                    .iter()
                    .flat_map(|kind| vocab.subtypes_of(kind))
                    .find(|s| s.eq_ignore_ascii_case(part.as_str().trim_end()))?;
                subtypes.push(subtype);
            }
            _ => return None,
        }
    }
    if colorless || !colors.is_empty() {
        inline["colors"] = json!(colors);
    }
    if !subtypes.is_empty() {
        inline["subtypes"] = json!(subtypes);
    }
    Some(inline)
}

// Materialize a single-face predefined token when adding entry modifiers.
// Preserve its name and all of the vocabulary's rules and characteristics.
pub(super) fn predefined(
    vocab: &RulesVocabulary,
    word: &str,
    simple: bool,
    count: &Value,
) -> Option<Value> {
    let item = vocab
        .predefined_tokens
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(word))?;
    if simple {
        return Some(json!({"op":"CREATE_PREDEFINED_TOKEN","kind":item.name,"count":count}));
    }
    let [face] = item.faces.as_slice() else {
        return None;
    };
    let mut source = json!({"name":face.name,"colors":face.colors,"cardTypes":face.card_types,
        "supertypes":face.supertypes,"subtypes":face.subtypes,"abilities":face.abilities});
    if let Some(n) = face.power {
        source["power"] = json!(n);
    }
    if let Some(n) = face.toughness {
        source["toughness"] = json!(n);
    }
    Some(json!({"op":"CREATE_TOKEN","inline":source,"count":count}))
}

/// CR 604.3, 613.4a. Whether an ability defines both the power and the toughness of its object.
fn defines_body(ability: &Value) -> bool {
    ability["effects"].as_array().is_some_and(|all| {
        all.iter().any(|e| {
            e["isCDA"] == true && e["layer"] == "7a" && e["modification"]["op"] == "SET_BASE_PT"
        })
    })
}

fn abilities(vocab: &RulesVocabulary, source: &mut Value, list: Pair<'_, Rule>) -> Option<()> {
    let copied = list.as_rule() == Rule::token_copy_grant;
    let mut typed = Vec::new();
    let mut words = source
        .get("abilities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (i, part) in list.into_inner().enumerate() {
        let id = if copied {
            format!("copygrant{i}")
        } else {
            format!("inline{i}")
        };
        let body = part.as_str().trim_matches('"');
        let nodes = if !copied && body.starts_with("~'s power and toughness are each equal to ") {
            let star = Some("*");
            vec![super::semantic::compile(
                vocab,
                &id,
                (0, 0),
                None,
                body,
                (star, star),
            )?]
        } else if part.as_rule() == Rule::quoted_token {
            super::forms::quoted(vocab, &id, (0, 0), part.as_str())?
        } else {
            let Binding::Ability(instance) = Binder::new(vocab).bind(part.as_str(), &id) else {
                return None;
            };
            if !copied && instance.params.as_ref().is_none_or(|p| p.is_empty()) {
                words.push(json!(part.as_str()));
                continue;
            }
            vec![AbilityAST::Keyword(instance)]
        };
        for node in nodes {
            if matches!(node, AbilityAST::Spell(_)) {
                return None;
            }
            let mut value = serde_json::to_value(node).ok()?;
            // The token owns a fresh face. Positions in its creator's text
            // cannot be reused as indexes in this token's empty text stream.
            value.as_object_mut()?.remove("textSpan");
            typed.push(value);
        }
    }
    if !words.is_empty() {
        source["abilities"] = Value::Array(words);
    }
    if !typed.is_empty() {
        source["compiledAbilities"] = Value::Array(typed);
    }
    Some(())
}

// CR 707.9. These changes belong to the copiable values. No continuous
// effect on the new permanent can substitute for these exceptions.
fn copy_token(
    targets: &mut Targets,
    vocab: &RulesVocabulary,
    token: Pair<'_, Rule>,
    prefix: Option<Pair<'_, Rule>>,
) -> Option<Value> {
    let mut fields = token.into_inner();
    let source = fields.next()?;
    let of = if let Some(each) = prefix {
        // CR 608.2c. The operation copies the whole set in one batch. A
        // singular pronoun here refers to the respective object in that set.
        let group = each.into_inner().next()?;
        let mut count = super::statics::collection(group.as_str())?;
        let filter = count.get_mut("COUNT")?.take();
        let permanent =
            filter["zones"] == json!(["BATTLEFIELD"]) && source.as_str() == "that permanent";
        if source.as_str() != "it" && !permanent {
            let kind = source.as_str().strip_prefix("that ")?;
            if !group.as_str().split_whitespace().any(|word| word == kind)
                || group.as_str().contains(" or ")
                || group.as_str().contains(" and/or ")
            {
                return None;
            }
        }
        if filter["zones"] != json!(["BATTLEFIELD"]) && filter["zones"] != json!(["GRAVEYARD"]) {
            return None;
        }
        filter
    } else if targets.recent_moved && source.as_str().starts_with("that ") {
        // CR 608.2h. A departed permanent is copied as it last existed
        // on the battlefield. Never substitute the card in its new zone.
        let noun = source.as_str().strip_prefix("that ")?;
        if noun == "card" {
            return None;
        }
        targets.prior_relation(noun)?
    } else {
        targets.reference(source.as_str())?
    };
    let source_noun = source.as_str();
    let mut op = json!({"op":"CREATE_COPY_TOKEN","of":of});
    let mut seen = std::collections::HashSet::new();
    for change in fields {
        if !seen.insert(change.as_rule()) {
            return None;
        }
        match change.as_rule() {
            Rule::token_legend_copy => {
                if seen.contains(&Rule::token_nonlegendary) {
                    return None;
                }
                op["except"]["addSupertypes"] = json!(["Legendary"]);
            }
            Rule::token_nonlegendary => {
                if seen.contains(&Rule::token_legend_copy) {
                    return None;
                }
                op["except"]["removeSupertypes"] = json!(["Legendary"]);
            }
            Rule::token_no_cost => op["except"]["noManaCost"] = json!(true),
            Rule::token_copy_grant => abilities(vocab, &mut op["except"], change)?,
            Rule::copy_token_traits => {
                for part in change.into_inner() {
                    match part.as_rule() {
                        Rule::token_copy_stats => {
                            let (p, t) = part.as_str().split_once('/')?;
                            op["except"]["power"] = json!(quantity(p)?);
                            op["except"]["toughness"] = json!(quantity(t)?);
                        }
                        Rule::token_copy_add => {
                            let mut card_types = Vec::new();
                            let mut subtypes = Vec::new();
                            for word in part.into_inner().next()?.as_str().split_whitespace() {
                                if let Some(name) = vocab
                                    .card_types
                                    .iter()
                                    .find(|name| name.eq_ignore_ascii_case(word))
                                {
                                    if !matches!(
                                        word,
                                        "creature" | "artifact" | "enchantment" | "land"
                                    ) {
                                        return None;
                                    }
                                    card_types.push(name);
                                } else {
                                    subtypes.push(super::selection::subtype(word)?);
                                }
                            }
                            if !card_types.is_empty() {
                                op["except"]["addCardTypes"] = json!(card_types);
                            }
                            if !subtypes.is_empty() {
                                op["except"]["addSubtypes"] = json!(subtypes);
                            }
                        }
                        Rule::token_copy_become => {
                            // CR 707.9b. The colour and the creature type replace the copied
                            // ones; only a creature has a creature type to replace.
                            let target = targets.slots.first().map(Value::to_string);
                            if !source_noun.contains("creature")
                                && (targets.slots.len() != 1
                                    || !target.is_some_and(|slot| {
                                        slot.contains("IS_CREATURE")
                                            || slot.contains(r#""name":"Creature""#)
                                    }))
                            {
                                return None;
                            }
                            let kept = part.as_str().ends_with(" other types");
                            let mut words = part.as_str().split_whitespace();
                            let color = words.next()?;
                            let kind = super::selection::subtype(words.next()?)?;
                            op["except"]["colors"] = if color == "colorless" {
                                json!([])
                            } else {
                                json!([color])
                            };
                            op["except"][if kept { "addSubtypes" } else { "subtypes" }] =
                                json!([kind]);
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    Some(op)
}

pub(super) fn create(
    targets: &mut Targets,
    vocab: &RulesVocabulary,
    mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
) -> Option<Value> {
    let prefix = parts.next_if(|p| p.as_rule() == Rule::token_each);
    let joint = parts.next_if(|p| p.as_rule() == Rule::joint_creator);
    let creator = if let Some(both) = joint.as_ref() {
        let other = both
            .as_str()
            .strip_prefix("you and ")?
            .strip_suffix(" each create ")?;
        Some(targets.reference(other)?)
    } else if let Some(player) = parts.next_if(|p| p.as_rule() == Rule::player) {
        Some(targets.reference(player.as_str())?)
    } else {
        None
    };
    let amount = parts.next()?;
    let mut name = None;
    // Read a trailing value in the caller's reference scope, before a
    // token's copy source or attachment can change the antecedent of "it".
    let variable = amount.as_rule() == Rule::token_variable;
    let fractional = amount.as_rule() == Rule::fractional_x;
    let count = if fractional {
        super::amounts::rounded(amount.as_str(), parts.clone().last()?.as_str(), json!("X"))?
    } else if variable {
        if prefix.is_some() {
            return None;
        }
        targets.expression(parts.clone().last()?, None)?
    } else if amount.as_rule() == Rule::token_matching {
        // The replacement multiplies this template by the matching
        // cohort after any earlier replacements (CR 616.1).
        json!({"LITERAL":1})
    } else if amount.as_rule() == Rule::token_preamble {
        name = Some(format!("~create {}", amount.into_inner().next()?.as_str()));
        json!({"LITERAL":1})
    } else {
        targets.expression(amount, None)?
    };
    let before = parts.next_if(|p| p.as_rule() == Rule::entry_status);
    let token = parts.next()?;
    let first = parts.next_if(|p| p.as_rule() == Rule::token_named);
    let grants = parts.next_if(|p| p.as_rule() == Rule::token_abilities);
    let last = parts.next_if(|p| p.as_rule() == Rule::token_named);
    if let Some(named) = first.as_ref().or(last.as_ref()) {
        if name.is_some() || first.is_some() && last.is_some() {
            return None;
        }
        name = Some(format!(
            "~named {}",
            named.clone().into_inner().next()?.as_str()
        ));
    }
    if name.is_some() && token.as_rule() != Rule::inline {
        return None;
    }
    let after =
        parts.next_if(|p| matches!(p.as_rule(), Rule::attack_status | Rule::copy_attack_status));
    let attached = parts.next_if(|p| p.as_rule() == Rule::role_attachment);
    let recipient = parts.next_if(|p| p.as_rule() == Rule::token_recipient);
    if variable {
        parts.next()?;
    }
    if fractional {
        parts.next_if(|p| p.as_rule() == Rule::fractional_suffix)?;
    }
    let suffix = parts.next_if(|p| p.as_rule() == Rule::multiplier);
    if before.is_some() && after.is_some()
        || parts.next().is_some()
        || prefix.is_some() && (suffix.is_some() || attached.is_some() || creator.is_some())
    {
        return None;
    }
    let count = if token.as_rule() == Rule::token_copy {
        if suffix.is_some() {
            return None;
        }
        count
    } else {
        super::amounts::per(count, prefix.clone().or(suffix))?
    };
    let state = before.or(after);
    let mut op = match token.as_rule() {
        Rule::inline if attached.is_none() => {
            json!({"op":"CREATE_TOKEN","inline":inline(vocab,token)?,"count":count})
        }
        Rule::predefined if attached.is_some() => {
            let role = token.as_str().strip_suffix(" role")?;
            let mut op = predefined(vocab, role, false, &count)?;
            if !op["inline"]["subtypes"]
                .as_array()?
                .iter()
                .any(|s| s == "Role")
            {
                return None;
            }
            let target = attached?.into_inner().next()?;
            let reference = targets.reference(target.as_str())?;
            if reference["ref"] == "TARGET" {
                let index = usize::try_from(reference["slot"].as_u64()?).ok()?;
                if targets.slots.get(index)?["max"] != 1 {
                    return None;
                }
            }
            reference.get("ref")?;
            op["modifiers"]["attachedTo"] = reference;
            op
        }
        _ if attached.is_some() => return None,
        Rule::predefined => predefined(
            vocab,
            token.as_str(),
            state.is_none() && grants.is_none() && creator.is_none(),
            &count,
        )?,
        Rule::token_copy => {
            let one = count == json!({"LITERAL":1});
            if !one && !token.as_str().starts_with("tokens that are copies of ") {
                return None;
            }
            let mut op = copy_token(targets, vocab, token, prefix)?;
            if !one {
                op["count"] = count;
            }
            op
        }
        _ => return None,
    };
    if let Some(recipient) = recipient {
        if op["op"] != "CREATE_TOKEN"
            || op["count"] != json!({"LITERAL":1})
            || !op["inline"]["cardTypes"]
                .as_array()?
                .iter()
                .any(|t| t == "Creature")
        {
            return None;
        }
        let mode = if recipient.as_str().contains("you may ") {
            "OPTIONAL"
        } else {
            "REQUIRED"
        };
        op["modifiers"]["attachSource"] = json!(mode);
    }
    if let Some(name) = name {
        op["inline"]["name"] = json!(name);
    }
    if let Some(creator) = creator {
        let modifiers = if op["op"] == "CREATE_COPY_TOKEN" {
            op["except"]["creator"] = creator;
            "except"
        } else {
            op["controller"] = creator;
            op["modifiers"]["createdByController"] = json!(true);
            "modifiers"
        };
        if joint.is_some() {
            op[modifiers]["includeController"] = json!(true);
        }
    }
    if let Some(list) = grants {
        abilities(vocab, &mut op["inline"], list)?;
        let defines = op["inline"]["compiledAbilities"]
            .as_array()
            .is_some_and(|all| all.iter().any(defines_body));
        if defines != (op["inline"]["undefined"] == true) {
            return None;
        }
        op["inline"].as_object_mut()?.remove("undefined");
    }
    if op["inline"]["undefined"] == true {
        return None;
    }
    if let Some(state) = state {
        let key = if op["op"] == "CREATE_COPY_TOKEN" {
            "except"
        } else {
            "modifiers"
        };
        if state.as_str().contains("tapped") {
            op[key]["tapped"] = json!(true);
        }
        if state.as_str().contains("attacking") {
            op[key]["attacking"] = json!(true);
        }
    }
    Some(op)
}

/// Retrieve the name as printed. Reject lowercase continuations so an
/// unparsed clause cannot be discarded as part of a token's name.
pub(super) fn printed_name<'a>(original: &'a str, text: &str, marker: &str) -> Option<&'a str> {
    let (prefixes, candidate): (&[&str], _) = if let Some(name) = marker.strip_prefix("~create ") {
        (&["create ", "creates "], name)
    } else {
        (&["named "], marker.strip_prefix("~named ")?)
    };
    for prefix in prefixes {
        let needle = format!("{prefix}{candidate}");
        for (offset, matched) in text.match_indices(&needle) {
            let end = offset + matched.len();
            if text[end..].starts_with(|c: char| c.is_alphabetic()) {
                continue;
            }
            let printed = original.get(offset + prefix.len()..end)?;
            if printed.split_whitespace().enumerate().all(|(i, word)| {
                // An elided particle before the capital, as in "d'Orn".
                let elided = word.split_once('\'').is_some_and(|(particle, rest)| {
                    particle.len() == 1 && rest.starts_with(char::is_uppercase)
                });
                word.starts_with(char::is_uppercase)
                    || elided
                    || i > 0
                        && matches!(
                            word,
                            "a" | "of"
                                | "the"
                                | "to"
                                | "in"
                                | "on"
                                | "at"
                                | "from"
                                | "for"
                                | "by"
                                | "and"
                        )
            }) && printed
                .split_whitespace()
                .next_back()?
                .contains(char::is_uppercase)
            {
                return Some(printed);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{grammar::Grammar, import::normalize::normalize_card, tokenize::TokenizerConfig};

    #[test]
    fn req_ing_009_dynamic_token_counts_remain_one_creation_event() {
        use super::super::tests::{reject, snapshot};
        let number = snapshot(
            "Create a number of Treasure tokens equal to the number of opponents you have.",
        );
        let action = &number["effect"][0];
        assert_eq!(action["op"], "CREATE_PREDEFINED_TOKEN");
        assert_eq!(action["count"]["MEMORY"], "controller.opponents");
        let tapped = snapshot(
            "Create a number of tapped 2/2 green Beast creature tokens equal to your devotion to green.",
        );
        assert!(
            tapped["effect"][0]["count"]
                .to_string()
                .contains("DEVOTION")
        );
        let source = snapshot(
            "When Synthetic Probe enters, create a number of Food tokens equal to its power.",
        );
        assert_eq!(source["effect"][0]["count"]["ATTR"]["attr"], "POWER");
        reject(&[
            "Create a number of Treasure tokens.",
            "Create a number of Food tokens equal to the number of undiscovered objects.",
            "Create a number of Food tokens equal to its power.",
        ]);
    }

    #[test]
    fn req_ing_010_attached_role_preserves_vocabulary_and_subject() {
        let config = TokenizerConfig::default();
        let vocab = RulesVocabulary::bundled().unwrap();
        let grammar = Grammar::new(vocab, &config);
        for role in vocab
            .predefined_tokens
            .iter()
            .filter(|item| item.faces[0].subtypes.iter().any(|s| s == "Role"))
        {
            let text = format!(
                "Create a {} Role token attached to up to one target creature you control.",
                role.name
            );
            let record=normalize_card(&json!({
                "name":"Synthetic Binding", "layout":"normal",
                "oracle_id":"00000000-0000-0000-0000-000000000098",
                "type_line":"Sorcery","mana_cost":"{2}","oracle_text":text,"keywords":["Role token"],
                "legalities":{"modern":"legal"}
            })).unwrap();
            let card = grammar.parse(&record);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            assert_eq!(a["targets"][0]["min"], 0);
            assert_eq!(a["effect"][0]["modifiers"]["attachedTo"]["slot"], 0);
            assert_eq!(
                a["effect"][0]["inline"]["abilities"],
                json!(role.faces[0].abilities)
            );
            let build = crate::status::build(
                std::slice::from_ref(&record),
                &grammar,
                &crate::status::Overrides::default(),
                &std::collections::BTreeMap::new(),
            )
            .unwrap();
            assert_eq!(
                build.definitions[&record.card_def_id].support_status,
                fineprint_dsl::card::SupportStatus::AutoParsed,
                "{text}: {:?}",
                build.issues
            );
        }
        for text in [
            "create a food role token attached to target creature.",
            "create a royal role token attached to two target creatures.",
            "create a 2/2 creature token attached to target creature.",
        ] {
            assert!(
                super::super::semantic::compile(vocab, "bad", (0, 1), None, text, (None, None))
                    .is_none(),
                "{text}"
            );
        }
    }
}

#[test]
fn req_ing_009_simultaneous_creators_keep_one_batch() {
    use super::tests::{reject, snapshot};
    for (text, selector) in [
        (
            "Each player creates a Treasure token.",
            json!({"players":"ALL_PLAYERS"}),
        ),
        (
            "Each opponent creates two 1/1 green Elf creature tokens.",
            json!({"ref":"EACH_OPPONENT"}),
        ),
        (
            "Each of your teammates creates a Food token.",
            json!({"players":"TEAMMATES"}),
        ),
    ] {
        let value = snapshot(text);
        let ops = value["effect"].as_array().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["op"], "CREATE_TOKEN");
        assert_eq!(ops[0]["controller"], selector);
        assert_eq!(ops[0]["modifiers"]["createdByController"], true);
    }
    let both = snapshot("You and target opponent each create a tapped Treasure token.");
    let create = &both["effect"][0];
    assert_eq!(create["controller"], json!({"ref":"TARGET","slot":0}));
    assert_eq!(create["modifiers"]["includeController"], true);
    assert_eq!(create["modifiers"]["tapped"], true);
    let copy =
        snapshot("Target player creates a token that's a copy of target creature you control.");
    let op = &copy["effect"][0];
    assert_eq!(op["op"], "CREATE_COPY_TOKEN");
    assert_eq!(op["of"], json!({"ref":"TARGET","slot":1}));
    assert_eq!(op["except"]["creator"], json!({"ref":"TARGET","slot":0}));
    assert!(op.get("controller").is_none());
    let multiple =
        snapshot("For each opponent, you create a 2/1 black Elf creature token with menace.");
    assert_eq!(
        multiple["effect"][0]["count"],
        json!({"MEMORY":"controller.opponents"})
    );
    reject(&[
        "You and that opponent each create a Treasure token.",
        "Each opponent creates a token that's a copy of it.",
    ]);
}

#[test]
fn req_ing_009_copy_token_antecedents_use_the_right_zone() {
    use super::tests::{reject, snapshot};
    let item = snapshot(
        "Whenever a nontoken Elf you control enters, create a token that's a copy of that creature.",
    );
    assert_eq!(
        item["trigger"]["event"]["bind"]["object"],
        "$triggerSubject"
    );
    let dead = snapshot(
        "When Synthetic Probe dies, if it's not a token, create a token that's a copy of it, except it's an artifact in addition to its other types.",
    );
    assert_eq!(
        dead["trigger"]["event"]["bind"]["object"],
        "$departedSubject"
    );
    assert_eq!(dead["effect"][0]["of"]["var"], "$departedSubject");
    let old = snapshot(
        "Whenever a creature dies, if it's not a token, create a token that's a copy of that creature.",
    );
    assert_eq!(
        old["trigger"]["event"]["bind"]["object"],
        "$eventConditionSubject"
    );
    assert_eq!(old["effect"][0]["of"]["var"], "$eventConditionSubject");
    let moved = snapshot(
        "Return target creature to its owner's hand. You create a token that's a copy of that creature.",
    );
    assert_eq!(moved["effect"][1]["of"], json!({"ref":"TARGET","slot":0}));
    let all =
        snapshot("For each token you control, create a token that's a copy of that permanent.");
    assert_eq!(all["effect"][0]["of"]["zones"], json!(["BATTLEFIELD"]));
    reject(&[
        "Whenever an artifact enters, create a token that's a copy of that creature.",
        "Exile target land. Create a token that's a copy of that creature.",
        "For each card in your graveyard, create a token that's a copy of that permanent.",
    ]);
}
