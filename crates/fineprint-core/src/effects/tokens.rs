// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The token family of effect instructions (REQ-DSL-010, REQ-SUB-001, SRS §14.4.5, §10.1):
//! CREATE_TOKEN, CREATE_PREDEFINED_TOKEN, CREATE_COPY_TOKEN, POPULATE, AMASS and INCUBATE, and
//! the [`TokenHost`] seam they need beyond [`EffectHost`].
//!
//! Token characteristics are data: inline definitions, host token definitions, the predefined
//! tokens of the RulesVocabulary (CR 111.10) or the copiable values of an object (CR 707.2).
//! Nothing here branches on a card or a token name (R4).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, ObjectId, PlayerId};
use fineprint_dsl::canonical::MAX_SAFE_INTEGER;
use fineprint_dsl::card::{AbilityAST, ColorBitmask};
use fineprint_dsl::effect::{Instruction, TokenSource};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, ValueExpressionAST};
use fineprint_dsl::vocab::{COLOR_WORDS, PredefinedToken, RulesVocabulary, TokenFace};
use serde_json::Value;

use super::counters::{emit_events, ensure_counter_rules};
use super::{
    EffectHost, MAX_REPEATED_EVENTS, ObjectChoice, broken, choose_objects, env, first_player,
    interp_err, objects_of, unsupported, value_of, wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{ChoiceContext, ChoiceError, Interrupt};
use crate::events::{CounterTarget, GameEvent, Outcome};
use crate::interp::{
    EvalContext, Ignored, ObjectView, Referent, resolve_reference, select_objects,
};
use crate::layers::CopyException;
use crate::zones::ZoneId;

/// One face of a token definition (CR 111.3): the characteristics the creating spell or
/// ability defines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenFaceSpec {
    /// The name (CR 111.4).
    pub name: String,
    /// The mana cost, if the creating effect gives one (CR 111.3).
    pub mana_cost: Option<fineprint_dsl::mana::ManaCostDSL>,
    /// The colors, as color words (`white`, `blue`, `black`, `red`, `green`).
    pub colors: Vec<String>,
    /// The supertypes.
    pub supertypes: Vec<String>,
    /// The card types.
    pub card_types: Vec<String>,
    /// The subtypes.
    pub subtypes: Vec<String>,
    /// The power, if any.
    pub power: Option<i64>,
    /// The toughness, if any.
    pub toughness: Option<i64>,
    /// The abilities, as rules text (the host compiles them).
    pub abilities: Vec<String>,
}

/// A token definition: one face, or two for a double-faced token (CR 111.10i, CR 707.8a).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenSpec {
    /// The front face (the only face of a single-faced token).
    pub front: TokenFaceSpec,
    /// The back face of a double-faced token.
    pub back: Option<TokenFaceSpec>,
}

/// How the tokens of one instruction enter (CR 110.5b, 122.6a, 614.1c), before any replacement
/// of their entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenEntry {
    /// They enter tapped.
    pub tapped: bool,
    /// The counters each of them enters with, kind to amount (amounts at least 1).
    pub counters: BTreeMap<String, i64>,
}

impl TokenEntry {
    /// Whether the instruction says nothing about how its tokens enter.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        !self.tapped && self.counters.is_empty()
    }
}

/// The game as the counter and token instructions see and change it (REQ-DSL-010,
/// REQ-SUB-001, REQ-SUB-002): an [`EffectHost`] plus the token and counter reads and the
/// characteristic bookkeeping a token needs. The integration unit implements it on the real
/// state.
pub trait TokenHost: EffectHost {
    /// CR 122.6a, 603.2e, 603.6d, 614.12. If the host plans entries, create the tokens of
    /// `events` entering as `entry` says: tapped status and counters are there before anything
    /// observes the entry. Returning None without changing state makes the counters and the
    /// tapping follow in batches of their own.
    ///
    /// # Errors
    /// An interrupted choice or invalid token entry.
    fn emit_entering_tokens(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _events: &[GameEvent],
        _attachment: Option<ObjectId>,
        _entry: &TokenEntry,
    ) -> Result<Option<crate::replacement::BusReport>, Interrupt> {
        Ok(None)
    }

    /// Create Aura tokens attached to the specified permanent (CR 303.4f,
    /// 303.4g, 701.7b). Only the supplied token events and their duplicates
    /// share the specified host.
    ///
    /// # Errors
    /// An interrupted entry procedure, or unsupported by this host.
    fn emit_attached_tokens(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _events: Vec<GameEvent>,
        _target: ObjectId,
    ) -> Result<crate::replacement::BusReport, Interrupt> {
        Err(unsupported("tokens that enter attached"))
    }
    /// After all entry events and their replacements, attach the source to
    /// one of the resulting objects (CR 301.5c, 303.4d, 701.3).
    ///
    /// # Errors
    /// An interrupted choice or a host without attachment support.
    fn attach_source_to_created(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _ctx: &EvalContext,
        _created: &[ObjectId],
        _optional: bool,
    ) -> Result<(), Interrupt> {
        Err(unsupported("attach source to created objects"))
    }
    /// Store the result of creation after replacement and prevention.
    fn remember_tokens(
        &mut self,
        _source: Option<ObjectId>,
        _key: &str,
        _tokens: Vec<ObjectId>,
    ) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "unsupported by effects: rememberAs".into(),
        ))
    }

    /// The rules vocabulary: the predefined tokens (CR 111.10) are read from it (REQ-SUB-001).
    fn vocabulary(&self) -> &RulesVocabulary;
    /// The counters on `object` now, by kind (kinds with 0 omitted); empty for a gone object.
    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64>;
    /// The counters `player` has now, by kind (kinds with 0 omitted).
    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64>;
    /// The token definition `id` (for `CREATE_TOKEN.tokenDef`), if the host knows it.
    fn token_definition(&self, id: &str) -> Option<TokenSpec>;
    /// The listed tokens enter attacking (CR 508.4): each attacks `player` or a planeswalker they
    /// control, or with `None` whatever its controller chooses among what may be attacked. They
    /// were never declared as attackers, so nothing triggers on their attack. A token that can't
    /// be attacking stays on the battlefield without attacking (CR 506.3a, 506.3b, 508.4a).
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when a controller must decide, or a host failure; hosts without
    /// combat refuse.
    fn enter_attacking(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _tokens: &[ObjectId],
        _player: Option<PlayerId>,
    ) -> Result<(), Interrupt> {
        Err(unsupported("tokens that enter attacking"))
    }
    /// The listed tokens enter blocking `attacker` (CR 509.4). They were never declared as blockers,
    /// so nothing triggers on their block, but the attacker becomes blocked (CR 509.3c). A token
    /// that can't be blocking it stays on the battlefield without blocking (CR 506.3c, 509.4b).
    ///
    /// # Errors
    /// A host failure; hosts without combat refuse.
    fn enter_blocking(
        &mut self,
        _tokens: &[ObjectId],
        _attacker: ObjectId,
    ) -> Result<(), Interrupt> {
        Err(unsupported("tokens that enter blocking"))
    }
    /// The listed tokens attack the player that `player`, a reference, names now, this turn if
    /// able (CR 508.1d).
    ///
    /// # Errors
    /// A host failure; hosts without combat refuse.
    fn require_attack(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _ctx: &EvalContext,
        _tokens: &[ObjectId],
        _player: &Value,
    ) -> Result<(), Interrupt> {
        Err(unsupported("tokens that attack this turn if able"))
    }
    /// A fresh card id whose characteristics are `spec` (CR 111.3), for one token.
    ///
    /// # Errors
    /// A host failure.
    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError>;
    /// Register a token with additional compiled, copiable abilities on its front.
    ///
    /// # Errors
    /// A host unable to install the abilities must refuse the entire creation.
    fn register_compiled_token(
        &mut self,
        _spec: &TokenSpec,
        _abilities: &[AbilityAST],
    ) -> Result<CardId, ChoiceError> {
        Err(ChoiceError::Procedure(
            "compiled token abilities are unsupported by this host".into(),
        ))
    }
    /// A fresh card id carrying the copiable values of `source` with `exceptions` applied
    /// (CR 707.2, CR 707.9), for one token. A `source` that left its zone gives its last known
    /// copiable values (CR 608.2h); `Ok(None)` when `source` cannot be copied (CR 111.12).
    ///
    /// # Errors
    /// A host failure.
    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError>;
    /// "It becomes a [subtype] in addition to its other types" (CR 701.47a): a layer-4 effect
    /// on `object` without a duration.
    ///
    /// # Errors
    /// A host failure.
    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError>;
}

