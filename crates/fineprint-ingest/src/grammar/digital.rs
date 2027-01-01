// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Digital-extension instructions. A named card must have exactly one
//! definition in this input. A printed self reference is already unambiguous.
use super::{
    NormalizedCardRecord, ParsedAbility, selection,
    semantic::{Rule, Targets, quantity},
};
use fineprint_dsl::ability::AbilityAST;
use pest::iterators::Pair;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use fineprint_dsl::card::ColorBitmask;
const SPECIALIZATION_ORDER: [&str; 5] = ["W", "U", "B", "R", "G"];
const SPECIALIZATION: [(ColorBitmask, &str, &str); 5] = [
    (ColorBitmask::WHITE, "white", "Plains"),
    (ColorBitmask::BLUE, "blue", "Island"),
    (ColorBitmask::BLACK, "black", "Swamp"),
    (ColorBitmask::RED, "red", "Mountain"),
    (ColorBitmask::GREEN, "green", "Forest"),
];

// EXT-DIGITAL. One announcement, one cost and one stack object. The
// committed branch also selects the result for copies of the ability.
pub(super) fn specialize(source: &str, id: &str, span: (u32, u32)) -> Option<AbilityAST> {
    let source = source.strip_prefix("specialize ")?;
    let source = source.strip_suffix('.').unwrap_or(source);
    let (fee, yard) = source
        .strip_suffix(". you may also activate this ability if ~ is in your graveyard")
        .map_or((source, false), |s| (s, true));
    if !fee.starts_with('{') || !fee.ends_with('}') || fee.contains([' ', '.', 'x']) {
        return None;
    }
    let fees = SPECIALIZATION.map(|(_, color, land)| {
        json!({
            "cost":"DISCARD","count":{"LITERAL":1},
            "selector":{"zones":["HAND"],"op":"OR","conditions":[
                {"pred":"HAS_COLOR","value":{"name":color}},
                {"pred":"HAS_SUBTYPE","value":{"name":land}}]}
        })
    });
    let action = native(json!({"kind":"SPECIALIZE","objects":{"ref":"SELF"},
        "paymentOrder":SPECIALIZATION_ORDER}));
    let mut activation = json!({"kind":"ACTIVATED","abilityId":id,"textSpan":span,"timing":"SORCERY",
        "cost":[{"cost":"PAY_MANA","mana":fee.to_ascii_uppercase()},{"cost":"PAY_ONE_OF","options":fees}],
        "effect":[action]});
    if yard {
        activation["functionsIn"] = json!(["BATTLEFIELD", "GRAVEYARD"]);
    }
    serde_json::from_value(activation).ok()
}

#[derive(Default)]
pub(super) struct Names(
    BTreeMap<String, Option<String>>,
    BTreeMap<String, Vec<String>>,
    // Complete, independently verified color-to-definition mappings.
    BTreeMap<String, BTreeMap<String, String>>,
);

impl Names {
    pub(super) fn index(records: &[NormalizedCardRecord]) -> Self {
        let mut names = Self::default();
        // A name that a playtest card shares with a card of some format means the latter.
        let legal = |r: &NormalizedCardRecord| r.legalities.values().any(|l| l != "not_legal");
        let mut known = BTreeSet::new();
        let (first, last): (Vec<_>, Vec<_>) = records.iter().partition(|r| legal(r));
        for r in first.into_iter().chain(last) {
            // A token or art insert sharing a face name with a physical
            // card is not a second candidate for a named card.
            if matches!(
                r.layout.as_str(),
                "art_series" | "token" | "double_faced_token" | "emblem"
            ) {
                continue;
            }
            for name in std::iter::once(&r.name).chain(r.faces.first().map(|f| &f.name)) {
                let id = &r.card_def_id;
                // Rules texts have the vocabulary of this engine also inside the names of cards.
                let translated = crate::import::terms::rules_text(name, "");
                let keys = [name.to_ascii_lowercase(), translated.to_ascii_lowercase()];
                for key in keys.into_iter().collect::<BTreeSet<_>>() {
                    if legal(r) {
                        known.insert(key.clone());
                    } else if known.contains(&key) {
                        continue;
                    }
                    names
                        .0
                        .entry(key)
                        .and_modify(|other| {
                            if other.as_ref() != Some(id) {
                                *other = None;
                            }
                        })
                        .or_insert_with(|| Some(id.clone()));
                }
            }
        }
        let digital = records
            .iter()
            .filter(|r| r.digital_only && r.layout == "normal")
            .map(|r| (r.card_def_id.as_str(), r))
            .collect::<BTreeMap<_, _>>();
        for owner in digital.values().filter(|r| {
            r.keywords
                .iter()
                .any(|w| w.eq_ignore_ascii_case("specialize"))
        }) {
            if let Some(variants) = names.variant_map(owner, &digital) {
                names.2.insert(owner.card_def_id.clone(), variants);
            }
        }
        names
    }

    // A printed color already present on the base identifies the
    // matching monocolored variant. Every other variant must add
    // exactly one color, with no duplicate or missing options.
    fn variant_map(
        &self,
        owner: &NormalizedCardRecord,
        digital: &BTreeMap<&str, &NormalizedCardRecord>,
    ) -> Option<BTreeMap<String, String>> {
        let base = owner.faces.first()?.colors?.bits();
        if base.count_ones() != 1 {
            return None;
        }
        let mut variants = BTreeMap::new();
        for part in owner
            .all_parts
            .iter()
            .filter(|p| p.component.as_deref() == Some("combo_piece"))
        {
            let name = part.name.as_deref()?;
            if name == owner.name {
                continue;
            }
            let key = self.0.get(&name.to_ascii_lowercase())?.as_ref()?;
            let card = digital.get(key.as_str())?;
            let colors = card.faces.first()?.colors?.bits();
            if colors & base == 0
                || card.card_def_id == owner.card_def_id
                || !card.all_parts.iter().any(|p| {
                    p.component.as_deref() == Some("combo_piece")
                        && p.name.as_deref() == Some(owner.name.as_str())
                })
            {
                return None;
            }
            let bit = if colors == base { base } else { colors & !base };
            let label = SPECIALIZATION
                .iter()
                .position(|(symbol, _, _)| bit == symbol.bits())?;
            let key_label = SPECIALIZATION_ORDER[label];
            if variants
                .insert(key_label.to_string(), key.clone())
                .is_some()
            {
                return None;
            }
        }
        (variants.len() == SPECIALIZATION.len()).then_some(variants)
    }

    pub(super) fn with_pools(mut self, source: &Self) -> Self {
        self.1.clone_from(&source.1);
        self
    }

    // Treat the cross-reference as an indivisible set. Dropping unresolved
    // options changes probabilities and could turn a partial draft into a
    // different, apparently executable card.
    pub(super) fn link_books(&mut self, atomic: &crate::import::mtgjson::Atomic) -> usize {
        let owners = self.0.values().flatten().collect::<BTreeSet<_>>();
        for (owner, faces) in &atomic.by_source_id {
            if !owners.contains(owner) {
                continue;
            }
            let mut found = None;
            let mut valid = true;
            for value in faces
                .iter()
                .filter_map(|face| face.get("relatedCards")?.get("spellbook"))
            {
                let Some(pool) = value.as_array().filter(|v| !v.is_empty()) else {
                    valid = false;
                    break;
                };
                let Some(mut ids) = pool
                    .iter()
                    .map(|n| self.0.get(&n.as_str()?.to_ascii_lowercase())?.clone())
                    .collect::<Option<Vec<_>>>()
                else {
                    valid = false;
                    break;
                };
                ids.sort_unstable();
                if ids.windows(2).any(|pair| pair[0] == pair[1])
                    || found.as_ref().is_some_and(|prior| prior != &ids)
                {
                    valid = false;
                    break;
                }
                found = Some(ids);
            }
            if valid && let Some(ids) = found {
                self.1.insert(owner.clone(), ids);
            }
        }
        self.1.len()
    }

