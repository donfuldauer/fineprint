// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The check that every token instruction of a definition can be read and its token built, and that
//! every modification of characteristics, every granted keyword and every destination of a moved card
//! can be carried out, as far as the definition alone tells, whatever kind of ability holds it
//! (REQ-ING-007, REQ-ING-009, REQ-ING-010a). It also refuses a mode of a triggered ability that has
//! a cost, which nothing could charge (REQ-ING-008).
//!
//! The trial of the smoke test resolves only the spell, so it never creates the tokens and the
//! effects of the other abilities. This check builds each of them with the functions that play uses
//! and has no rules of its own about what a token, a modification, a keyword or a destination
//! may say.
//!
//! [`check`] walks over the JSON of an ability. [`build`] reads what a token instruction says and
//! [`refused`] what an effect or a modification says. [`misplaced`] reads where an instruction or a
//! replacement sends a card. A check of another instruction belongs into one of them.
use super::tokens::{check_copy, token_card};
use crate::choice::{DefinitionError, Interrupt};
use crate::effects::{check_modifiers, copy_exceptions, destination, inline_spec, never_returns};
use crate::layers::statics::{check_resolved, check_static, defines_only_itself, granted_keyword};
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, Layer, StaticEffect};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL, CardFaceDSL};
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, Zone};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The deepest nesting that is searched, as in [`super::keyword_grants`]. The parser allows 127
/// levels of JSON; an expansion adds a few for each keyword inside another.
const MAX_DEPTH: usize = 512;

/// The keywords that were expanded. The parameters of a keyword occur in its expansion too, so
/// without this record nested keywords would double the work at each level.
type Seen = BTreeSet<(String, String)>;

/// `params` as text, without the ability ids, which an expansion rewrites.
fn anonymous(params: Option<&Value>) -> String {
    let mut out = params.cloned().unwrap_or_default();
    let mut todo = vec![&mut out];
    while let Some(v) = todo.pop() {
        match v {
            Value::Object(map) => {
                map.remove("abilityId");
                todo.extend(map.values_mut());
            }
            Value::Array(items) => todo.extend(items),
            _ => {}
        }
    }
    out.to_string()
}