/// The token definition of a predefined token of the RulesVocabulary (CR 111.10,
/// REQ-SUB-001): exactly its characteristics; one face gives no back face, two faces give a
/// front and a back face (CR 111.10i). A vocabulary entry without faces gives a face that has
/// only the token's name.
#[must_use]
pub fn token_spec_from_vocabulary(token: &PredefinedToken) -> TokenSpec {
    let face = |f: &TokenFace| TokenFaceSpec {
        mana_cost: None,
        name: f.name.clone(),
        colors: f.colors.clone(),
        supertypes: f.supertypes.clone(),
        card_types: f.card_types.clone(),
        subtypes: f.subtypes.clone(),
        power: f.power,
        toughness: f.toughness,
        abilities: f.abilities.clone(),
    };
    let front = token.faces.first().map_or_else(
        || TokenFaceSpec {
            mana_cost: None,
            name: token.name.clone(),
            colors: Vec::new(),
            supertypes: Vec::new(),
            card_types: Vec::new(),
            subtypes: Vec::new(),
            power: None,
            toughness: None,
            abilities: Vec::new(),
        },
        face,
    );
    TokenSpec {
        front,
        back: token.faces.get(1).map(face),
    }
}

/// Runs one instruction of the token family (REQ-DSL-010, REQ-DSL-011, REQ-SUB-001,
/// REQ-EVENT-001): CREATE_TOKEN, CREATE_PREDEFINED_TOKEN, CREATE_COPY_TOKEN, POPULATE, AMASS
/// and INCUBATE.
///
/// Every change goes through [`EffectHost::emit`]; choices follow the instruction (CR 608.2d)
/// and are asked before the events that depend on them; impossible parts are ignored
/// (CR 101.3, CR 609.3); information is read once (CR 608.2h). The inline token, modifier and
/// exception maps are untrusted and parsed defensively (R12). See docs/DECISIONS.md, "#60
/// FP-058", for the schemas.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide; [`Interrupt::Error`] with
/// `ChoiceError::Procedure("wrong instruction family: <OP> is not a token instruction")` for an
/// instruction that is not in this family, `ChoiceError::Procedure("unsupported by effects:
/// <what>")` for an unknown map key, a procedure failure naming the key for a malformed value,
/// an unknown token definition or predefined token, or a count above 4096, or any host,
/// interpreter or bus failure.
pub fn execute_token_instruction<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        Instruction::CreateToken {
            token,
            count,
            modifiers,
            controller,
        } => create_token(
            host,
            choices,
            ctx,
            token,
            count,
            modifiers.as_ref(),
            controller.as_ref(),
        ),
        Instruction::CreatePredefinedToken { kind, count } => {
            create_predefined(host, choices, ctx, kind, count.as_ref())
        }
        Instruction::CreateCopyToken { of, count, except } => {
            create_copy(host, choices, ctx, of, count.as_ref(), except.as_ref())
        }
        Instruction::Populate => populate(host, choices, ctx),
        Instruction::Amass {
            player,
            n,
            subtype,
            remember_as,
        } => {
            let subtype = subtype.as_deref().unwrap_or(AMASS_SUBTYPE);
            // CR 608.2h. The number is the same for everyone who amasses.
            let n = value_of(host, ctx, n)?.max(0);
            let army: Vec<_> = match player {
                None => amass(host, choices, ctx, n, subtype)?.into_iter().collect(),
                Some(player) => {
                    let mut armies = Vec::new();
                    for p in super::players_of(host, ctx, player)? {
                        let mut own = ctx.clone();
                        own.controller = p;
                        armies.extend(amass(host, choices, &own, n, subtype)?);
                    }
                    armies
                }
            };
            if let Some(key) = remember_as {
                host.remember_tokens(ctx.source, key, army)
                    .map_err(Interrupt::Error)?;
            }
            Ok(())
        }
        Instruction::Incubate { n } => incubate(host, choices, ctx, n),
        other => Err(wrong_family("token", other.name())),
    }
}

// ---------------------------------------------------------------------------------------------
// Untrusted map parsing (R12)
// ---------------------------------------------------------------------------------------------

/// What tokens that enter attacking attack (CR 508.4).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Attack {
    /// Whatever their controller chooses.
    Any,
    /// The player bound to this variable, or a planeswalker they control.
    Bound(String),
}

/// The extra effects a creation applies to its tokens: `tapped`, `attacking` and `counters`.
#[derive(Clone, Debug, Default)]
struct Extras {
    /// When a named player creates the token they own it too.
    created_by_controller: bool,
    /// Copy tokens use an independent creator, leaving the copy source in the original scope.
    creator: Option<PlayerSelectorAST>,
    include_controller: bool,
    /// The players who actually create the tokens, in APNAP order.
    creators: Vec<PlayerId>,
    attached_to: Option<ReferenceAST>,
    /// Attach the source after creation. True means optional.
    attach_source: Option<bool>,
    attachment: Option<ObjectId>,
    abilities: Vec<AbilityAST>,
    remember: Option<String>,
    /// The tokens join those already remembered under the key instead of replacing them.
    append: bool,
    /// No token is created if the player it would attack is the defending player.
    except_defender: bool,
    /// The tokens enter attacking (CR 508.4).
    attacking: Option<Attack>,
    /// The attacker that the tokens enter blocking (CR 509.4), as written and as found.
    blocking: Option<ReferenceAST>,
    blocked: Option<ObjectId>,
    /// The tokens attack the player this reference names this turn if able (CR 508.1d).
    must_attack: Option<Value>,
    /// How the tokens enter.
    entry: TokenEntry,
}

/// A malformed value of `key` in `what`.
fn bad(what: &str, key: &str, expected: &str) -> Interrupt {
    broken(format!("{what}: `{key}` must be {expected}"))
}

fn memory_key(what: &str, key: &str, v: &Value) -> Result<String, Interrupt> {
    let value = str_of(what, key, v)?;
    if value.is_empty() {
        return Err(bad(what, key, "a nonempty string"));
    }
    Ok(value)
}

/// The `attacking` value: a boolean, or the `$variable` bound to the attacked player.
fn attack_of(what: &str, key: &str, v: &Value) -> Result<Option<Attack>, Interrupt> {
    match v {
        Value::Bool(attacking) => Ok(attacking.then_some(Attack::Any)),
        Value::String(var) if var.starts_with('$') => Ok(Some(Attack::Bound(var.clone()))),
        _ => Err(bad(what, key, "a boolean or a `$variable`")),
    }
}