    pub(super) fn bind(
        &self,
        record: &NormalizedCardRecord,
        line: &mut ParsedAbility,
        printed: &str,
        report: &mut BTreeSet<String>,
    ) -> Option<()> {
        use fineprint_dsl::ability::{EventKind, Trigger};
        let mut linked = BTreeSet::new();
        // No paper card conjures, though the card data gives some of those cards as paper cards.
        let digital = record.digital_only
            || (record.keywords.iter()).any(|word| word.eq_ignore_ascii_case("conjure"));
        if printed.to_ascii_lowercase().contains("-time boon with ") && !line.ast.is_empty() {
            linked.insert("boon");
        }
        for ability in &line.ast {
            // The source keyword list can also contain the shorter
            // "Seek" for the printed ability word "Seek out". Only
            // a compiled, explicitly labelled ability accounts for it.
            if ability
                .base()
                .ability_word
                .as_deref()
                .is_some_and(|w| w.eq_ignore_ascii_case("seek out"))
                && record
                    .keywords
                    .iter()
                    .any(|w| w.eq_ignore_ascii_case("seek out"))
            {
                linked.insert("seek");
            }
            use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
            if let AbilityAST::Triggered(t) = ability
                && let Some(PredicateAST::Compare { lhs, .. }) = &t.intervening_if
                && matches!(lhs.as_ref(),ValueExpressionAST::Memory(key) if key=="controller.dilemmas")
            {
                linked.insert("face a dilemma");
            }
            if let AbilityAST::Triggered(t) = ability
                && let Trigger::Event(event) = &t.trigger
            {
                let keyword = match event.kind {
                    EventKind::FacedDilemma => {
                        linked.insert("face a dilemma");
                        continue;
                    }
                    EventKind::Specialized => "specialize",
                    EventKind::Sought => "seek",
                    EventKind::Conjured => "conjure",
                    _ => continue,
                };
                if !digital && event.kind != EventKind::Conjured {
                    return None;
                }
                linked.insert(keyword);
            }
        }
        // A layered grant or delayed trigger can enclose a digital
        // instruction even if the outer ability has no direct effects.
        // Use the same structural search as the dependency verifier.
        let declared = line.required_native.iter().any(|id| id == "native.digital");
        if line.ast.is_empty() {
            return Some(());
        }
        let mut found = false;
        let mut value = serde_json::to_value(&line.ast).ok()?;
        // "It" is the card that was just made, not the source.
        if printed.to_ascii_lowercase().contains("exile it") && exiles_source_after(&value) {
            return None;
        }
        let mut work = vec![&mut value];
        while let Some(item) = work.pop() {
            match item {
                Value::Array(v) => work.extend(v),
                Value::Object(fields) => {
                    if !(fields.get("op").is_some_and(|x| x == "NATIVE_EFFECT")
                        && fields.get("id").is_some_and(|x| x == "native.digital"))
                    {
                        work.extend(fields.values_mut());
                        continue;
                    }
                    let params = fields.get_mut("params")?;
                    // Conjuring is also printed on cards that the card data doesn't flag.
                    let conjures = matches!(
                        params["kind"].as_str(),
                        Some(
                            "CONJURE"
                                | "CONJURE_FROM_BOOK"
                                | "CONJURE_RANDOM"
                                | "DUPLICATE"
                                | "DUPLICATE_OUTSIDE"
                        )
                    );
                    if !digital && (!conjures || params.get("thenEdit").is_some()) {
                        return None;
                    }
                    found = true;
                    if params.get("thenEdit").is_some() {
                        linked.insert("perpetual");
                    }
                    let marker = match params["kind"].as_str()? {
                        "DRAFT" | "CONJURE_FROM_BOOK" => {
                            let draft = params["kind"] == "DRAFT";
                            let id = &record.card_def_id;
                            let pool = self.1.get(id)?;
                            params["spellbook"] = json!(id);
                            params["pool"] = json!(pool);
                            if draft {
                                "draft from a spellbook"
                            } else {
                                "conjure"
                            }
                        }
                        "SPECIALIZE" => {
                            params["variants"] = json!(self.2.get(&record.card_def_id)?);
                            "specialize"
                        }
                        "DUPLICATE" | "DUPLICATE_OUTSIDE" => "conjure",
                        "CONJURE" => {
                            let name = params.as_object_mut()?.remove("name")?;
                            let id = match name.as_str()? {
                                "~" => &record.card_def_id,
                                other => self.0.get(other)?.as_ref()?,
                            };
                            params["definition"] = json!(id);
                            "conjure"
                        }
                        "INTENSIFY" | "INTENSITY" => "intensity",
                        "INCORPORATE" => "incorporate",
                        "CONJURE_RANDOM" => "conjure",
                        "UNSPECIALIZE" => "unspecialize",
                        "HEIST" => "heist",
                        "SEEK" => {
                            if params["objects"]["pred"] == "HAS_NAME"
                                && params["objects"]["value"]["name"] == "~"
                            {
                                if !params["putOntoBattlefield"].is_null()
                                    && !record.faces.first()?.card_types.iter().any(|ty| {
                                        matches!(
                                            ty.as_str(),
                                            "Artifact"
                                                | "Creature"
                                                | "Enchantment"
                                                | "Land"
                                                | "Battle"
                                                | "Luminary"
                                        )
                                    })
                                {
                                    return None;
                                }
                                params["objects"]["value"]["name"] =
                                    json!(record.faces.first()?.name);
                            }
                            "seek"
                        }
                        "DOUBLE_TEAM" => {
                            // The action conjures a duplicate and removes
                            // double team from both physical cards.
                            linked.insert("conjure");
                            "double team"
                        }
                        "PERPETUAL" => "perpetual",
                        _ => return None,
                    };
                    linked.insert(marker);
                    work.push(params);
                }
                _ => (),
            }
        }
        if found {
            line.ast = serde_json::from_value(value).ok()?;
            if !declared {
                line.required_native.push("native.digital".into());
            }
        } else if declared {
            return None;
        }
        if !linked.is_empty() {
            report.retain(|name| !linked.contains(name.to_ascii_lowercase().as_str()));
        }
        Some(())
    }
}

/// Whether an instruction after one that makes a card exiles the source.
fn exiles_source_after(value: &Value) -> bool {
    match value {
        Value::Array(items) => {
            items.windows(2).any(|pair| {
                let kind = pair[0]["params"]["kind"].as_str();
                pair[0]["id"] == "native.digital"
                    && matches!(
                        kind,
                        Some("DRAFT" | "CONJURE" | "CONJURE_FROM_BOOK" | "SEEK")
                    )
                    && pair[1]["op"] == "MOVE"
                    && pair[1]["toZone"] == "EXILE"
                    && pair[1]["objects"] == json!({"ref":"SELF"})
            }) || items.iter().any(exiles_source_after)
        }
        Value::Object(fields) => fields.values().any(exiles_source_after),
        _ => false,
    }
}

// REQ-FMT-004. Without a printed amount the intensity of a digital card starts at 0.
// Reject numeric reads as well as mutations in paper definitions.
pub(super) fn bind_intensity(
    record: &NormalizedCardRecord,
    face: &super::TokenizedFace,
    lines: &mut [ParsedAbility],
    unsupported: &mut BTreeSet<String>,
) {
    let markers = lines
        .iter()
        .flat_map(|line| &line.ast)
        .filter(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="STARTING_INTENSITY"))
        .count();
    if markers <= 1 && record.digital_only {
        unsupported.retain(|name| !name.eq_ignore_ascii_case("intensity"));
        return;
    }
    for (line, input) in lines.iter_mut().zip(&face.abilities) {
        if line.ast.is_empty() {
            continue;
        }
        let text = input.original.to_ascii_lowercase();
        if (text.contains("intensity") || text.contains("intensif"))
            && serde_json::to_value(&line.ast).is_ok_and(|ast| uses_intensity(&ast))
        {
            line.ast.clear();
            line.required_native.clear();
            line.mode_costs.clear();
            line.confidence = 0;
            line.residue = input.original.clone();
        }
    }
}

fn uses_intensity(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            value["keyword"] == "STARTING_INTENSITY"
                || value["kind"] == "INTENSIFY"
                || value["MEMORY"] == "intensity"
                || fields.values().any(uses_intensity)
        }
        Value::Array(items) => items.iter().any(uses_intensity),
        _ => false,
    }
}

fn native(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params})
}

pub(super) fn double_team(id: &str, span: (u32, u32)) -> Option<AbilityAST> {
    serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":id,"textSpan":span,
        "trigger":{"mode":"EVENT","event":{"kind":"ATTACKS","subject":{"ref":"SELF"}}},
        "effect":[native(json!({"kind":"DOUBLE_TEAM"}))]}))
    .ok()
}

fn destination(pair: Pair<'_, Rule>) -> Option<Value> {
    Some(match pair.as_str() {
        " into your library, then shuffle" | " into your library" | " on top of your library" => {
            json!("LIBRARY")
        }
        " into your hand" => json!("HAND"),
        " into your graveyard" => json!("GRAVEYARD"),
        " onto the battlefield" => json!("BATTLEFIELD"),
        " onto the battlefield tapped" => json!("BATTLEFIELD_TAPPED"),
        " into exile" => json!("EXILE"),
        _ => json!({"RANDOM_TOP":window(pair)?}),
    })
}

fn window(pair: Pair<'_, Rule>) -> Option<u32> {
    let width = quantity(pair.into_inner().next()?.as_str())?;
    (width != 0).then_some(width)
}