/// What `map` says in its member `key`, if that is an object.
fn member(map: &Map<String, Value>, key: &str) -> Option<BTreeMap<String, Value>> {
    let members = map.get(key)?.as_object()?;
    Some(
        members
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// Whether the instruction `map` copies the object that a paradigm ability captured
/// (`World::resolve_spell_keyword`).
fn of_paradigm(map: &Map<String, Value>) -> bool {
    map.get("of")
        .and_then(|of| of.get("var"))
        .and_then(Value::as_str)
        == Some(super::spell_keywords::PARADIGM_OBJECT)
}

/// Reads the instruction `map` as play does, if it is one that creates tokens, and builds the
/// token that it describes (CR 111.3, 111.10, 707.9). A `tokenDef` depends on what else is
/// registered, so it is left to play.
fn build(map: &Map<String, Value>) -> Result<(), Interrupt> {
    match map.get("op").and_then(Value::as_str) {
        Some("CREATE_TOKEN") => {
            if let Some(modifiers) = member(map, "modifiers") {
                check_modifiers(&modifiers)?;
            }
            if let Some(spec) = member(map, "inline") {
                token_card(&inline_spec(&spec)?)?;
            }
        }
        Some("CREATE_PREDEFINED_TOKEN") => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str)
                && let Ok(vocabulary) = RulesVocabulary::bundled()
                && vocabulary.token(kind).is_none()
            {
                let why = format!("unknown predefined token `{kind}`");
                return Err(DefinitionError::new(why).into());
            }
        }
        // CR 702.192a. Its own procedure makes the copy of a paradigm spell, which is no token.
        Some("CREATE_COPY_TOKEN") if !of_paradigm(map) => {
            if let Some(except) = member(map, "except") {
                check_copy(&copy_exceptions(&except)?)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Why `build` failed.
fn reason(e: Interrupt) -> String {
    match e {
        Interrupt::Error(e) => e.explain(),
        Interrupt::Pending(_) => "a token definition asks for a choice".into(),
    }
}

/// Why play would leave out the characteristic effects of `map`, if that is a CREATE_CONTINUOUS_EFFECT
/// or a static ability that `installed` says play installs (REQ-ING-008, REQ-LAYER-003). The effects
/// of one ability or instruction are judged together, as play registers them (CR 613.6).
fn refused_effects(map: &Map<String, Value>, installed: bool) -> Option<String> {
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    // An ability or an effect that the DSL can't read is refused with the modification or the
    // keyword that holds it. Everywhere else nothing reads it.
    if text("kind") == Some("STATIC") && installed {
        let ability = serde_json::from_value(Value::Object(map.clone())).ok()?;
        let AbilityAST::Static(a): AbilityAST = ability else {
            return None;
        };
        return check_static(&a).err();
    }
    if text("op") == Some("CREATE_CONTINUOUS_EFFECT") {
        let effects = serde_json::from_value::<Vec<StaticEffect>>(map.get("effects")?.clone());
        return check_resolved(&effects.ok()?).err();
    }
    None
}

/// The selector `v` as the DSL reads it. A filter writes the members of its predicate beside its
/// own, so the JSON alone doesn't tell a reference from a filter that names one.
fn selector(v: &Value) -> Option<ObjectSelectorAST> {
    serde_json::from_value(v.clone()).ok()
}

/// Whether `s` itself names the stack among its zones, without its predicates.
fn lists_stack(s: &ObjectSelectorAST) -> bool {
    let ObjectSelectorAST::Filter(f) = s else {
        return false;
    };
    f.zones.as_ref().is_some_and(|z| z.contains(&Zone::Stack))
}

/// The target slots that `v` declares itself and whether each can hold an object on the stack.
fn declared(v: &Value) -> BTreeMap<u64, bool> {
    let mut slots = BTreeMap::new();
    for t in v
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(slot) = t.get("slot").and_then(Value::as_u64) {
            let read = t.get("selector").and_then(selector);
            *slots.entry(slot).or_default() |= read.as_ref().is_some_and(lists_stack);
        }
    }
    slots
}

/// The target slots that an ability or a mode declares for the instructions in it.
struct Scope {
    /// The index of the scope around it.
    outer: Option<usize>,
    slots: BTreeMap<u64, bool>,
}

/// The scopes of an ability. Each part of it knows the index of its own, so no slot is copied for
/// what is nested in it.
#[derive(Default)]
struct Scopes(Vec<Scope>);

impl Scopes {
    /// The scope of what `v` holds, where `v` is in the scope `outer`.
    fn enter(&mut self, v: &Value, outer: Option<usize>) -> Option<usize> {
        // An ability has its own targets, and so has the one that a granted keyword stands for.
        let own = v.get("abilityId").is_some()
            || v.get("op").and_then(Value::as_str) == Some("ADD_KEYWORD");
        let outer = outer.filter(|_| !own);
        let mut slots = declared(v);
        // The effect of a modal ability can also name a slot of its chosen modes
        // (`Script::select`). In a mode its own slots come first.
        let mut chosen = BTreeMap::new();
        let modes = v.get("modes").and_then(|set| set.get("modes"));
        for mode in modes.and_then(Value::as_array).into_iter().flatten() {
            for (slot, stack) in declared(mode) {
                *chosen.entry(slot).or_default() |= stack;
            }
        }
        for (slot, stack) in chosen {
            slots.entry(slot).or_insert(stack);
        }
        if slots.is_empty() {
            return outer;
        }
        self.0.push(Scope { outer, slots });
        Some(self.0.len() - 1)
    }

    /// Whether the nearest declaration of `slot` around the scope `at` names the stack.
    fn on_stack(&self, mut at: Option<usize>, slot: u64) -> bool {
        while let Some(scope) = at.and_then(|i| self.0.get(i)) {
            if let Some(stack) = scope.slots.get(&slot) {
                return *stack;
            }
            at = scope.outer;
        }
        false
    }
}

/// Why play would leave out `map` because of the zone that it moves a card to, now or when an exile
/// ends (REQ-DSL-009, REQ-DSL-010, CR 112.1, 601.2a, 610.3). `on_stack` tells whether a target slot
/// can hold an object on the stack.
pub(super) fn misplaced(
    map: &Map<String, Value>,
    on_stack: impl Fn(u64) -> bool,
) -> Option<String> {
    let op = map.get("op").and_then(Value::as_str)?;
    let to = match op {
        "MOVE" | "SEARCH_LIBRARY" => map.get("toZone")?,
        "MODIFY_EVENT" => map.get("set")?.get("to")?,
        "EXILE_UNTIL" => {
            let duration = serde_json::from_value::<DurationAST>(map.get("duration")?.clone());
            if duration.is_ok_and(|d| never_returns(&d)) {
                return None;
            }
            let spells = match selector(map.get("objects")?)? {
                ObjectSelectorAST::Ref(ReferenceAST::Target { slot }) => on_stack(slot.into()),
                objects => lists_stack(&objects),
            };
            return spells.then(|| format!("{op} from STACK: a spell can't return to this zone"));
        }
        _ => return None,
    };
    // Another name than that of a zone isn't judged here.
    let why = destination(op, Zone::from_wire(to.as_str()?)?).err()?;
    Some(format!("{why}: a card can't be moved to this zone"))
}

/// Why play would never offer a mode of `map`, if that is a triggered ability with a cost on a mode
/// (REQ-ING-008, REQ-DSL-006). CR 603.3c, 603.3d: only 601.2c-d apply to it after the modes are
/// announced, so no step determines or pays a cost (docs/DECISIONS.md "#447"). CR 700.2h: a spell
/// pays it as an additional cost, and so does an activated ability (CR 118.8a, 602.2b).
fn costed_mode(map: &Map<String, Value>) -> Option<String> {
    // The matcher of an event can have this kind too, but no modes.
    if map.get("kind").and_then(Value::as_str) != Some("TRIGGERED") {
        return None;
    }
    let modes = map.get("modes")?.get("modes")?.as_array()?;
    if !modes.iter().any(|m| m.get("cost").is_some()) {
        return None;
    }
    // Nothing reads an ability that the DSL can't read.
    let ability = serde_json::from_value(Value::Object(map.clone())).ok()?;
    let AbilityAST::Triggered(a) = ability else {
        return None;
    };
    let mode = a.modes?.modes.into_iter().find(|m| m.cost.is_some())?;
    Some(format!(
        "TRIGGERED ability {}: mode {} has a cost, which a triggered ability can't charge",
        a.base.ability_id, mode.id
    ))
}

/// Why play would leave out the continuous effects, the modification or a mode of the triggered
/// ability `map`, if it can never carry them out, or if they would make a match impossible to save
/// (REQ-ING-008).
fn refused(map: &Map<String, Value>, installed: bool) -> Option<String> {
    if let Some(why) = refused_effects(map, installed).or_else(|| costed_mode(map)) {
        return Some(why);
    }
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    // Also a grant in an effect of a keyword or of players, which no layer applies.
    if text("op") == Some("ADD_KEYWORD") {
        let members = map.iter().filter(|(k, _)| *k != "op");
        let members = members.map(|(k, v)| (k.clone(), v.clone())).collect();
        let why = granted_keyword(&members).err()?;
        return Some(format!("STATIC modification ADD_KEYWORD: {why}"));
    }
    // As `GameState::register_effect`.
    (text("type") == Some("CHAR")
        && text("layer") == Some(Layer::L7a.as_str())
        && map.get("isCDA") != Some(&Value::Bool(true)))
    .then(|| {
        let op = map.get("modification").and_then(|m| m.get("op"));
        let op = op.and_then(Value::as_str).unwrap_or_default();
        format!("STATIC modification {op}: an effect in layer 7a must define a characteristic")
    })
}

/// The abilities that a keyword stands for, if `map` has or grants one that wasn't expanded yet.
fn expansion(map: &Map<String, Value>, seen: &mut Seen) -> Vec<Value> {
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    if text("kind") != Some("KEYWORD") && text("op") != Some("ADD_KEYWORD") {
        return vec![];
    }
    let Some(name) = text("keyword") else {
        return vec![];
    };
    let params = map.get("params");
    if !seen.insert((name.to_owned(), anonymous(params))) {
        return vec![];
    }
    let mut k = KeywordInstanceAST::new(AbilityBase::new("search".to_owned()), name);
    k.params = params.and_then(|p| serde_json::from_value(p.clone()).ok());
    // [`refused`] reports a grant that can't work, and planning a printed keyword that can't.
    super::combat::ALL_KEYWORDS
        .expand(&k)
        .map(|e| e.abilities)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok())
        .collect()
}

/// Whether an object with the face `f` is never on the battlefield or among the cards of the command
/// zone whose static abilities play installs (CR 205.2a, 304.4, 307.4).
fn never_installed(f: &CardFaceDSL) -> bool {
    let types = ["Instant", "Sorcery", "Dungeon"];
    f.card_types.iter().any(|t| types.contains(&t.as_str()))
}

/// Reads every token instruction, every modification and every destination that `ability` of the
/// face `f` states or a keyword in it stands for. The result is why play would leave out another
/// part of it than a token, if it would.
fn check(f: &CardFaceDSL, ability: &AbilityAST, seen: &mut Seen) -> Result<Option<String>, String> {
    let root = serde_json::to_value(ability).map_err(|e| e.to_string())?;
    // CR 604.3, 113.6a. A card that is never installed applies such an ability to itself.
    let installed = !(never_installed(f) && defines_only_itself(ability, &f.text));
    let mut fault = None;
    let mut scopes = Scopes::default();
    let mut todo = vec![(root, 0, installed, None)];
    while let Some((v, depth, installed, around)) = todo.pop() {
        if depth > MAX_DEPTH {
            return Err("abilities are nested too deeply".into());
        }
        let scope = scopes.enter(&v, around);
        match v {
            Value::Object(map) => {
                build(&map).map_err(reason)?;
                fault = fault
                    .or_else(|| refused(&map, installed))
                    .or_else(|| misplaced(&map, |slot| scopes.on_stack(scope, slot)));
                // The host carries out the static abilities of a keyword itself. The abilities in
                // its parameters are those of the definition, and the walk reaches them there.
                let expanded = expansion(&map, seen).into_iter();
                todo.extend(expanded.map(|v| (v, depth + 1, false, None)));
                todo.extend(map.into_iter().map(|(_, v)| (v, depth + 1, true, scope)));
            }
            Value::Array(items) => {
                todo.extend(items.into_iter().map(|v| (v, depth + 1, true, scope)));
            }
            _ => {}
        }
    }
    Ok(fault)
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a, CR 111.3, 613.1. Refuses a definition with a token
/// instruction, a modification of characteristics, a granted keyword or a destination that play
/// could not carry out, with a cost on a mode of a triggered ability, or with an effect that play leaves out because the match could not be saved
/// with it, on any face and in any ability. The fault names the ability of the card. A fault of a
/// token is reported before the others.
pub(crate) fn check_inline_tokens(d: &CardDefinitionDSL) -> Result<(), String> {
    let mut seen = Seen::new();
    let mut first = None;
    for (f, a) in d
        .faces
        .iter()
        .flat_map(|f| f.abilities.iter().map(move |a| (f, a)))
    {
        let named = |why: String| format!("{}: {why}", a.base().ability_id);
        let fault = check(f, a, &mut seen).map_err(named)?;
        first = first.or_else(|| fault.map(named));
    }
    first.map_or(Ok(()), Err)
}