/// A string value.
fn str_of(what: &str, key: &str, v: &Value) -> Result<String, Interrupt> {
    v.as_str()
        .map(str::to_owned)
        .ok_or_else(|| bad(what, key, "a string"))
}

/// An array of strings.
fn strings_of(what: &str, key: &str, v: &Value) -> Result<Vec<String>, Interrupt> {
    let Some(items) = v.as_array() else {
        return Err(bad(what, key, "an array of strings"));
    };
    items
        .iter()
        .map(|i| {
            i.as_str()
                .map(str::to_owned)
                .ok_or_else(|| bad(what, key, "an array of strings"))
        })
        .collect()
}

/// An array of color words (`fineprint_dsl::vocab::COLOR_WORDS`).
fn colors_of(what: &str, key: &str, v: &Value) -> Result<Vec<String>, Interrupt> {
    let words = strings_of(what, key, v)?;
    for w in &words {
        if !COLOR_WORDS.contains(&w.as_str()) {
            return Err(bad(what, key, "an array of color words"));
        }
    }
    Ok(words)
}

/// A safe integer: within +-(2^53 - 1), the bound of every DSL integer (REQ-NFR-006).
fn safe_int(v: &Value) -> Option<i64> {
    v.as_i64()
        .filter(|n| n.unsigned_abs() <= MAX_SAFE_INTEGER.unsigned_abs())
}

/// An integer within the DSL's safe range.
fn int_of(what: &str, key: &str, v: &Value) -> Result<i64, Interrupt> {
    safe_int(v).ok_or_else(|| bad(what, key, "an integer within +-(2^53 - 1)"))
}

/// A boolean.
fn bool_of(what: &str, key: &str, v: &Value) -> Result<bool, Interrupt> {
    v.as_bool().ok_or_else(|| bad(what, key, "a boolean"))
}

/// A `counters` object: kind to non-negative integer; 0 amounts are dropped.
fn counters_of(what: &str, key: &str, v: &Value) -> Result<BTreeMap<String, i64>, Interrupt> {
    let Some(map) = v.as_object() else {
        return Err(bad(what, key, "an object of counter kinds to integers"));
    };
    let mut out = BTreeMap::new();
    for (kind, amount) in map {
        let n = safe_int(amount).filter(|n| *n >= 0).ok_or_else(|| {
            bad(
                what,
                key,
                "an object of counter kinds to non-negative integers",
            )
        })?;
        if kind.is_empty() {
            return Err(bad(what, key, "an object with non-empty counter kinds"));
        }
        if n > 0 {
            out.insert(kind.clone(), n);
        }
    }
    Ok(out)
}

/// CR 111.3, 607.2d. The specification `map` with the color and creature type chosen for the source
/// in place of `chosenColor` and `chosenSubtype`. `None` if it has neither member. Without a
/// choice the token lacks that quality.
pub(crate) fn chosen_qualities(
    map: &BTreeMap<String, Value>,
    choice: impl Fn(&str) -> Option<crate::memory::ChoiceValue>,
) -> Result<Option<BTreeMap<String, Value>>, Interrupt> {
    use crate::memory::ChoiceValue;
    const WHAT: &str = "CREATE_TOKEN inline";
    let members = [
        ("chosenColor", "chosenColor", "colors"),
        ("chosenSubtype", "chosenType", "subtypes"),
    ];
    if !members.iter().any(|(flag, ..)| map.contains_key(*flag)) {
        return Ok(None);
    }
    let mut out = map.clone();
    for (flag, key, list) in members {
        let Some(value) = out.remove(flag) else {
            continue;
        };
        if value != true || out.contains_key(list) {
            let why = format!("true, without `{list}`");
            return Err(bad(WHAT, flag, &why));
        }
        let word = match choice(key) {
            // A chosen color is kept as its letter.
            Some(ChoiceValue::Color(letter)) => fineprint_dsl::mana::Color::ALL
                .iter()
                .zip(COLOR_WORDS)
                .filter(|(color, _)| color.letter().to_string() == letter)
                .map(|(_, word)| word.to_owned())
                .collect(),
            Some(ChoiceValue::CreatureType(name)) => vec![name],
            _ => vec![],
        };
        out.insert(list.to_owned(), serde_json::json!(word));
    }
    Ok(Some(out))
}

/// Read the open inline specification. A quoted ability is already
/// compiled by ingest and is subject to the ordinary strict ability decoder.
/// Both registration and actual play use exactly this path.
pub(crate) fn inline_template(
    map: &BTreeMap<String, Value>,
    mut evaluate: impl FnMut(&ValueExpressionAST) -> Result<i64, Interrupt>,
) -> Result<(TokenSpec, Vec<AbilityAST>), Interrupt> {
    if !map.contains_key("compiledAbilities")
        && ["power", "toughness"]
            .iter()
            .all(|key| map.get(*key).is_none_or(Value::is_number))
    {
        return Ok((inline_spec(map)?, Vec::new()));
    }
    // Registration uses the same decoder without asking for a live game state.
    let mut map = map.clone();
    freeze_size("CREATE_TOKEN inline", &mut map, &mut evaluate)?;
    let entries = map
        .remove("compiledAbilities")
        .map(compiled_abilities)
        .transpose()?
        .unwrap_or_default();
    Ok((inline_spec(&map)?, entries))
}

/// CR 111.3, 608.2h. Works out the power and toughness in `map` once, before the first token is
/// created.
pub(crate) fn freeze_size(
    what: &str,
    map: &mut BTreeMap<String, Value>,
    mut evaluate: impl FnMut(&ValueExpressionAST) -> Result<i64, Interrupt>,
) -> Result<(), Interrupt> {
    for key in ["power", "toughness"] {
        if let Some(value) = map.get_mut(key)
            && !value.is_number()
        {
            let expression = serde_json::from_value::<ValueExpressionAST>(value.take())
                .map_err(|_| bad(what, key, "an integer or value expression"))?;
            let n = match expression {
                ValueExpressionAST::Literal(n) => n,
                _ => evaluate(&expression)?,
            };
            *value = Value::from(n);
        }
    }
    // CR 608.2h. "With half that many counters on it".
    if let Some(Value::Object(counters)) = map.get_mut("counters") {
        for value in counters.values_mut().filter(|value| value.is_object()) {
            let expression = serde_json::from_value::<ValueExpressionAST>(value.take())
                .map_err(|_| bad(what, "counters", "integers or value expressions"))?;
            *value = Value::from(evaluate(&expression)?.max(0));
        }
    }
    Ok(())
}

fn compiled_abilities(entries: Value) -> Result<Vec<AbilityAST>, Interrupt> {
    let abilities: Vec<AbilityAST> =
        serde_json::from_value(entries).map_err(|_| broken("invalid compiled token abilities"))?;
    if abilities.is_empty()
        || abilities
            .iter()
            .any(|a| matches!(a, AbilityAST::Spell(_)) || a.base().text_span.is_some())
    {
        return Err(broken("invalid compiled token ability"));
    }
    Ok(abilities)
}