impl Targets {
    pub(super) fn digital(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let text = pair.as_str();
        let action = pair.as_rule();
        let mut fields = pair.into_inner().peekable();
        let mut n = 1;
        let params = match action {
            Rule::digital_boon => {
                let uses = quantity(fields.next()?.as_str())?;
                return boon(vocab, fields.next()?.as_str(), uses);
            }
            Rule::digital_link => {
                let action = fields.next()?;
                let change = fields.next()?;
                let tail = change.as_str();
                let mut effect = self.digital(vocab, action)?;
                if effect["op"] != "NATIVE_EFFECT" || effect["id"] != "native.digital" {
                    return None;
                }
                let params = effect.get_mut("params")?;
                if params.get("putOntoBattlefield").is_some()
                    || params.get("thenMoveTo").is_some()
                    || params.get("player").is_some()
                    || params.get("top").is_some()
                {
                    return None;
                }
                let plural = tail.starts_with(". those cards")
                    || tail.starts_with(". they")
                    || tail.starts_with(". the duplicates");
                if plural != params.get("count").is_some() && params["kind"] != "DUPLICATE" {
                    return None;
                }
                if (tail.starts_with(". the duplicate") || tail.starts_with(". that duplicate"))
                    && params["kind"] != "DUPLICATE"
                {
                    return None;
                }
                let shuffle = tail.ends_with(" then shuffle");
                if shuffle != (params["zone"] == "LIBRARY") {
                    return None;
                }
                // Bind the edit to the result of this exact action. An
                // empty seek must never fall back to a previous selection.
                let edit = perpetual(vocab, json!({"power":0,"toughness":0}), change.into_inner())?;
                params["thenEdit"] = edit.get("params")?.clone();
                return Some(if shuffle { shuffled(effect) } else { effect });
            }
            Rule::conjure_all => {
                n = if text.ends_with(" twice, then shuffle") {
                    2
                } else {
                    1
                };
                json!({"kind":"CONJURE_FROM_BOOK","random":false,"all":true,"zone":"LIBRARY"})
            }
            Rule::digital_draft => {
                let twice = text.contains(" twice");
                let mut params = json!({"kind":"DRAFT"});
                if let Some(deploy) = fields.next() {
                    let part = deploy.as_str();
                    if twice != part.contains("those cards") {
                        return None;
                    }
                    if twice {
                        params["twice"] = json!(true);
                    }
                    if part.contains("one of those") {
                        params["chooseOne"] = json!(true);
                    }
                    params["putOntoBattlefield"] = json!(if part.ends_with(" tapped") {
                        "TAPPED"
                    } else {
                        "UNTAPPED"
                    });
                } else if twice {
                    n = 2;
                }
                params
            }
            Rule::intensify => {
                let group = match text {
                    "all chorus cards you own intensify" => "CHORUS",
                    "cards you own named ~ intensify" => "SAME_NAME",
                    "~ intensifies" => "SELF",
                    _ => return None,
                };
                json!({"kind":"INTENSIFY","group":group})
            }
            Rule::seek => {
                let actor = fields.next_if(|p| p.as_rule() == Rule::seek_actor);
                let amount = fields.next()?.as_str();
                let ty = fields
                    .next_if(|p| p.as_rule() == Rule::spell_kind)
                    .map_or("", |p| p.as_str());
                let ty = ty.replace(" and/or ", " or ");
                let named = fields.next_if(|p| p.as_rule() == Rule::seek_self).is_some();
                let relative = fields.next_if(|p| p.as_rule() == Rule::seek_value);
                let quality = fields
                    .next_if(|p| p.as_rule() == Rule::quality)
                    .map_or("", |p| p.as_str());
                let selector = if named && ty.is_empty() {
                    json!({"zones":["LIBRARY"],"pred":"HAS_NAME","value":{"name":"~"}})
                } else if let Some(reference) = relative {
                    let (cmp, value) = match reference.as_str() {
                        " with mana value equal to that damage" if self.event => {
                            ("EQ", json!({"MEMORY":"event.amount"}))
                        }
                        " with the same mana value as that spell" => {
                            let mut reference = self.prior_relation("spell")?;
                            reference["attr"] = json!("MANA_VALUE");
                            ("EQ", json!({"ATTR":reference}))
                        }
                        " with lesser mana value" if self.event && self.immediate_subject => (
                            "LT",
                            json!({"ATTR":{"ref":"BOUND","var":"$triggerSubject","attr":"MANA_VALUE"}}),
                        ),
                        _ => return None,
                    };
                    // Native payloads are untyped JSON at this boundary.
                    // Refuse malformed dynamic references before promotion.
                    serde_json::from_value::<fineprint_dsl::expr::ValueExpressionAST>(
                        value.clone(),
                    )
                    .ok()?;
                    let condition = json!({"pred":"MANA_VALUE","cmp":cmp,"value":value});
                    json!({"zones":["LIBRARY"],"op":"AND","conditions":[selection::typed_card(&ty)?,condition]})
                } else if !named {
                    selection::library_card(&ty, quality, false)?
                } else {
                    return None;
                };
                let mut params = json!({"kind":"SEEK","objects":selector});
                digital_count(&mut params, amount)?;
                if let Some(player) = actor {
                    params["player"] = match player.as_str() {
                        "each player" => json!({"players":"ALL_PLAYERS"}),
                        "each opponent" => json!({"ref":"EACH_OPPONENT"}),
                        other => self.reference(other)?,
                    };
                }
                if let Some(destination) = fields.next() {
                    let to = destination.as_str();
                    if params.get("player").is_some() {
                        return None;
                    }
                    if destination.as_rule() == Rule::seek_top {
                        params["top"] = json!(window(destination)?);
                    } else if to.contains("exile ") {
                        params["thenMoveTo"] = json!("EXILE");
                    } else if to.ends_with("graveyard") {
                        params["thenMoveTo"] = json!("GRAVEYARD");
                    } else {
                        if !named
                            && (!ty.split_ascii_whitespace().any(|t| {
                                matches!(
                                    t,
                                    "land"
                                        | "creature"
                                        | "artifact"
                                        | "enchantment"
                                        | "battle"
                                        | "luminary"
                                        | "permanent"
                                        | "forest"
                                        | "island"
                                        | "mountain"
                                        | "swamp"
                                        | "plains"
                                )
                            }) || ty.contains(" or "))
                        {
                            return None;
                        }
                        params["putOntoBattlefield"] = json!(if to.ends_with(" tapped") {
                            "TAPPED"
                        } else {
                            "UNTAPPED"
                        });
                    }
                }
                params
            }
            Rule::heist => {
                let action = if let Some(once) = text.strip_suffix(" twice") {
                    n = 2;
                    once
                } else {
                    text
                };
                let who = action.strip_prefix("heist ")?.strip_suffix("'s library")?;
                json!({"kind":"HEIST","player":self.reference(who)?})
            }
            Rule::perpetual_edit => {
                let recipients = fields.next()?;
                let mut params = json!({"kind":"PERPETUAL","power":0,"toughness":0});
                params["objects"] = match recipients.as_rule() {
                    Rule::digital_private | Rule::digital_random | Rule::digital_group => {
                        let zone = match recipients.as_rule() {
                            Rule::digital_private => {
                                params["choose"] = json!("ONE");
                                "HAND"
                            }
                            action => {
                                if action == Rule::digital_random {
                                    params["choose"] = json!("RANDOM");
                                }
                                match recipients.as_str().split_ascii_whitespace().last()? {
                                    "hand" => "HAND",
                                    "library" => "LIBRARY",
                                    "graveyard" => "GRAVEYARD",
                                    _ => return None,
                                }
                            }
                        };
                        let kind = recipients.into_inner().next().map_or("", |p| p.as_str());
                        let filter = if kind == "party creature" {
                            // CR 700.8. Membership in one of the four classes
                            // is independent of the party already in play.
                            let classes = ["Cleric", "Rogue", "Warrior", "Wizard"]
                                .map(|name| json!({"pred":"HAS_SUBTYPE","value":{"name":name}}));
                            json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
                                {"op":"OR","conditions":classes}]})
                        } else {
                            selection::typed_card(kind)?
                        };
                        json!({"zones":[zone],"op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},filter]})
                    }
                    Rule::digital_namesake => {
                        json!({"zones":["HAND","LIBRARY","EXILE","GRAVEYARD","BATTLEFIELD","STACK","COMMAND"],
                            "op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                                {"op":"NOT","condition":{"pred":"IS_TOKEN"}},
                                {"pred":"HAS_NAME","value":{"name":"~"}}]})
                    }
                    Rule::filtered_group => {
                        let noun = recipients.as_str();
                        if !noun.contains("s you control") && !noun.ends_with('s') {
                            return None;
                        }
                        selection::filter(noun, false)?
                    }
                    Rule::digital_possessive | Rule::subject => {
                        self.reference(recipients.as_str())?
                    }
                    _ => return None,
                };
                return perpetual(vocab, params, fields);
            }
            Rule::conjure_book => {
                json!({"kind":"CONJURE_FROM_BOOK","random":text.starts_with("conjure a random"),
                    "zone":destination(fields.next()?)?})
            }
            Rule::conjure_duplicate => {
                let objects = self.reference(fields.next()?.as_str())?;
                json!({"kind":"DUPLICATE","objects":objects,"zone":destination(fields.next()?)?})
            }
            Rule::conjure_named => {
                let count = fields.next()?.as_str();
                let name = fields.next()?.as_str();
                let alternative = fields.next_if(|pair| pair.as_rule() == Rule::digital_name);
                let zone = destination(fields.next()?)?;
                let mut params = json!({"kind":"CONJURE","name":name,"zone":zone});
                digital_count(&mut params, count)?;
                if let Some(width) = zone["RANDOM_TOP"].as_u64()
                    && u64::from(quantity(count)?) > width
                {
                    return None;
                }
                if let Some(other) = alternative {
                    if count != "a" || name == other.as_str() {
                        return None;
                    }
                    let mut second = params.clone();
                    second["name"] = json!(other.as_str());
                    let choose = json!({"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
                        "modes":[{"id":"first","effect":[native(params)]},{"id":"second","effect":[native(second)]}]});
                    return Some(with_shuffle(text, choose));
                }
                params
            }
            _ => return None,
        };
        let effect = match n {
            1 => native(params),
            2..=100 => json!({"op":"REPEAT","times":{"LITERAL":n},"body":[native(params)]}),
            _ => return None,
        };
        Some(with_shuffle(text, effect))
    }
}