/// An inline token definition (CR 111.3, CR 111.4): `name`, `colors`, `supertypes`,
/// `cardTypes` (required, non-empty), `subtypes`, `power`, `toughness`, `abilities`. Without a
/// name, the name is the subtypes plus the word "Token" (CR 111.4).
pub(crate) fn inline_spec(map: &BTreeMap<String, Value>) -> Result<TokenSpec, Interrupt> {
    const WHAT: &str = "CREATE_TOKEN inline";
    let mut name = None;
    let mut face = TokenFaceSpec {
        mana_cost: None,
        name: String::new(),
        colors: Vec::new(),
        supertypes: Vec::new(),
        card_types: Vec::new(),
        subtypes: Vec::new(),
        power: None,
        toughness: None,
        abilities: Vec::new(),
    };
    let mut has_types = false;
    for (key, v) in map {
        match key.as_str() {
            "name" => name = Some(str_of(WHAT, key, v)?),
            "manaCost" => {
                let mana = fineprint_dsl::mana::ManaCostDSL::parse(&str_of(WHAT, key, v)?)
                    .map_err(|_| bad(WHAT, key, "a mana cost"))?;
                face.mana_cost = Some(mana);
            }
            "colors" => face.colors = colors_of(WHAT, key, v)?,
            "supertypes" => face.supertypes = strings_of(WHAT, key, v)?,
            "cardTypes" => {
                face.card_types = strings_of(WHAT, key, v)?;
                has_types = true;
            }
            "subtypes" => face.subtypes = strings_of(WHAT, key, v)?,
            "power" | "toughness" => {
                // Keyword expansions may supply a typed, literal value.
                // Keep the same integer bound and reject extra members.
                let value = v
                    .as_object()
                    .filter(|obj| obj.len() == 1)
                    .and_then(|obj| obj.get("LITERAL"))
                    .unwrap_or(v);
                let n = int_of(WHAT, key, value)?;
                if key == "power" {
                    face.power = Some(n)
                } else {
                    face.toughness = Some(n)
                }
            }
            "abilities" => face.abilities = strings_of(WHAT, key, v)?,
            other => return Err(unsupported(&format!("{WHAT} key `{other}`"))),
        }
    }
    if !has_types || face.card_types.is_empty() {
        return Err(bad(WHAT, "cardTypes", "a non-empty array of strings"));
    }
    // CR 111.4: an unnamed token is named after its subtypes plus the word "Token".
    face.name = name.unwrap_or_else(|| {
        if face.subtypes.is_empty() {
            "Token".to_owned()
        } else {
            format!("{} Token", face.subtypes.join(" "))
        }
    });
    Ok(TokenSpec {
        front: face,
        back: None,
    })
}

/// The `attachedTo` value: a reference to the one object the token enters attached to.
fn attached_to_of(what: &str, key: &str, v: &Value) -> Result<ReferenceAST, Interrupt> {
    let reference =
        serde_json::from_value(v.clone()).map_err(|_| bad(what, key, "one object reference"))?;
    if !matches!(
        reference,
        ReferenceAST::SelfRef
            | ReferenceAST::SourceLki
            | ReferenceAST::Equipped
            | ReferenceAST::Enchanted
            | ReferenceAST::AttachedTo
            | ReferenceAST::Target { .. }
            | ReferenceAST::Chosen { .. }
            | ReferenceAST::Linked { .. }
            | ReferenceAST::Bound { .. }
            | ReferenceAST::Remembered { .. }
    ) {
        return Err(bad(what, key, "one object reference"));
    }
    Ok(reference)
}

/// The permanent on the battlefield that `reference` names, for a token to enter attached to.
fn attachment_of<H: TokenHost>(
    host: &H,
    ctx: &EvalContext,
    reference: ReferenceAST,
) -> Result<Option<ObjectId>, Interrupt> {
    let candidates = objects_of(host, ctx, &ObjectSelectorAST::Ref(reference))?;
    match candidates.as_slice() {
        [id] if host
            .zones()
            .object(*id)
            .is_some_and(|o| o.zone == ZoneId::Battlefield) =>
        {
            Ok(Some(*id))
        }
        [] | [_] => Ok(None),
        _ => Err(unsupported("attachedTo requires one permanent")),
    }
}

/// The `CREATE_TOKEN.modifiers` map: `rememberAs` with `rememberAppend`, `tapped` (bool), `attacking` (bool or
/// variable), `blocking` (a reference to the attacker) and `counters` (kind to integer).
fn modifiers_of(map: Option<&BTreeMap<String, Value>>) -> Result<Extras, Interrupt> {
    const WHAT: &str = "CREATE_TOKEN modifiers";
    let mut extras = Extras::default();
    for (key, v) in map.into_iter().flatten() {
        match key.as_str() {
            "createdByController" => extras.created_by_controller = bool_of(WHAT, key, v)?,
            "includeController" => extras.include_controller = bool_of(WHAT, key, v)?,
            "attachSource" => {
                extras.attach_source = Some(match str_of(WHAT, key, v)?.as_str() {
                    "REQUIRED" => false,
                    "OPTIONAL" => true,
                    _ => return Err(bad(WHAT, key, "REQUIRED or OPTIONAL")),
                });
            }
            "attachedTo" => extras.attached_to = Some(attached_to_of(WHAT, key, v)?),
            "rememberAs" => extras.remember = Some(memory_key(WHAT, key, v)?),
            "rememberAppend" => extras.append = bool_of(WHAT, key, v)?,
            "tapped" => extras.entry.tapped = bool_of(WHAT, key, v)?,
            "attacking" => extras.attacking = attack_of(WHAT, key, v)?,
            "blocking" => extras.blocking = Some(attached_to_of(WHAT, key, v)?),
            "counters" => extras.entry.counters = counters_of(WHAT, key, v)?,
            other => return Err(unsupported(&format!("{WHAT} key `{other}`"))),
        }
    }
    if extras.attacking.is_some() && extras.blocking.is_some() {
        return Err(bad(WHAT, "blocking", "absent with attacking"));
    }
    if extras.append && extras.remember.is_none() {
        return Err(bad(WHAT, "rememberAppend", "used with rememberAs"));
    }
    if extras.attach_source.is_some() && extras.attached_to.is_some() {
        return Err(bad(WHAT, "attachSource", "absent with attachedTo"));
    }
    if extras.include_controller && !extras.created_by_controller {
        return Err(bad(
            WHAT,
            "includeController",
            "used with createdByController",
        ));
    }
    Ok(extras)
}

/// Whether play could read these `CREATE_TOKEN.modifiers` (REQ-ING-010a).
pub(crate) fn check_modifiers(map: &BTreeMap<String, Value>) -> Result<(), Interrupt> {
    modifiers_of(Some(map)).map(|_| ())
}

/// The copy exceptions of a `CREATE_COPY_TOKEN.except`, as play reads them (REQ-ING-010a).
pub(crate) fn copy_exceptions(
    map: &BTreeMap<String, Value>,
) -> Result<Vec<CopyException>, Interrupt> {
    exceptions_of(Some(map)).map(|(exceptions, _)| exceptions)
}