// Keep the instruction together so ONE_OR_MORE sees a single batch.
/// A perpetual edit applies to a physical card. A quoted grant must
/// compile as an independent ability, including its own targets and cost.
pub(super) fn perpetual<'i>(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    mut params: Value,
    fields: impl Iterator<Item = Pair<'i, Rule>>,
) -> Option<Value> {
    for part in fields {
        match part.as_rule() {
            Rule::digital_stats => {
                let mut values = part.into_inner();
                let (power, toughness) =
                    super::amounts::boost(values.next()?, values.next()?, None, values.next())?;
                for (name, expr) in [("power", power), ("toughness", toughness)] {
                    if expr.is_number() {
                        params[name] = expr;
                    } else {
                        params[format!("{name}Change")] = expr;
                    }
                }
            }
            Rule::digital_quoted | Rule::digital_also => {
                let quote = part.into_inner().next()?;
                let grants = super::forms::quoted(vocab, "granted", (0, 0), quote.as_str())?;
                if grants.iter().any(|a| {
                    a.base().link_ids.is_some()
                        || matches!(a, AbilityAST::Keyword(_) | AbilityAST::Spell(_))
                }) {
                    return None;
                }
                let value = serde_json::to_value(grants).ok()?;
                if value.to_string().contains("ability.resolutionThisTurn.") {
                    return None;
                }
                params["abilities"] = value;
            }
            Rule::digital_grants => {
                let keywords = part
                    .into_inner()
                    .map(|p| p.as_str().to_ascii_uppercase().replace(' ', "_"))
                    .collect::<Vec<_>>();
                params["keywords"] = json!(keywords);
            }
            Rule::digital_erase => params["removeAbilities"] = json!(true),
            Rule::digital_power => {
                params["basePower"] = json!(part.into_inner().next()?.as_str().parse::<i32>().ok()?)
            }
            _ => return None,
        }
    }
    Some(native(params))
}

// EXT-DIGITAL, CR 603.7. A one-time boon registers a delayed ability
// without a turn limit. Targets are announced when that ability triggers.
// It has no independent permanent to supply SELF or linked information.
fn boon(vocab: &fineprint_dsl::vocab::RulesVocabulary, text: &str, uses: u32) -> Option<Value> {
    let quoted = super::forms::quoted(vocab, "boon", (0, 0), text)?;
    let [AbilityAST::Triggered(trigger)] = quoted.as_slice() else {
        return None;
    };
    if trigger.limit.is_some()
        || trigger.modes.is_some()
        || trigger.optional.is_some()
        || trigger.base.condition.is_some()
        || trigger.base.link_ids.is_some()
        || !matches!(
            trigger.base.functions_in.as_deref(),
            None | Some([fineprint_dsl::expr::Zone::Battlefield])
        )
    {
        return None;
    }
    let mut delay = json!({"op":"CREATE_DELAYED_TRIGGER","boon":true,
        "trigger":trigger.trigger,"effect":trigger.effect});
    match uses {
        0 => return None,
        1 => delay["oneShot"] = json!(true),
        _ => delay["uses"] = json!(uses),
    }
    // A boon isn't used up by an event while the condition is false.
    if let Some(condition) = &trigger.intervening_if {
        delay["interveningIf"] = json!(condition);
    }
    if let Some(targets) = &trigger.targets {
        delay["targets"] = json!(targets);
    }
    fn local(value: &mut Value) -> Option<()> {
        match value {
            // The replacement generated for the locked cast spell has
            // its own SELF, not a reference to the boon source.
            Value::Object(map)
                if map.get("kind").is_some_and(|k| k == "REPLACEMENT")
                    && map.get("abilityId").is_some_and(|id| id == "grant.entry") => {}
            Value::Object(map) => {
                if map
                    .get("ref")
                    .is_some_and(|v| v == "SELF" || v == "THAT_PLAYER")
                    || map.get("MEMORY").and_then(Value::as_str).is_some_and(|v| {
                        v == "event.amount"
                            || v.starts_with("ability.")
                            || v.starts_with("costPaid.")
                    })
                {
                    return None;
                }
                for v in map.values_mut() {
                    local(v)?;
                }
            }
            Value::Array(items) => {
                for v in items {
                    local(v)?;
                }
            }
            Value::String(key) if key == "$triggerSubject" => *key = "$boonSubject".into(),
            _ => {}
        }
        Some(())
    }
    local(&mut delay)?;
    Some(delay)
}

fn digital_count(params: &mut Value, amount: &str) -> Option<()> {
    if amount == "x" {
        params["count"] = json!("X");
    } else {
        match quantity(amount)? {
            1 => (),
            count @ 2..=100 => params["count"] = json!({"LITERAL":count}),
            _ => return None,
        }
    }
    Some(())
}

// A library insertion followed by a shuffle does not shuffle between
// successive copies. Keep the shuffle outside the count's repeat.
fn with_shuffle(text: &str, effect: Value) -> Value {
    if !text.ends_with(" into your library, then shuffle")
        && !text.ends_with(" cards of your library, then shuffle")
        && !text.ends_with(" into your library twice, then shuffle")
    {
        return effect;
    }
    shuffled(effect)
}

fn shuffled(effect: Value) -> Value {
    json!({"op":"REPEAT","times":{"LITERAL":1},"body":[effect,
        {"op":"SHUFFLE","player":{"ref":"CONTROLLER"}}]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{grammar::Grammar, import::normalize::normalize_card, tokenize::TokenizerConfig};
    use fineprint_dsl::vocab::RulesVocabulary;

    fn example(text: &str, annotation: &str) -> NormalizedCardRecord {
        normalize_card(&json!({"object":"card","name":"Synthetic Seeker",
        "oracle_id":"00000000-0000-0000-0000-000000000095","digital":true,
        "layout":"normal","type_line":"Instant","mana_cost":"{2}",
        "keywords":[annotation],"oracle_text":text}))
        .unwrap()
    }

    /// REQ-ING-006, REQ-FMT-004. The complete reciprocal set defines
    /// the outcome of each discard, independently of catalog order.
    #[test]
    fn req_ing_006_specialize_requires_five_unambiguous_variants() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let part = |name: &str| json!({"component":"combo_piece","name":name});
        let parts = SPECIALIZATION_ORDER.map(|color| part(&format!("Synthetic {color}")));
        let owner = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000461","digital":true,
            "layout":"normal","name":"Synthetic Base","type_line":"Creature",
            "mana_cost":"{2}{U}","power":"1","toughness":"2","colors":["U"],
            "keywords":["Specialize"],"oracle_text":"Specialize {2}","all_parts":parts
        }))
        .unwrap();
        let mut cards = vec![owner.clone()];
        for (i, color) in SPECIALIZATION_ORDER.iter().enumerate().rev() {
            let colors = if *color == "U" {
                vec!["U"]
            } else {
                vec!["U", *color]
            };
            let card = normalize_card(&json!({
                "oracle_id":format!("00000000-0000-0000-0000-00000000047{i}"),"digital":true,
                "layout":"normal","name":format!("Synthetic {color}"),"type_line":"Creature",
                "mana_cost":"{2}{U}","power":"2","toughness":"3","colors":colors,
                "oracle_text":"When this creature enters or specializes, you gain 1 life.",
                "all_parts":[part(&owner.name)]
            }))
            .unwrap();
            cards.push(card);
        }
        let parse = |catalog: &[NormalizedCardRecord]| parser.with_catalog(catalog).parse(&owner);
        let result = parse(&cards);
        assert!(result.fully_parsed(), "{result:?}");
        let activated = json!(result.abilities[0][0].ast[0]);
        assert_eq!(activated["timing"], "SORCERY");
        let params = &activated["effect"][0]["params"];
        assert_eq!(params["paymentOrder"], json!(SPECIALIZATION_ORDER));
        let options = activated["cost"][1]["options"].as_array().unwrap();
        assert_eq!(options.len(), 5);
        for (i, color) in SPECIALIZATION_ORDER.iter().enumerate() {
            assert_eq!(params["variants"][*color], cards[5 - i].card_def_id);
            assert_eq!(
                options[i]["selector"]["conditions"][1]["value"]["name"],
                SPECIALIZATION[i].2
            );
        }
        let triggered = parser.with_catalog(&cards).parse(&cards[1]);
        assert!(triggered.fully_parsed(), "{triggered:?}");
        let triggers = json!(triggered.abilities[0][0].ast);
        assert_eq!(triggers[0]["trigger"]["event"]["kind"], "ENTERS");
        assert_eq!(triggers[1]["trigger"]["event"]["kind"], "SPECIALIZED");
        assert!(!parse(&cards[1..5]).fully_parsed());
        let mut bad = cards.clone();
        bad[1].all_parts.clear();
        assert!(!parse(&bad).fully_parsed());
        bad = cards.clone();
        bad[1].faces[0].colors = cards[2].faces[0].colors;
        assert!(!parse(&bad).fully_parsed());
        bad = cards.clone();
        bad[3].digital_only = false;
        assert!(!parse(&bad).fully_parsed());
        let mut other = cards[2].clone();
        other.card_def_id = "synthetic.duplicate".into();
        cards.push(other);
        assert!(!parse(&cards).fully_parsed());
    }

    /// REQ-ING-004, CR 201.5c. A version that a legend specializes into has neither the keyword nor
    /// a word about it, and shares its short name with the others.
    #[test]
    fn req_ing_004_short_name_among_specialized_versions() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let read = |name: &str, digital: bool, text: &str| {
            let card = normalize_card(&json!({
                "oracle_id":"00000000-0000-0000-0000-000000000480","digital":digital,
                "layout":"normal","name":name,"type_line":"Legendary Creature",
                "mana_cost":"{2}{U}","power":"2","toughness":"3","colors":["U"],"oracle_text":text,
                "all_parts":[{"component":"combo_piece","name":"Zyxqwv, First Version"}]
            }))
            .unwrap();
            parser.parse(&card).fully_parsed()
        };
        let text = "When Zyxqwv dies, draw a card.";
        for name in ["Zyxqwv, Second Version", "Zyxqwv of the Second Version"] {
            assert!(read(name, true, text), "{name}");
        }
        assert!(!read("Zyxqwv, Second Version", false, text));
        assert!(!read(
            "Zyxqwv, Second Version",
            true,
            "When Zyxqwv, First Version dies, draw a card.\nWhen Zyxqwv dies, draw a card."
        ));
    }

    /// REQ-ING-006. The card data gives some cards that conjure as paper cards.
    #[test]
    fn req_ing_006_perpetual_changes_on_a_card_that_conjures() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let text = "Conjure a card named Synthetic Seeker into your hand.\n\
            Target creature perpetually gains lifelink.";
        for (word, read) in [("Conjure", true), ("Perpetual", false)] {
            let mut input = example(text, word);
            input.digital_only = false;
            let lines = &parser.parse(&input).abilities[0];
            assert_eq!(!lines[1].ast.is_empty(), read, "{word}");
        }
    }

    #[test]
    fn req_ing_009_single_use_boons_delay_targets_and_subjects() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for rule in [
            "When you gain life, target player draws a card.",
            "When you cast a creature spell, it perpetually gets +2/+1.",
            "When you cast an instant spell, you may pay {2}. If you do, draw a card.",
            "When you cast a creature spell, that creature enters with an additional haste counter and a reach counter on it.",
        ] {
            let text = format!(r#"You get a one-time boon with "{rule}""#);
            let mut input = example(&text, "Boon");
            let card = parser.parse(&input);
            assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
            let ast = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            assert!(ast.get("targets").is_none());
            let delay = &ast["effect"][0];
            assert_eq!(delay["op"], "CREATE_DELAYED_TRIGGER");
            assert_eq!(delay["oneShot"], true);
            assert!(delay.get("thisTurn").is_none());
            if rule.contains("target") {
                assert_eq!(delay["targets"][0]["slot"], 0);
            } else if rule.contains("enters") {
                let binding = &delay["trigger"]["event"]["bind"]["object"];
                let change = &delay["effect"][0]["effects"][0];
                assert_eq!(binding, "$enteringSpell");
                assert_eq!(&change["affected"]["var"], binding);
                assert_eq!(
                    change["modification"]["ability"]["replaceWith"][1]["set"]["counterKind"],
                    "reach"
                );
            } else if rule.contains("perpetually") {
                assert_eq!(
                    delay["effect"][0]["params"]["objects"]["var"],
                    "$boonSubject"
                );
            } else {
                assert_eq!(delay["effect"][0]["op"], "UNLESS");
            }
            // The boon itself isn't digital, but a perpetual change is.
            input.digital_only = false;
            let paper = parser.parse(&input).fully_parsed();
            assert_eq!(paper, !rule.contains("perpetually"), "{text}");
        }
        for t in [
            r#"You get a one-time boon with "Draw a card.""#,
            r#"You get a zero-time boon with "Whenever a creature enters, draw a card.""#,
        ] {
            assert!(!parser.parse(&example(t, "Boon")).fully_parsed(), "{t}");
        }
        for (t, member) in [
            (
                r#"You get a two-time boon with "Whenever a creature enters, draw a card.""#,
                "uses",
            ),
            (
                r#"You get a one-time boon with "When you gain life, if you control a creature, draw a card.""#,
                "interveningIf",
            ),
        ] {
            let card = parser.parse(&example(t, "Boon"));
            assert!(card.fully_parsed(), "{t}: {:?}", card.abilities);
            let ast = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            let delay = &ast["effect"][0];
            assert_eq!(delay["boon"], true);
            assert_eq!(delay.get("oneShot").is_none(), member == "uses");
            assert!(delay.get(member).is_some(), "{t}");
        }
    }

    #[test]
    fn req_ing_009_perpetual_delta_counts_and_typed_cards() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let parse = |text: &str| {
            let result = parser.parse(&example(text, "Perpetual"));
            assert!(result.fully_parsed(), "{text}: {:?}", result.abilities);
            serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap()
        };
        let ast = parse(
            "Whenever you gain life, a random artifact creature card in your hand perpetually gets +X/-X, where X is the amount of life you gained.",
        );
        let delta = &ast["effect"][0]["params"];
        assert_eq!(ast["trigger"]["event"]["bind"]["amount"], "$eventAmount");
        assert_eq!(delta["powerChange"]["MEMORY"], "event.amount");
        assert_eq!(delta["toughnessChange"]["MATH"]["lhs"]["LITERAL"], -1);
        assert_eq!(delta["choose"], "RANDOM");
        let ast = parse("Target creature perpetually gets +X/+0, where X is its toughness.");
        assert_eq!(ast["effect"][0]["params"]["powerChange"]["ATTR"]["slot"], 0);
        let ast = parse("Choose a party creature card in your hand. It perpetually gets +2/+3.");
        let edit = &ast["effect"][0]["params"];
        assert_eq!(edit["power"], 2);
        assert_eq!(edit["choose"], "ONE");
        assert_eq!(
            edit["objects"].to_string().matches("HAS_SUBTYPE").count(),
            4
        );
        let ast = parse("All cards you own named Synthetic Seeker perpetually get +1/+2.");
        let filter = &ast["effect"][0]["params"]["objects"];
        assert_eq!(filter["conditions"][2]["value"]["name"], "Synthetic Seeker");
        for t in [
            "Whenever an opponent loses life, target creature perpetually gets +X/+X, where X is the amount of life you gained.",
            "Target creature perpetually gets +X/+X, where X is the amount of life you lost.",
            "Target creature perpetually gets +X/+X, where X is twice your deck size.",
        ] {
            assert!(
                !parser.parse(&example(t, "Perpetual")).fully_parsed(),
                "{t}"
            );
        }
    }

    /// REQ-ING-009, REQ-FMT-004. CR 400.7j, 118.9a.
    #[test]
    fn req_ing_009_cast_for_alternative_returns_the_public_card_before_editing() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (keyword, origin) in [("warp", ""), ("dash", " from your hand")] {
            let text = format!(
                "When you cast a spell for its {keyword} cost{origin}, return Synthetic Seeker from your graveyard to the battlefield. It perpetually gets +5/+1."
            );
            let result = parser.parse(&example(&text, "Perpetual"));
            assert!(result.fully_parsed(), "{text}: {:?}", result.abilities);
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            assert_eq!(ast["functionsIn"], json!(["GRAVEYARD"]));
            assert_eq!(
                ast["trigger"]["event"]["filters"]["alternativeCost"],
                keyword
            );
            let chain = &ast["effect"][0];
            assert_eq!(chain["op"], "FOLLOW_MOVE");
            assert_eq!(chain["body"][0]["toZone"], "BATTLEFIELD");
            assert_eq!(chain["body"][0]["objects"]["ref"], "SELF");
            assert_eq!(chain["body"][1]["params"]["objects"]["var"], chain["bind"]);
            assert_eq!(chain["body"][1]["params"]["power"], 5);
        }
        for t in [
            "When you cast a spell for its kicker cost, draw a card.",
            "When you cast a spell for its unlisted cost, draw a card.",
        ] {
            assert!(!parser.parse(&example(t, "")).fully_parsed(), "{t}");
        }
    }

    #[test]
    fn req_ing_009_perpetual_edits_bind_only_the_selected_card() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let effect = |text: &str| {
            let result = parser.parse(&example(text, "Perpetual"));
            assert!(result.fully_parsed(), "{text}: {:?}", result.abilities);
            serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap()["effect"].clone()
        };
        let random = effect(
            "Target opponent reveals a creature card at random from their hand. It perpetually gets +2/+3.",
        );
        assert_eq!(random[0]["choice"]["random"], true);
        let params = &random[0]["body"][1]["params"];
        assert_eq!(params["objects"]["var"], "$shown");
        assert_eq!(params["toughness"], 3);
        for (text, kind) in [
            ("{2}: Draw a card.", "ACTIVATED"),
            ("When you cast this spell, draw a card.", "TRIGGERED"),
            ("This permanent enters tapped.", "REPLACEMENT"),
            ("This spell costs {2} more to cast.", "STATIC"),
        ] {
            let printed = format!(
                r#"Target player reveals all nonland cards in their hand. Choose one of them. That card perpetually gains "{text}""#
            );
            let steps = effect(&printed);
            let edit = &steps[1]["body"][0]["params"];
            assert_eq!(edit["objects"]["var"], "$edited");
            assert_eq!(edit["abilities"][0]["kind"], kind, "{printed}");
        }
        for text in [
            r#"Target creature perpetually gains "Draw a card.""#,
            r#"Target creature perpetually gains "When you cast this spell, distort something.""#,
            "Target player reveals two cards at random from their hand. It perpetually gets +1/+1.",
        ] {
            assert!(
                !parser.parse(&example(text, "Perpetual")).fully_parsed(),
                "{text}"
            );
        }
    }

    #[test]
    fn req_ing_006_intensity_reads_and_mutations() {
        let config = TokenizerConfig::default();
        let g = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for body in [
            "Draw a number of cards equal to Synthetic Seeker's intensity.\nAll Chorus cards you own intensify.",
            "Synthetic Seeker deals damage equal to its intensity to any target.\nCards you own named Synthetic Seeker intensify.",
            "Conjure X cards named Synthetic Seeker onto the battlefield, where X is Synthetic Seeker's intensity.\nAll Chorus cards you own intensify.",
        ] {
            let mut input = example(&format!("Starting intensity 2\n{body}"), "Intensity");
            let parsed = g.parse(&input);
            assert!(parsed.fully_parsed(), "{body}: {:?}", parsed.abilities);
            input.digital_only = false;
            assert!(!g.parse(&input).fully_parsed());
            // Without a printed amount it starts at 0.
            assert!(g.parse(&example(body, "Intensity")).fully_parsed());
        }
    }

    #[test]
    fn intensity_markers_must_be_unique_and_structural() {
        let config = TokenizerConfig::default();
        let g = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let duplicate = example(
            "Starting intensity 2\nStarting intensity 3\nSynthetic Seeker intensifies.",
            "Intensity",
        );
        assert!(!g.parse(&duplicate).fully_parsed());
        assert!(!uses_intensity(
            &json!({"name":"INTENSIFY","text":"STARTING_INTENSITY"})
        ));
        assert!(uses_intensity(
            &json!([{"body":[{"amount":{"MEMORY":"intensity"}}]}])
        ));
    }

    /// REQ-ING-006, REQ-FMT-004. Metadata alone does not execute a digital
    /// action or authorize it in a paper format.
    #[test]
    fn digital_actions_require_text_and_format() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (text, name, kind) in [
            ("Seek a nonland card.", "Seek", "SEEK"),
            (
                "Seek a land card and put it onto the battlefield tapped.",
                "Seek",
                "SEEK",
            ),
            (
                "Seek a creature card and put it onto the battlefield.",
                "Seek",
                "SEEK",
            ),
            (
                "Choose a creature card in your hand. It perpetually gains haste.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Creature cards in your library perpetually get +1/+1.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Creatures you control perpetually get +1/+1.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Target creature perpetually gains deathtouch and lifelink.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                r#"Target creature perpetually gains prismatic and "{T}: Draw a card.""#,
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Target creature's base power perpetually becomes 0.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Target creature perpetually loses all abilities.",
                "Perpetual",
                "PERPETUAL",
            ),
            ("Seek an instant or sorcery card.", "Seek", "SEEK"),
            ("Heist target opponent's library.", "Heist", "HEIST"),
            ("Double team", "Double team", "DOUBLE_TEAM"),
            (
                "Target creature perpetually gets +1/-2.",
                "Perpetual",
                "PERPETUAL",
            ),
            (
                "Conjure a duplicate of target creature into your hand.",
                "Conjure",
                "DUPLICATE",
            ),
            (
                "Conjure a card named Synthetic Seeker into your hand.",
                "Conjure",
                "CONJURE",
            ),
        ] {
            let mut input = example(text, name);
            let card = parser.parse(&input);
            let line = &card.abilities[0][0];
            assert!(
                card.fully_parsed(),
                "{text}: {line:?} {:?}",
                card.keywords.unsupported
            );
            assert_eq!(line.required_native, ["native.digital"]);
            let ast = serde_json::to_value(&line.ast[0]).unwrap();
            let params = &ast["effect"][0]["params"];
            assert_eq!(params["kind"], kind);
            if kind == "DOUBLE_TEAM" {
                assert_eq!(ast["trigger"]["event"]["kind"], "ATTACKS");
            }
            if kind == "SEEK" {
                assert_eq!(params["objects"]["zones"][0], "LIBRARY");
            }
            if text.starts_with("Choose a creature") {
                assert_eq!(params["choose"], "ONE");
                assert_eq!(params["keywords"][0], "HASTE");
                assert_eq!(params["objects"]["zones"][0], "HAND");
                assert_eq!(
                    params["objects"]["conditions"][0]["player"]["ref"],
                    "CONTROLLER"
                );
            }
            if text.contains("prismatic and") {
                assert_eq!(params["keywords"], json!(["PRISMATIC"]));
                assert_eq!(params["abilities"][0]["kind"], "ACTIVATED");
            }
            if text.ends_with("battlefield tapped.") {
                assert_eq!(params["putOntoBattlefield"], "TAPPED");
            }
            if kind == "HEIST" {
                assert_eq!(params["player"]["slot"], 0);
            }
            if kind == "CONJURE" {
                assert_eq!(params["definition"], input.card_def_id);
            }
            // Conjuring is also read on a card that the data doesn't flag; a perpetual change isn't.
            input.digital_only = false;
            let conjures = matches!(kind, "CONJURE" | "DUPLICATE" | "CONJURE_RANDOM")
                && params.get("thenEdit").is_none();
            assert_eq!(parser.parse(&input).fully_parsed(), conjures, "{text}");
        }
        assert!(
            !parser
                .parse(&example("Draw a card.", "Seek"))
                .fully_parsed()
        );
        assert!(
            !parser
                .parse(&example(
                    "Seek a land card and put it onto the battlefield attacking.",
                    "Seek"
                ))
                .fully_parsed()
        );
    }

    /// REQ-ING-006. Never guess between two definitions with the same name.
    #[test]
    fn conjure_requires_unique_definition() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let input = example(
            "Conjure two cards named Test Beacon into your graveyard.",
            "Conjure",
        );
        let mut other = example("Seek a card.", "Seek");
        other.name = "Test Beacon".into();
        other.faces[0].name = other.name.clone();
        other.card_def_id = "test.beacon".into();
        assert!(!parser.parse(&input).fully_parsed());
        let card = parser
            .with_catalog(&[input.clone(), other.clone()])
            .parse(&input);
        assert!(card.fully_parsed(), "{:?}", card.abilities[0]);
        let ast = serde_json::to_value(&card.abilities[0][0].ast).unwrap();
        assert_eq!(ast[0]["effect"][0]["params"]["count"]["LITERAL"], 2);
        assert_eq!(
            ast[0]["effect"][0]["params"]["definition"],
            other.card_def_id
        );
        let mut conflict = other.clone();
        conflict.card_def_id = "test.other".into();
        assert!(
            !parser
                .with_catalog(&[other, conflict])
                .parse(&input)
                .fully_parsed()
        );
    }
    /// REQ-ING-006, REQ-FMT-004. No guessed cards or silent narrowing of
    /// a spellbook. Art inserts do not invalidate a unique physical card.
    #[test]
    fn req_ing_009_linked_digital_results() {
        use crate::import::mtgjson::Atomic;
        let config = TokenizerConfig::default();
        let mut parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let mut entry = example("Seek a card.", "Seek");
        entry.name = "Synthetic Journal".into();
        entry.faces[0].name = entry.name.clone();
        entry.card_def_id = "test.journal".into();
        for (line, annotation, field, value) in [
            (
                "Seek a creature card. That card perpetually gets +2/+3.",
                "Seek",
                "/params/thenEdit/power",
                json!(2),
            ),
            (
                "Seek two cards. They perpetually gain haste.",
                "Seek",
                "/params/thenEdit/keywords",
                json!(["HASTE"]),
            ),
            (
                "Heist target opponent's library twice.",
                "Heist",
                "/times/LITERAL",
                json!(2),
            ),
            (
                "Draft a card from Synthetic Seeker's spellbook and put it onto the battlefield.",
                "Draft from a spellbook",
                "/params/putOntoBattlefield",
                json!("UNTAPPED"),
            ),
            (
                "Draft a card from Synthetic Seeker's spellbook twice, then put one of those cards onto the battlefield tapped.",
                "Draft from a spellbook",
                "/params/chooseOne",
                json!(true),
            ),
            (
                "Draft a card from Synthetic Seeker's spellbook. It perpetually gains flying.",
                "Draft from a spellbook",
                "/params/thenEdit/keywords",
                json!(["FLYING"]),
            ),
            (
                "Conjure two cards named Synthetic Journal into your library. They perpetually gain storm. Then shuffle.",
                "Conjure",
                "/body/0/params/thenEdit/keywords",
                json!(["STORM"]),
            ),
            (
                "Conjure Synthetic Seeker's spellbook into your library twice, then shuffle.",
                "Conjure",
                "/body/0/body/0/params/all",
                json!(true),
            ),
            (
                "Conjure a duplicate of target creature into your hand. The duplicate perpetually gains flying.",
                "Conjure",
                "/params/thenEdit/keywords",
                json!(["FLYING"]),
            ),
            (
                "Conjure a duplicate of target creature into your hand. That duplicate perpetually gains prismatic.",
                "Conjure",
                "/params/thenEdit/keywords",
                json!(["PRISMATIC"]),
            ),
        ] {
            let mut input = example(line, annotation);
            if line.contains("perpetually") {
                input.keywords.push("Perpetual".into());
            }
            let records = [input.clone(), entry.clone()];
            let atomic = Atomic {
                by_source_id: BTreeMap::from([(
                    input.card_def_id.clone(),
                    vec![json!({"relatedCards":{"spellbook":[entry.name]}})],
                )]),
                invalid_entries: 0,
            };
            assert_eq!(parser.load_spellbooks(&atomic, &records), 1);
            let result = parser.with_catalog(&records).parse(&input);
            assert!(
                result.fully_parsed(),
                "{line}: {:?} {:?}",
                result.abilities,
                result.keywords.unsupported
            );
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            let action = &ast["effect"][0];
            assert_eq!(action.pointer(field), Some(&value), "{line}: {action}");
            if line.ends_with("shuffle.") {
                assert_eq!(action["body"][1]["op"], "SHUFFLE");
            }
        }
        for line in [
            "Seek two cards. That card perpetually gains flying.",
            "Seek a card. The duplicate perpetually gains haste.",
            "Seek a card. That duplicate perpetually gains haste.",
            "Seek a creature card. It perpetually gains an unknown ability.",
            "Seek a creature card. It perpetually gains flying. Then shuffle.",
        ] {
            let input = example(line, "Seek");
            assert!(!parser.parse(&input).fully_parsed(), "{line}");
        }
    }

    #[test]
    fn draft_requires_complete_unambiguous_book() {
        use crate::import::mtgjson::Atomic;
        let config = TokenizerConfig::default();
        let mut parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let input = example(
            "Draft a card from Synthetic Seeker's spellbook.",
            "Draft from a spellbook",
        );
        let mut entry = example("Seek a card.", "Seek");
        entry.name = "Test Journal".into();
        entry.faces[0].name = entry.name.clone();
        entry.card_def_id = "test.journal".into();
        let mut insert = entry.clone();
        insert.card_def_id = "test.insert".into();
        insert.layout = "art_series".into();
        let records = [input.clone(), entry.clone(), insert.clone()];
        let source = |names: Value| Atomic {
            by_source_id: BTreeMap::from([(
                input.card_def_id.clone(),
                vec![json!({"relatedCards":{"spellbook":names}})],
            )]),
            invalid_entries: 0,
        };
        assert!(!parser.with_catalog(&records).parse(&input).fully_parsed());
        for bad in [
            json!([]),
            json!(null),
            json!(["Missing"]),
            json!(["Test Journal", "Missing"]),
            json!(["Test Journal", "Test Journal"]),
        ] {
            assert_eq!(parser.load_spellbooks(&source(bad), &records), 0);
            assert!(!parser.with_catalog(&records).parse(&input).fully_parsed());
        }
        let valid = source(json!(["Test Journal"]));
        assert_eq!(parser.load_spellbooks(&valid, &records), 1);
        let result = parser.with_catalog(&records).parse(&input);
        assert!(result.fully_parsed(), "{:?}", result.abilities[0]);
        let text = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
        assert_eq!(
            text["effect"][0]["params"]["pool"],
            json!([entry.card_def_id])
        );
        // "It" is the drafted card, which the words alone don't exile.
        let mut exiled = input.clone();
        exiled.faces[0].rules_text =
            Some("Draft a card from Synthetic Seeker's spellbook, then exile it.".into());
        assert!(!parser.with_catalog(&records).parse(&exiled).fully_parsed());
        insert.layout = "normal".into();
        let mut records = [input.clone(), insert, entry];
        assert_eq!(parser.load_spellbooks(&valid, &records), 0);
        // A card that no format allows doesn't take the name of one that a format allows.
        for (at, loaded) in [(2, 1), (1, 0)] {
            records[at].legalities = BTreeMap::from([("test".into(), "legal".into())]);
            assert_eq!(parser.load_spellbooks(&valid, &records), loaded);
            records.reverse();
            assert_eq!(parser.load_spellbooks(&valid, &records), loaded);
            records.reverse();
        }
    }

    /// REQ-ING-006, REQ-FMT-004. The book belongs to the granting card.
    /// A quoted grant must pass the same catalog guards.
    #[test]
    fn req_ing_006_granted_spellbook_is_linked_before_registration() {
        use crate::import::mtgjson::Atomic;
        let config = TokenizerConfig::default();
        let mut parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let mut input = example(
            r#"Creatures you control have "When this creature enters, conjure a random card from the field notes spellbook into your hand.""#,
            "Conjure",
        );
        input.faces[0].card_types = vec!["Enchantment".into()];
        let mut entry = example("Seek a card.", "Seek");
        entry.name = "Synthetic Journal".into();
        entry.faces[0].name = entry.name.clone();
        entry.card_def_id = "test.journal".into();
        let records = [input.clone(), entry.clone()];
        let source = |names: Value| Atomic {
            by_source_id: BTreeMap::from([(
                input.card_def_id.clone(),
                vec![json!({"relatedCards":{"spellbook":names}})],
            )]),
            invalid_entries: 0,
        };
        assert_eq!(
            parser.load_spellbooks(&source(json!([entry.name, "Missing"])), &records),
            0
        );
        assert!(!parser.with_catalog(&records).parse(&input).fully_parsed());
        assert_eq!(
            parser.load_spellbooks(&source(json!([entry.name])), &records),
            1
        );
        let linked = parser.with_catalog(&records);
        let parsed = linked.parse(&input);
        assert!(parsed.fully_parsed(), "{parsed:?}");
        let grant = &parsed.abilities[0][0];
        assert_eq!(grant.required_native, ["native.digital"]);
        let ast = json!(grant.ast[0]);
        let params = &ast["effects"][0]["modification"]["ability"]["effect"][0]["params"];
        assert_eq!(params["pool"], json!([entry.card_def_id]));
        assert_eq!(params["spellbook"], input.card_def_id);
        input.digital_only = false;
        input.keywords.clear();
        // The card data doesn't flag every card that conjures.
        assert!(linked.parse(&input).fully_parsed());
    }

    #[test]
    fn req_ing_006_whole_book_and_one_final_shuffle() {
        use crate::import::mtgjson::Atomic;
        let config = TokenizerConfig::default();
        let mut parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let mut entry = example("Seek a card.", "Seek");
        entry.name = "Synthetic Journal".into();
        entry.faces[0].name = entry.name.clone();
        entry.card_def_id = "test.journal".into();
        for (line, random, zone) in [
            (
                "Conjure a random card from Synthetic Seeker's spellbook into your hand.",
                true,
                "HAND",
            ),
            (
                "Conjure a card of your choice from the field notes spellbook into exile.",
                false,
                "EXILE",
            ),
        ] {
            let input = example(line, "Conjure");
            let records = [input.clone(), entry.clone()];
            let source = Atomic {
                by_source_id: BTreeMap::from([(
                    input.card_def_id.clone(),
                    vec![json!({"relatedCards":{"spellbook":[entry.name]}})],
                )]),
                invalid_entries: 0,
            };
            assert_eq!(parser.load_spellbooks(&source, &records), 1);
            let result = parser.with_catalog(&records).parse(&input);
            assert!(result.fully_parsed(), "{line}: {:?}", result.abilities);
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            let params = &ast["effect"][0]["params"];
            assert_eq!(params["kind"], "CONJURE_FROM_BOOK");
            assert_eq!(params["random"], random);
            assert_eq!(params["zone"], zone);
            assert_eq!(params["pool"], json!([entry.card_def_id]));
            assert_eq!(
                parser.load_spellbooks(&source, std::slice::from_ref(&input)),
                0
            );
            assert!(!parser.with_catalog(&records).parse(&input).fully_parsed());
        }
        let input = example(
            "Conjure four cards named Synthetic Journal into your library, then shuffle.",
            "Conjure",
        );
        let result = parser.with_catalog(&[input.clone(), entry]).parse(&input);
        assert!(result.fully_parsed(), "{:?}", result.abilities);
        let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
        let pair = &ast["effect"][0]["body"];
        assert_eq!(pair[0]["params"]["count"]["LITERAL"], 4);
        assert_eq!(pair[0]["params"]["zone"], "LIBRARY");
        assert_eq!(pair[1]["op"], "SHUFFLE");
    }

    /// REQ-ING-006. Keyword annotations overlap. Clearing a marker
    /// requires a compiled action, a bound event or an actual ability word.
    #[test]
    fn req_ing_006_keyword_overlaps_do_not_hide_unparsed_actions() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (text, tag, extra, digital) in [
            (
                "Seek out — Whenever you draw your second card each turn, draw a card.",
                "Seek out",
                Some("Seek"),
                false,
            ),
            ("Double team", "Double team", Some("Conjure"), true),
            (
                "Whenever you face a dilemma, draw a card.",
                "Face a dilemma",
                None,
                false,
            ),
            (
                "At the beginning of each end step, if you faced a dilemma this turn, draw a card.",
                "Face a dilemma",
                None,
                false,
            ),
        ] {
            let mut input = example(text, tag);
            if let Some(word) = extra {
                input.keywords.push(word.into());
            }
            input.digital_only = digital;
            let result = parser.parse(&input);
            assert!(
                result.fully_parsed(),
                "{text}: {:?} {:?}",
                result.keywords.unsupported,
                result.abilities
            );
        }
        for tag in ["Seek", "Conjure", "Face a dilemma"] {
            let mut input = example("Draw a card.", tag);
            input.keywords.push("Seek out".into());
            assert!(!parser.parse(&input).fully_parsed(), "{tag}");
        }
    }

    #[test]
    fn req_ing_006_digital_windows_and_alternative_names() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let make = |name: &str, id: &str| {
            let mut sample = example("Seek a card.", "Seek");
            sample.name = name.into();
            sample.faces[0].name = name.into();
            sample.card_def_id = id.into();
            sample
        };
        let cards = [
            make("North Lamp", "test.north"),
            make("South Lamp", "test.south"),
        ];
        let parser = parser.with_catalog(&cards);
        let effect = |text: &str, marker: &str| {
            let result = parser.parse(&example(text, marker));
            assert!(result.fully_parsed(), "{text}: {:?}", result.abilities);
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            ast["effect"].clone()
        };
        let seek = effect(
            "Seek an artifact card from among the top ten cards of your library, then shuffle.",
            "Seek",
        );
        let batch = &seek[0]["body"];
        assert_eq!(batch[0]["params"]["top"], 10);
        assert_eq!(batch[1]["op"], "SHUFFLE");
        assert_eq!(batch.as_array().unwrap().len(), 2);
        let named = effect(
            "Conjure two cards named North Lamp into the top five cards of your library at random.",
            "Conjure",
        );
        assert_eq!(named[0]["params"]["zone"]["RANDOM_TOP"], 5);
        assert_eq!(named[0]["params"]["count"]["LITERAL"], 2);
        let choices = effect(
            "Conjure a card named North Lamp or a card named South Lamp into your hand.",
            "Conjure",
        );
        let modes = &choices[0]["modes"];
        assert_eq!(modes[0]["effect"][0]["params"]["definition"], "test.north");
        assert_eq!(modes[1]["effect"][0]["params"]["definition"], "test.south");
        let entry = effect(
            "Conjure a card named North Lamp onto the battlefield tapped.",
            "Conjure",
        );
        assert_eq!(entry[0]["params"]["zone"], "BATTLEFIELD_TAPPED");
        for text in [
            "Conjure two cards named North Lamp into the top one cards of your library at random.",
            "Conjure a card named North Lamp or a card named Unknown into your hand.",
            "Conjure a card named North Lamp into the top 0 cards of your library at random.",
        ] {
            assert!(
                !parser.parse(&example(text, "Conjure")).fully_parsed(),
                "{text}"
            );
        }
        for text in [
            "Seek a card with mana value equal to that damage.",
            "Seek a card with lesser mana value.",
            "Each player seeks a card from among the top ten cards of your library, then shuffle.",
        ] {
            assert!(
                !parser.parse(&example(text, "Seek")).fully_parsed(),
                "{text}"
            );
        }
    }

    #[test]
    fn req_ing_006_digital_relative_values() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (text, keyword) in [
            (
                "When ~ enters, exile up to one target creature. Its controller seeks a creature card.",
                "CONTROLLER_OF",
            ),
            (
                "Whenever ~ deals combat damage to a player, seek a card with mana value equal to that damage.",
                "event.amount",
            ),
            (
                "Counter target spell. Seek a card with the same mana value as that spell.",
                "MANA_VALUE",
            ),
            (
                "Whenever you cast a creature spell, seek a creature card with lesser mana value, then put it onto the battlefield.",
                "$triggerSubject",
            ),
        ] {
            let result = parser.parse(&example(text, "Seek"));
            let ast = serde_json::to_value(&result.abilities[0][0].ast).unwrap();
            assert!(
                result.fully_parsed() && ast.to_string().contains(keyword),
                "{text} {ast}"
            );
        }
    }

    #[test]
    fn req_ing_006_digital_counts_subjects_and_follow_up() {
        let config = TokenizerConfig::default();
        let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let params = |text: &str| {
            let result = parser.parse(&example(text, "Seek"));
            assert!(result.fully_parsed(), "{text}: {:?}", result.abilities);
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            ast["effect"][0]["params"].clone()
        };
        let seek = params("Seek two Forest cards and put them onto the battlefield tapped.");
        assert_eq!(seek["count"]["LITERAL"], 2);
        assert_eq!(seek["putOntoBattlefield"], "TAPPED");
        assert_eq!(
            params("Seek two cards, then exile them.")["thenMoveTo"],
            "EXILE"
        );
        assert_eq!(
            params("Seek a card and put it into your graveyard.")["thenMoveTo"],
            "GRAVEYARD"
        );
        assert_eq!(
            params("Each player seeks a nonland card.")["player"]["players"],
            "ALL_PLAYERS"
        );
        assert_eq!(params("Target opponent seeks a card.")["player"]["slot"], 0);
        assert!(
            !parser
                .parse(&example(
                    "Seek two instant cards and put them onto the battlefield.",
                    "Seek"
                ))
                .fully_parsed()
        );
        for (verb, name, event) in [
            ("seek", "Seek", "SOUGHT"),
            ("conjure", "Conjure", "CONJURED"),
        ] {
            let mut input = example(
                &format!("Whenever you {verb} one or more cards, you gain 1 life."),
                name,
            );
            let result = parser.parse(&input);
            assert!(result.fully_parsed(), "{:?}", result.abilities);
            let ast = serde_json::to_value(&result.abilities[0][0].ast[0]).unwrap();
            assert_eq!(ast["trigger"]["event"]["kind"], event);
            assert_eq!(ast["trigger"]["event"]["batch"], "ONE_OR_MORE");
            input.digital_only = false;
            assert_eq!(parser.parse(&input).fully_parsed(), verb == "conjure");
        }
    }
}