/// The copy exceptions of `map` for a copy that is no token this instruction creates: only the keys
/// that change copiable values. `refused` names keys that this kind of copy can't carry out.
pub(crate) fn value_exceptions(
    map: &BTreeMap<String, Value>,
    refused: &[&str],
) -> Result<Vec<CopyException>, Interrupt> {
    const VALUES: [&str; 16] = [
        "names",
        "colors",
        "addColors",
        "supertypes",
        "addSupertypes",
        "removeSupertypes",
        "cardTypes",
        "addCardTypes",
        "subtypes",
        "addSubtypes",
        "power",
        "toughness",
        "noManaCost",
        "compiledAbilities",
        "startingLoyalty",
        "withoutKeywords",
    ];
    if let Some(key) = map
        .keys()
        .find(|key| !VALUES.contains(&key.as_str()) || refused.contains(&key.as_str()))
    {
        return Err(unsupported(&format!("copy exception `{key}`")));
    }
    let exceptions = copy_exceptions(map)?;
    if exceptions.is_empty() {
        return Err(broken("`except` changes nothing"));
    }
    Ok(exceptions)
}

/// A set of strings.
fn set_of(items: Vec<String>) -> BTreeSet<String> {
    items.into_iter().collect()
}

/// The `CREATE_COPY_TOKEN.except` map (CR 707.9): copy exceptions plus the additional
/// effects `attachedTo`, `tapped`, `attacking`, `blocking` and `counters` (CR 707.9e), `rememberAs` with
/// `rememberAppend`, `attacksThisTurnIfAble` and `exceptDefendingPlayer`.
fn exceptions_of(
    map: Option<&BTreeMap<String, Value>>,
) -> Result<(Vec<CopyException>, Extras), Interrupt> {
    const WHAT: &str = "CREATE_COPY_TOKEN except";
    let mut out = Vec::new();
    let mut extras = Extras::default();
    for (key, v) in map.into_iter().flatten() {
        let e = match key.as_str() {
            "rememberAs" => {
                extras.remember = Some(memory_key(WHAT, key, v)?);
                continue;
            }
            "names" => CopyException::SetNames(set_of(strings_of(WHAT, key, v)?)),
            "colors" => {
                let mut bits: u8 = 0;
                for w in colors_of(WHAT, key, v)? {
                    bits |= color_bit(&w).bits();
                }
                CopyException::SetColors(ColorBitmask::new(bits).unwrap_or(ColorBitmask::NONE))
            }
            // "In addition to its other colors."
            "addColors" => {
                let words = colors_of(WHAT, key, v)?;
                if words.is_empty() {
                    return Err(bad(WHAT, key, "a non-empty array of colors"));
                }
                let mut bits: u8 = 0;
                for w in words {
                    bits |= color_bit(&w).bits();
                }
                CopyException::AddColors(ColorBitmask::new(bits).unwrap_or(ColorBitmask::NONE))
            }
            "supertypes" => CopyException::SetSupertypes(set_of(strings_of(WHAT, key, v)?)),
            "cardTypes" => CopyException::SetCardTypes(set_of(strings_of(WHAT, key, v)?)),
            "subtypes" => CopyException::SetSubtypes(set_of(strings_of(WHAT, key, v)?)),
            "addSupertypes" => CopyException::AddSupertypes(set_of(strings_of(WHAT, key, v)?)),
            "removeSupertypes" => {
                let types = set_of(strings_of(WHAT, key, v)?);
                let vocab = RulesVocabulary::bundled().map_err(|_| broken("missing vocabulary"))?;
                if types.is_empty() || types.iter().any(|s| !vocab.supertypes.contains(s)) {
                    return Err(broken("invalid supertype removal"));
                }
                CopyException::RemoveSupertypes(types)
            }
            "compiledAbilities" => {
                let mut ids = BTreeSet::new();
                for ability in compiled_abilities(v.clone())? {
                    if !ids.insert(ability.base().ability_id.clone()) {
                        return Err(broken("duplicate copy grant id"));
                    }
                    if let AbilityAST::Keyword(instance) = &ability {
                        crate::keywords::ALL_KEYWORDS
                            .expand(instance)
                            .map_err(|_| broken("invalid copy keyword"))?;
                    }
                    out.push(CopyException::GainAbility(ability));
                }
                continue;
            }
            "addCardTypes" => CopyException::AddCardTypes(set_of(strings_of(WHAT, key, v)?)),
            "addSubtypes" => CopyException::AddSubtypes(set_of(strings_of(WHAT, key, v)?)),
            "power" => CopyException::SetPower(ValueExpressionAST::Literal(int_of(WHAT, key, v)?)),
            "toughness" => {
                CopyException::SetToughness(ValueExpressionAST::Literal(int_of(WHAT, key, v)?))
            }
            // CR 306.5b, 707.9b.
            "startingLoyalty" => match int_of(WHAT, key, v)? {
                n if n >= 0 => CopyException::SetLoyalty(n),
                _ => return Err(bad(WHAT, key, "0 or more")),
            },
            "withoutKeywords" => {
                let names = set_of(strings_of(WHAT, key, v)?);
                let known = |name: &String| crate::keywords::ALL_KEYWORDS.get(name).is_some();
                if names.is_empty() || !names.iter().all(known) {
                    return Err(bad(WHAT, key, "a non-empty array of keywords"));
                }
                CopyException::LoseAbilities(names)
            }
            "withoutThisAbility" => {
                if !bool_of(WHAT, key, v)? {
                    return Err(bad(WHAT, key, "true or absent"));
                }
                CopyException::LoseAbilities([crate::layers::THIS_ABILITY.to_owned()].into())
            }
            // CR 202.1b, 707.9b. "It has no mana cost."
            "noManaCost" => {
                if !bool_of(WHAT, key, v)? {
                    continue;
                }
                CopyException::SetManaCost(None)
            }
            "creator" => {
                let selector: PlayerSelectorAST = serde_json::from_value(v.clone())
                    .map_err(|_| bad(WHAT, key, "a player selector"))?;
                if matches!(&selector,PlayerSelectorAST::Ref(reference) if !matches!(reference,
                    ReferenceAST::Controller | ReferenceAST::Owner | ReferenceAST::ActivePlayer
                    | ReferenceAST::DefendingPlayer | ReferenceAST::ThatPlayer | ReferenceAST::EachOpponent
                    | ReferenceAST::Target{..} | ReferenceAST::Chosen{..} | ReferenceAST::Bound{..}
                    | ReferenceAST::ControllerOf{..} | ReferenceAST::OwnerOf{..}))
                {
                    return Err(bad(WHAT, key, "a player reference"));
                }
                extras.creator = Some(selector);
                continue;
            }
            "includeController" => {
                extras.include_controller = bool_of(WHAT, key, v)?;
                continue;
            }
            "attachedTo" => {
                extras.attached_to = Some(attached_to_of(WHAT, key, v)?);
                continue;
            }
            "attacksThisTurnIfAble" => {
                extras.must_attack = Some(v.clone());
                continue;
            }
            "tapped" => {
                extras.entry.tapped = bool_of(WHAT, key, v)?;
                continue;
            }
            "attacking" => {
                extras.attacking = attack_of(WHAT, key, v)?;
                continue;
            }
            "blocking" => {
                extras.blocking = Some(attached_to_of(WHAT, key, v)?);
                continue;
            }
            "rememberAppend" => {
                extras.append = bool_of(WHAT, key, v)?;
                continue;
            }
            "exceptDefendingPlayer" => {
                extras.except_defender = bool_of(WHAT, key, v)?;
                continue;
            }
            "counters" => {
                extras.entry.counters = counters_of(WHAT, key, v)?;
                continue;
            }
            other => return Err(unsupported(&format!("{WHAT} key `{other}`"))),
        };
        out.push(e);
    }
    if extras.attacking.is_some() && extras.blocking.is_some() {
        return Err(bad(WHAT, "blocking", "absent with attacking"));
    }
    if extras.include_controller && extras.creator.is_none() {
        return Err(bad(WHAT, "includeController", "used with creator"));
    }
    Ok((out, extras))
}

/// The color bit of a color word (CR 105.1); `NONE` for anything else.
fn color_bit(word: &str) -> ColorBitmask {
    match word {
        "white" => ColorBitmask::WHITE,
        "blue" => ColorBitmask::BLUE,
        "black" => ColorBitmask::BLACK,
        "red" => ColorBitmask::RED,
        "green" => ColorBitmask::GREEN,
        _ => ColorBitmask::NONE,
    }
}

/// A token count evaluated once (CR 608.2h): 0 or less is none; more than
/// `MAX_REPEATED_EVENTS` is refused (R3: never truncated).
fn token_count<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    count: Option<&ValueExpressionAST>,
    instruction: &'static str,
) -> Result<usize, Interrupt> {
    let n = match count {
        Some(c) => value_of(host, ctx, c)?,
        None => 1,
    };
    if n > MAX_REPEATED_EVENTS {
        return Err(super::above_limit(
            crate::choice::WorkLimitKind::TokenCount,
            instruction,
            n,
        ));
    }
    Ok(super::count_of(n))
}

// ---------------------------------------------------------------------------------------------
// Creating tokens
// ---------------------------------------------------------------------------------------------

/// Whether the view has the card type `t`.
fn has_type(view: &ObjectView, t: &str) -> bool {
    view.characteristics.card_types.contains(t)
}

/// The one player bound to `var`.
fn bound_player(ctx: &EvalContext, var: &str) -> Result<PlayerId, Interrupt> {
    match ctx.bindings.get(var).map(Vec::as_slice) {
        Some([Referent::Player(p)]) => Ok(*p),
        _ => Err(broken(format!("`{var}` is not bound to one player"))),
    }
}

impl Extras {
    fn owners<'a>(&'a self, ctx: &'a EvalContext) -> &'a [PlayerId] {
        if self.creators.is_empty() {
            std::slice::from_ref(&ctx.controller)
        } else {
            &self.creators
        }
    }
}

fn token_creators<H: TokenHost>(
    host: &H,
    ctx: &EvalContext,
    selector: &PlayerSelectorAST,
    include_controller: bool,
) -> Result<Vec<PlayerId>, Interrupt> {
    let mut players = super::players_of(host, ctx, selector)?;
    if include_controller {
        players.push(ctx.controller);
        players = super::in_apnap_order(env(host), &players);
    }
    Ok(players)
}

/// Creates one token per card in one batch (CR 701.7a, CR 111.2).
/// Tokens enter under `controller`, `None` meaning the owner. Return created objects in event
/// order; a token a replacement stopped is not created (CR 111.5). The tokens enter tapped and
/// with the counters of `extras` (CR 603.6d, 614.1c). For a host that does not plan entries the
/// counters (one batch, token order, kinds ascending) and the tapping (one batch) follow. Then
/// the `attacking` extra is applied, and the counter-backed effects of every kind a token
/// received are registered.
fn create_cards<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    controller: Option<PlayerId>,
    cards: Vec<(PlayerId, CardId)>,
    extras: &Extras,
) -> Result<Vec<ObjectId>, Interrupt> {
    let events: Vec<_> = cards
        .into_iter()
        .map(|(owner, card)| GameEvent::CreateToken {
            owner,
            card,
            controller,
        })
        .collect();
    let entry = if !extras.entry.is_plain() && !events.is_empty() {
        host.emit_entering_tokens(choices, &events, extras.attachment, &extras.entry)?
    } else {
        None
    };
    let planned = entry.is_some();
    let report = if let Some(report) = entry {
        report
    } else if let Some(target) = extras.attachment {
        host.emit_attached_tokens(choices, events, target)?
    } else if let Some(report) = emit_events(host, choices, events)? {
        report
    } else {
        return Ok(Vec::new());
    };
    let created: Vec<ObjectId> = report
        .executed
        .iter()
        .flat_map(|b| b.events.iter())
        .filter_map(|ev| match ev.outcome {
            Outcome::TokenCreated { object } => Some(object),
            _ => None,
        })
        .collect();
    let present: Vec<ObjectId> = created
        .iter()
        .copied()
        .filter(|o| host.zones().object(*o).map(|r| r.zone) == Some(ZoneId::Battlefield))
        .collect();
    if !planned {
        let mut counter_events = Vec::new();
        for o in &present {
            for (kind, n) in &extras.entry.counters {
                counter_events.push(GameEvent::AddCounters {
                    target: CounterTarget::Object(*o),
                    kind: kind.clone(),
                    amount: *n,
                });
            }
        }
        emit_events(host, choices, counter_events)?;
    }
    if extras.entry.tapped && !planned {
        let taps = present
            .iter()
            .copied()
            .filter(|o| host.zones().object(*o).map(|r| r.zone) == Some(ZoneId::Battlefield))
            .map(|object| GameEvent::Tap { object })
            .collect();
        emit_events(host, choices, taps)?;
    }
    if let Some(attack) = &extras.attacking {
        let player = match attack {
            Attack::Any => None,
            Attack::Bound(var) => Some(bound_player(ctx, var)?),
        };
        host.enter_attacking(choices, &present, player)?;
    }
    if let Some(attacker) = extras.blocked {
        host.enter_blocking(&present, attacker)?;
    }
    for o in &present {
        if host.zones().object(*o).is_none() {
            continue;
        }
        let held = host.object_counters(*o);
        for kind in extras.entry.counters.keys() {
            if held.get(kind).copied().unwrap_or(0) > 0 {
                ensure_counter_rules(host, *o, kind)?;
            }
        }
    }
    Ok(created)
}

/// Creates `count` tokens of `spec` (CR 701.7a, CR 111.3): one fresh card per token.
fn create_from_spec<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    controller: Option<PlayerId>,
    spec: &TokenSpec,
    count: usize,
    extras: &Extras,
) -> Result<Vec<ObjectId>, Interrupt> {
    if count == 0 {
        return Ok(Vec::new());
    }
    // Before a definition or a card id is registered: a limit leaves no trace.
    let owners = extras.owners(ctx);
    let total = count.saturating_mul(owners.len());
    let amount = i64::try_from(total).unwrap_or(i64::MAX);
    if amount > MAX_REPEATED_EVENTS {
        return Err(super::above_limit(
            crate::choice::WorkLimitKind::TokenCount,
            "CREATE_TOKEN",
            amount,
        ));
    }
    host.reserve_objects(total)?;
    let mut cards = Vec::with_capacity(total);
    for owner in owners
        .iter()
        .flat_map(|owner| std::iter::repeat_n(*owner, count))
    {
        let card = if extras.abilities.is_empty() {
            host.register_token_card(spec)
        } else {
            host.register_compiled_token(spec, &extras.abilities)
        };
        cards.push((owner, card.map_err(Interrupt::Error)?));
    }
    create_cards(host, choices, ctx, controller, cards, extras)
}

/// CREATE_TOKEN (CR 701.7a, CR 111.2, CR 111.3, CR 111.4, CR 608.2h): `count` tokens of an
/// inline definition or a host token definition, owned by the controller of the instruction
/// and entering under the `controller` player if one is named.
#[allow(clippy::too_many_arguments)]
fn create_token<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    token: &TokenSource,
    count: &ValueExpressionAST,
    modifiers: Option<&BTreeMap<String, Value>>,
    controller: Option<&PlayerSelectorAST>,
) -> Result<(), Interrupt> {
    let mut extras = modifiers_of(modifiers)?;
    let spec = match token {
        TokenSource::Inline(map) => {
            // CR 608.2h. The choices of the source, which may be gone by now.
            let memory = ctx.source.and_then(|id| host.memory(id));
            let named = chosen_qualities(map, |key| memory?.choice(key).cloned())?;
            let map = named.as_ref().unwrap_or(map);
            let (spec, abilities) = inline_template(map, |value| value_of(host, ctx, value))?;
            extras.abilities = abilities;
            spec
        }
        TokenSource::Def(id) => host
            .token_definition(id)
            .ok_or_else(|| broken(format!("unknown token definition `{id}`")))?,
    };
    let mut n = token_count(host, ctx, Some(count), "CREATE_TOKEN")?;
    if let Some(reference) = extras.attached_to.take() {
        if !spec.front.subtypes.iter().any(|s| s == "Aura") {
            return Err(unsupported("attachedTo requires an Aura token"));
        }
        extras.attachment = attachment_of(host, ctx, reference)?;
        if extras.attachment.is_none() {
            n = 0;
        }
    }
    if let Some(reference) = extras.blocking.take() {
        extras.blocked = attachment_of(host, ctx, reference)?;
    }
    // CR 111.2: the creator owns the token; it enters under the named player's control.
    let under = if extras.created_by_controller {
        let sel = controller.ok_or_else(|| broken("createdByController requires a controller"))?;
        extras.creators = token_creators(host, ctx, sel, extras.include_controller)?;
        if extras.creators.is_empty() {
            return Ok(());
        }
        None
    } else if let Some(sel) = controller {
        first_player(host, ctx, sel)?
    } else {
        None
    };
    let made = create_from_spec(host, choices, ctx, under, &spec, n, &extras)?;
    if let Some(optional) = extras.attach_source {
        host.attach_source_to_created(choices, ctx, &made, optional)?;
    }
    remember_made(host, ctx, &extras, made)
}

/// Stores the tokens under `rememberAs`, beside those of earlier instructions with `rememberAppend`.
/// The source keeps them for each of its abilities (CR 607.2).
fn remember_made<H: TokenHost>(
    host: &mut H,
    ctx: &EvalContext,
    extras: &Extras,
    mut made: Vec<ObjectId>,
) -> Result<(), Interrupt> {
    let Some(key) = &extras.remember else {
        return Ok(());
    };
    if extras.append {
        let earlier = ObjectSelectorAST::Ref(ReferenceAST::Remembered { key: key.clone() });
        let earlier = objects_of(host, ctx, &earlier)?;
        made.extend(
            earlier
                .into_iter()
                .filter(|&id| host.zones().object(id).is_some()),
        );
        made.sort_unstable();
        made.dedup();
    }
    host.remember_tokens(ctx.source, key, made)
        .map_err(Interrupt::Error)
}

/// The predefined token `key` (a CR 111.10 letter or name) as a token definition.
fn predefined<H: TokenHost>(host: &H, key: &str) -> Result<TokenSpec, Interrupt> {
    host.vocabulary()
        .token(key)
        .map(token_spec_from_vocabulary)
        .ok_or_else(|| broken(format!("unknown predefined token `{key}`")))
}

/// CREATE_PREDEFINED_TOKEN (CR 111.10, CR 701.7a, REQ-SUB-001): `count` (default 1) tokens with
/// exactly the characteristics the RulesVocabulary lists for the predefined token `kind`.
fn create_predefined<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    kind: &str,
    count: Option<&ValueExpressionAST>,
) -> Result<(), Interrupt> {
    let spec = predefined(host, kind)?;
    let n = token_count(host, ctx, count, "CREATE_PREDEFINED_TOKEN")?;
    create_from_spec(host, choices, ctx, None, &spec, n, &Extras::default())?;
    Ok(())
}

/// Creates copy tokens of each source (CR 707.2, CR 707.5, CR 111.5, CR 111.12): a source
/// that is an instant or sorcery gives none, and so does a source the host cannot copy; all
/// tokens go in one batch.
fn create_copies<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    sources: &[ObjectId],
    per_source: usize,
    exceptions: &[CopyException],
    extras: &Extras,
) -> Result<Vec<ObjectId>, Interrupt> {
    let copied: Vec<ObjectId> = sources
        .iter()
        .copied()
        .filter(|&src| {
            // CR 111.12: a copy of a nonexistent object is not created, but an object that left
            // its zone is copied from its last known information (CR 608.2h).
            // CR 111.5: no token copy of an instant or sorcery.
            host.object(src)
                .or_else(|| host.lki(src))
                .is_some_and(|view| !has_type(&view, "Instant") && !has_type(&view, "Sorcery"))
        })
        .collect();
    // Before a definition or a card id is registered: a limit leaves no trace.
    let owners = extras.owners(ctx);
    let total = copied
        .len()
        .saturating_mul(per_source)
        .saturating_mul(owners.len());
    let amount = i64::try_from(total).unwrap_or(i64::MAX);
    if amount > MAX_REPEATED_EVENTS {
        return Err(super::above_limit(
            crate::choice::WorkLimitKind::TokenCount,
            "CREATE_COPY_TOKEN",
            amount,
        ));
    }
    host.reserve_objects(total)?;
    let mut cards = Vec::with_capacity(total);
    for &owner in owners {
        for src in copied
            .iter()
            .flat_map(|id| std::iter::repeat_n(*id, per_source))
        {
            // CR 707.2: the host copies the copiable values only (no counters, status, damage).
            if let Some(card) = host
                .copy_token_card(src, exceptions)
                .map_err(Interrupt::Error)?
            {
                cards.push((owner, card));
            }
        }
    }
    if cards.is_empty() {
        return Ok(Vec::new());
    }
    create_cards(host, choices, ctx, None, cards, extras)
}

/// CREATE_COPY_TOKEN (CR 707.2, CR 707.9, CR 707.9e, CR 111.5, CR 111.12, CR 701.7a): `count` copies
/// of each object `of` names now (distinct, ascending id), with the copy
/// exceptions of `except`. An object `of` references that has left its zone is copied from its
/// last known information (CR 608.2h, CR 113.7a); a filter finds only present objects.
fn create_copy<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    of: &ObjectSelectorAST,
    count: Option<&ValueExpressionAST>,
    except: Option<&BTreeMap<String, Value>>,
) -> Result<(), Interrupt> {
    let mut except = except.cloned();
    if let Some(map) = &mut except {
        freeze_size("CREATE_COPY_TOKEN except", map, |value| {
            value_of(host, ctx, value)
        })?;
    }
    let (exceptions, mut extras) = exceptions_of(except.as_ref())?;
    if let Some(selector) = &extras.creator {
        extras.creators = token_creators(host, ctx, selector, extras.include_controller)?;
        if extras.creators.is_empty() {
            return remember_none(host, ctx, &extras);
        }
    }
    // CR 702.116a, 508.5: "for each opponent other than defending player".
    if extras.except_defender
        && let Some(Attack::Bound(var)) = &extras.attacking
        && let Some(source) = ctx.source
        && host.defending_player(source) == Some(bound_player(ctx, var)?)
    {
        return remember_none(host, ctx, &extras);
    }
    // CR 608.2h. Evaluate once before creating anything. Make all copies
    // of each distinct source in ascending object order (FP-058).
    let n = token_count(host, ctx, count, "CREATE_COPY_TOKEN")?;
    if n == 0 {
        return remember_none(host, ctx, &extras);
    }
    let mut sources = copy_originals(host, ctx, of)?;
    sources.sort_unstable();
    sources.dedup();
    if let Some(reference) = extras.blocking.take() {
        extras.blocked = attachment_of(host, ctx, reference)?;
    }
    if let Some(reference) = extras.attached_to.take() {
        extras.attachment = attachment_of(host, ctx, reference)?;
        // Without the permanent to enchant no copy of an Aura is created. A copy of an Equipment
        // is, attached to nothing.
        if extras.attachment.is_none() {
            sources.retain(|&id| {
                host.object(id)
                    .or_else(|| host.lki(id))
                    .is_some_and(|view| !view.characteristics.subtypes.contains("Aura"))
            });
        }
    }
    let made = create_copies(host, choices, ctx, &sources, n, &exceptions, &extras)?;
    if let Some(player) = &extras.must_attack
        && !made.is_empty()
    {
        host.require_attack(choices, ctx, &made, player)?;
    }
    remember_made(host, ctx, &extras, made)
}

/// No copy was made: the key of `rememberAs` names nothing, not the tokens of an earlier use.
fn remember_none<H: TokenHost>(
    host: &mut H,
    ctx: &EvalContext,
    extras: &Extras,
) -> Result<(), Interrupt> {
    match &extras.remember {
        Some(key) if !extras.append => host
            .remember_tokens(ctx.source, key, Vec::new())
            .map_err(Interrupt::Error),
        _ => Ok(()),
    }
}

/// CR 608.2h, 707.2. The objects of `of` that can be copied: those that are still there, and the ones
/// that a trigger or an earlier step named and that left since, as they last existed. A target that
/// left is an illegal target, so it isn't among them (CR 608.2b).
pub(crate) fn copy_originals<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    of: &ObjectSelectorAST,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut found = select_objects(env(host), ctx, of)
        .map_err(interp_err)?
        .items;
    if let ObjectSelectorAST::Ref(
        r @ (ReferenceAST::Bound { .. } | ReferenceAST::Remembered { .. }),
    ) = of
    {
        let named = resolve_reference(env(host), ctx, r).map_err(interp_err)?;
        found.extend(named.ignored.into_iter().filter_map(|i| match i {
            Ignored::Gone(Referent::Object(id)) if host.lki(id).is_some() => Some(id),
            _ => None,
        }));
    }
    Ok(found)
}

/// The battlefield objects controlled by `controller` (after layer 2, CR 613.1b) whose evaluated
/// view satisfies `keep`, ascending.
fn battlefield_where<H: EffectHost>(
    host: &H,
    controller: PlayerId,
    keep: impl Fn(&ObjectView) -> bool,
) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = host
        .zones()
        .contents(ZoneId::Battlefield)
        .into_iter()
        .filter(|id| {
            host.object(*id)
                .is_some_and(|v| v.controller == Some(controller) && keep(&v))
        })
        .collect();
    out.sort_unstable();
    out
}

/// POPULATE (CR 701.36a, CR 701.36b): the controller chooses a creature token they control
/// (no question for one) and creates a token that's a copy of it; with none, nothing happens.
fn populate<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
) -> Result<(), Interrupt> {
    let candidates = battlefield_where(host, ctx.controller, |v| {
        v.is_token && has_type(v, "Creature")
    });
    // CR 701.36b: no creature token, no token.
    if candidates.is_empty() {
        return Ok(());
    }
    let chosen = choose_objects(
        host,
        choices,
        ctx,
        ObjectChoice {
            spec: None,
            default_chooser: ctx.controller,
            candidates,
            min: 1,
            max: 1,
            cr: "CR 701.36a",
        },
    )?;
    create_copies(host, choices, ctx, &chosen, 1, &[], &Extras::default())?;
    Ok(())
}

/// The subtype of the Army an `AMASS{n}` instruction without a subtype creates (CR 701.47d).
const AMASS_SUBTYPE: &str = "Zombie";

/// AMASS{n,subtype?} (CR 701.47a, CR 701.47b, CR 701.47c, CR 701.47d): if the controller controls no
/// Army creature, they create a 0/0 black Army creature token; they choose an Army
/// creature they control, put `n` +1/+1 counters on it (a separate batch) and, if it lacks the
/// specified subtype, it gains it in addition to its other types. Gives the amassed Army.
fn amass<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    n: i64,
    subtype: &str,
) -> Result<Option<ObjectId>, Interrupt> {
    let is_army =
        |v: &ObjectView| has_type(v, "Creature") && v.characteristics.subtypes.contains("Army");
    let mut armies = battlefield_where(host, ctx.controller, is_army);
    if armies.is_empty() {
        // CR 701.47a: a 0/0 black [subtype] Army creature token.
        let spec = TokenSpec {
            front: TokenFaceSpec {
                mana_cost: None,
                name: if subtype == "Army" {
                    "Army Token".to_owned()
                } else {
                    format!("{subtype} Army Token")
                },
                colors: vec!["black".to_owned()],
                supertypes: Vec::new(),
                card_types: vec!["Creature".to_owned()],
                subtypes: if subtype == "Army" {
                    vec![subtype.to_owned()]
                } else {
                    vec![subtype.to_owned(), "Army".to_owned()]
                },
                power: Some(0),
                toughness: Some(0),
                abilities: Vec::new(),
            },
            back: None,
        };
        armies = create_from_spec(host, choices, ctx, None, &spec, 1, &Extras::default())?
            .into_iter()
            .filter(|o| host.zones().object(*o).map(|r| r.zone) == Some(ZoneId::Battlefield))
            .collect();
    }
    // CR 701.47b: the player amassed even if some or all of the actions were impossible.
    if armies.is_empty() {
        return Ok(None);
    }
    let chosen = choose_objects(
        host,
        choices,
        ctx,
        ObjectChoice {
            spec: None,
            default_chooser: ctx.controller,
            candidates: armies,
            min: 1,
            max: 1,
            cr: "CR 701.47a",
        },
    )?;
    // CR 701.47c: the chosen creature is "the amassed Army".
    let Some(army) = chosen.first().copied() else {
        return Ok(None);
    };
    if n > 0 && host.zones().object(army).is_some() {
        emit_events(
            host,
            choices,
            vec![GameEvent::AddCounters {
                target: CounterTarget::Object(army),
                kind: "+1/+1".to_owned(),
                amount: n,
            }],
        )?;
    }
    // CR 701.47a: if it isn't a [subtype], it becomes a [subtype] in addition to its other types.
    if let Some(view) = host.object(army)
        && !view.characteristics.subtypes.contains(subtype)
    {
        host.grant_subtype(army, subtype)
            .map_err(Interrupt::Error)?;
    }
    Ok(Some(army))
}

/// INCUBATE{n} (CR 701.53a, CR 701.53b, CR 111.10i): create one Incubator token (the
/// double-faced predefined token of the RulesVocabulary) that gets `n` +1/+1 counters; with
/// `n` of 0 or less the token is still created, without counters.
fn incubate<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    n: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let n = value_of(host, ctx, n)?.max(0);
    let spec = predefined(host, "Incubator")?;
    let mut extras = Extras::default();
    if n > 0 {
        extras.entry.counters.insert("+1/+1".to_owned(), n);
    }
    create_from_spec(host, choices, ctx, None, &spec, 1, &extras)?;
    Ok(())
}
