// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic board for the combat and evasion keyword macro spec tests (REQ-DSL-014,
//! REQ-TURN-002, REQ-TEST-001). Black-box: written from the #71 FP-069 Independent Tester brief
//! and the "#71 pinned expansions" table of docs/DECISIONS.md only; nothing here reads the
//! implementation of the macros.
//!
//! `spec_keywords_combat_family.rs` includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): objects are bare numbers with invented
//! characteristics.
//!
//! The board plays the part of the engine's (not yet written) instantiation step: it expands
//! each object's keyword instances with the real registry (evergreen + combat) and turns every
//! generated STATIC RULE node into a real `RuleEffect` of that object (source = the object,
//! every player affected, timestamps in board order), as the #70 spec tests do. Unlike #70's
//! hand-written selector evaluator, every generated selector, predicate and value expression is
//! decoded into the DSL AST and evaluated by the REAL interpreter (`fineprint_core::interp`)
//! over [`Board`], which implements `InterpEnv`: `SELF` is the entry's source, and
//! `DEFENDING_PLAYER` of a creature is the other player (DECISIONS #71, seam gap 7). Any
//! selector the DSL refuses, or that the interpreter cannot evaluate, selects nothing (R12).

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::events::History;
use fineprint_core::interp::{
    EvalContext, InterpEnv, ObjectView, PlayerStat, Referent, eval_predicate_object, eval_value,
    resolve_players, select_objects,
};
use fineprint_core::keywords::{Expansion, KeywordRegistry, register_combat};
use fineprint_core::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use fineprint_core::memory::Memory;
use fineprint_core::objects::Characteristics;
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, RuleModification};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ValueExpressionAST, Zone,
};
use serde_json::{Value, json};

/// Player 1 (the attacking / active player in the combat tests).
pub const P1: PlayerId = PlayerId::new(1);
/// Player 2 (the defending player).
pub const P2: PlayerId = PlayerId::new(2);

/// The fifteen combat ids of the brief, ascending.
pub const COMBAT: [&str; 15] = [
    "AFFLICT",
    "BANDING",
    "BUSHIDO",
    "EXALTED",
    "FEAR",
    "FLANKING",
    "HORSEMANSHIP",
    "INTIMIDATE",
    "LANDWALK",
    "MENTOR",
    "PROVOKE",
    "RAMPAGE",
    "SHADOW",
    "SKULK",
    "TRAINING",
];

/// The registry the brief prescribes: `KeywordRegistry::evergreen()` then `register_combat`.
pub fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::evergreen();
    register_combat(&mut r).expect("register_combat on the evergreen registry");
    r
}

/// A keyword instance with ability id `id` and optional params (a JSON object; any other JSON
/// value is stored as no params).
pub fn inst(id: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    KeywordInstanceAST {
        base: AbilityBase::new(id),
        keyword: keyword.to_owned(),
        params,
    }
}

/// A parameterless instance with ability id `a1`.
pub fn bare(keyword: &str) -> KeywordInstanceAST {
    inst("a1", keyword, None)
}

/// An `n`-parameter instance (`RAMPAGE`, `BUSHIDO`, `AFFLICT`) with ability id `a1`.
pub fn with_n(keyword: &str, n: i64) -> KeywordInstanceAST {
    inst("a1", keyword, Some(json!({ "n": n })))
}

/// Expands one instance with [`reg`]; panics with the error.
pub fn expand(k: &KeywordInstanceAST) -> Expansion {
    reg()
        .expand(k)
        .unwrap_or_else(|e| panic!("{} should expand: {e:?}", k.keyword))
}

/// The JSON of every generated ability.
pub fn abilities_json(e: &Expansion) -> Vec<Value> {
    e.abilities
        .iter()
        .map(|a| serde_json::to_value(a).expect("an ability serializes"))
        .collect()
}

/// The JSON of every generated TRIGGERED ability.
pub fn triggered_json(e: &Expansion) -> Vec<Value> {
    e.triggered()
        .into_iter()
        .map(|t| serde_json::to_value(t).expect("a triggered ability serializes"))
        .collect()
}

/// `{"ref":"SELF"}`.
pub fn s() -> Value {
    json!({"ref": "SELF"})
}

/// `{"ref":"TARGET","slot":0}`.
pub fn t0() -> Value {
    json!({"ref": "TARGET", "slot": 0})
}

/// `{"pred":"HAS_KEYWORD","keyword":k}`.
pub fn hk(k: &str) -> Value {
    json!({"pred": "HAS_KEYWORD", "keyword": k})
}

/// The pinned `PUMP(sel, P, T)` instruction.
pub fn pump(sel: Value, p: Value, t: Value) -> Value {
    json!({
        "op": "CREATE_CONTINUOUS_EFFECT",
        "effects": [{
            "type": "CHAR",
            "layer": "7c",
            "affected": sel,
            "modification": {"op": "MODIFY_PT", "power": p, "toughness": t}
        }],
        "duration": {"kind": "UNTIL_END_OF_TURN"}
    })
}

/// A pinned TRIGGERED ability on an EVENT trigger.
pub fn triggered(id: &str, event: Value, extra: &[(&str, Value)], effect: Value) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("kind".to_owned(), json!("TRIGGERED"));
    m.insert("abilityId".to_owned(), json!(id));
    m.insert(
        "trigger".to_owned(),
        json!({"mode": "EVENT", "event": event}),
    );
    for (k, v) in extra {
        m.insert((*k).to_owned(), v.clone());
    }
    m.insert("effect".to_owned(), effect);
    Value::Object(m)
}

/// The pinned table allows a `MODIFY_PT` amount to be written as `{"LITERAL":N}` or as the
/// integer N (DECISIONS #71: "`N` is the `n` param as `{"LITERAL":N}` or the integer N").
/// This rewrites every `{"LITERAL":k}` that is directly the `power` or `toughness` of a
/// `MODIFY_PT` modification into the integer `k`, so both encodings compare equal; nothing
/// else is touched.
pub fn normalize_pt(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let is_pt = m.get("op").and_then(Value::as_str) == Some("MODIFY_PT");
            Value::Object(
                m.iter()
                    .map(|(k, x)| {
                        let x = if is_pt && (k == "power" || k == "toughness") {
                            match x.get("LITERAL") {
                                Some(n) if x.as_object().is_some_and(|o| o.len() == 1) => n.clone(),
                                _ => normalize_pt(x),
                            }
                        } else {
                            normalize_pt(x)
                        };
                        (k.clone(), x)
                    })
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(normalize_pt).collect()),
        other => other.clone(),
    }
}

/// A `MODIFY_PT` amount as an integer, in either pinned encoding.
pub fn pt_amount(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.get("LITERAL").and_then(Value::as_i64))
}

// ---------------------------------------------------------------------------------------------
// Synthetic objects
// ---------------------------------------------------------------------------------------------

/// One synthetic permanent: characteristics, status and keyword instances.
#[derive(Clone, Debug)]
pub struct Obj {
    pub id: u64,
    pub controller: PlayerId,
    pub colors: u8,
    pub card_types: BTreeSet<String>,
    pub subtypes: BTreeSet<String>,
    pub supertypes: BTreeSet<String>,
    pub power: Option<i64>,
    pub toughness: Option<i64>,
    pub attacking: bool,
    pub blocking: bool,
    pub tapped: bool,
    pub instances: Vec<KeywordInstanceAST>,
}

fn words(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// The color bit of a color word (W = 1, U = 2, B = 4, R = 8, G = 16).
pub fn color_bit(word: &str) -> u8 {
    match word {
        "white" => 1,
        "blue" => 2,
        "black" => 4,
        "red" => 8,
        "green" => 16,
        other => panic!("not a color word: {other}"),
    }
}

impl Obj {
    /// A colorless creature `p`/`t` controlled by `controller`.
    pub fn creature(id: u64, controller: PlayerId, p: i64, t: i64) -> Obj {
        Obj {
            id,
            controller,
            colors: 0,
            card_types: words(&["Creature"]),
            subtypes: BTreeSet::new(),
            supertypes: BTreeSet::new(),
            power: Some(p),
            toughness: Some(t),
            attacking: false,
            blocking: false,
            tapped: false,
            instances: Vec::new(),
        }
    }

    /// A land with these supertypes and subtypes.
    pub fn land(id: u64, controller: PlayerId, supertypes: &[&str], subtypes: &[&str]) -> Obj {
        Obj {
            id,
            controller,
            colors: 0,
            card_types: words(&["Land"]),
            subtypes: words(subtypes),
            supertypes: words(supertypes),
            power: None,
            toughness: None,
            attacking: false,
            blocking: false,
            tapped: false,
            instances: Vec::new(),
        }
    }

    /// Adds a color.
    pub fn color(mut self, c: &str) -> Obj {
        self.colors |= color_bit(c);
        self
    }

    /// Adds a card type.
    pub fn card_type(mut self, t: &str) -> Obj {
        self.card_types.insert(t.to_owned());
        self
    }

    /// Marks it attacking.
    pub fn attacking(mut self) -> Obj {
        self.attacking = true;
        self
    }

    /// Marks it blocking.
    pub fn blocking(mut self) -> Obj {
        self.blocking = true;
        self
    }

    /// Marks it tapped.
    pub fn tapped(mut self) -> Obj {
        self.tapped = true;
        self
    }

    /// Adds parameterless keyword instances (ability ids `o<id>_<n>`).
    pub fn kw(mut self, keywords: &[&str]) -> Obj {
        for k in keywords {
            let n = self.instances.len();
            self.instances
                .push(inst(&format!("o{}_{n}", self.id), k, None));
        }
        self
    }

    /// Adds one keyword instance with params.
    pub fn kwp(mut self, keyword: &str, params: Value) -> Obj {
        let n = self.instances.len();
        self.instances
            .push(inst(&format!("o{}_{n}", self.id), keyword, Some(params)));
        self
    }

    /// The keyword ids this object has (`HAS_KEYWORD`).
    pub fn keywords(&self) -> BTreeSet<String> {
        self.instances.iter().map(|k| k.keyword.clone()).collect()
    }

    fn view(&self) -> ObjectView {
        let characteristics = Characteristics {
            names: words(&[&format!("test.object_{}", self.id)]),
            mana_cost: None,
            color_indicator: None,
            colors: ColorBitmask::new(self.colors).expect("valid colors"),
            supertypes: self.supertypes.clone(),
            card_types: self.card_types.clone(),
            subtypes: self.subtypes.clone(),
            rules_text: TextTokenStream::default(),
            abilities: Vec::new(),
            power: None,
            toughness: None,
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        };
        let mut v = ObjectView::new(
            ObjectId::new(self.id),
            Zone::Battlefield,
            self.controller,
            characteristics,
        );
        v.controller = Some(self.controller);
        v.power = self.power;
        v.toughness = self.toughness;
        v.attacking = self.attacking;
        v.blocking = self.blocking;
        v.tapped = self.tapped;
        v.keywords = self.keywords();
        v
    }
}

/// The post-layer environment of the synthetic rule set: both players.
struct Players;

impl PostLayerEnvironment for Players {
    fn players(&self) -> Vec<PlayerId> {
        vec![P1, P2]
    }

    fn matches_player(
        &self,
        _selector: &PlayerSelectorAST,
        _controller: PlayerId,
        _source: Option<ObjectId>,
        _candidate: PlayerId,
    ) -> bool {
        false
    }
}

/// A rule node registered outside the objects' static abilities (e.g. the RULE part of a
/// resolved trigger's continuous effect), with the target slots its selectors read.
#[derive(Clone, Debug)]
pub struct ExtraRule {
    pub source: u64,
    pub modification: RuleModification,
    pub targets: Vec<Option<Referent>>,
}

/// The synthetic board: objects, their real expansions, the real rule set built from them and
/// the real interpreter's view of it.
#[derive(Clone, Debug)]
pub struct Board {
    pub objs: BTreeMap<u64, Obj>,
    pub exps: BTreeMap<u64, Expansion>,
    pub set: RuleSet,
    /// Target slots per registered rule effect (the instantiation step's binding).
    pub targets: BTreeMap<EffectId, Vec<Option<Referent>>>,
    history: History,
}

impl Board {
    /// Every RULE node of every object's expansion is registered.
    pub fn new(objs: Vec<Obj>) -> Board {
        Board::with_extra(objs, Vec::new())
    }

    /// As [`Board::new`], also registering `extra` after the static nodes.
    pub fn with_extra(objs: Vec<Obj>, extra: Vec<ExtraRule>) -> Board {
        let r = reg();
        let mut effects = PostLayerEffects::new();
        let mut map = BTreeMap::new();
        let mut exps = BTreeMap::new();
        let mut targets = BTreeMap::new();
        let mut next = 1u64;
        let mut push = |effects: &mut PostLayerEffects,
                        source: u64,
                        controller: PlayerId,
                        m: RuleModification,
                        origin: EffectOrigin| {
            let effect = RuleEffect {
                source: Some(ObjectId::new(source)),
                controller,
                timestamp: Timestamp::new(next),
                origin,
                players: PlayerAffected::Fixed([P1, P2].into_iter().collect()),
                modification: m,
            };
            effects
                .register_rule(EffectId::new(next), effect)
                .expect("register a keyword rule effect");
            next += 1;
            EffectId::new(next - 1)
        };
        for o in objs {
            let exp = r
                .expand_all(&o.instances)
                .unwrap_or_else(|e| panic!("object {} should expand: {e:?}", o.id));
            for m in exp.rules() {
                push(
                    &mut effects,
                    o.id,
                    o.controller,
                    m.clone(),
                    EffectOrigin::Static { granted_at: None },
                );
            }
            exps.insert(o.id, exp);
            map.insert(o.id, o);
        }
        for x in extra {
            let controller = map.get(&x.source).map_or(P1, |o: &Obj| o.controller);
            let id = push(
                &mut effects,
                x.source,
                controller,
                x.modification,
                EffectOrigin::Resolved,
            );
            targets.insert(id, x.targets);
        }
        let set = build_rule_set(&effects, &Players);
        Board {
            objs: map,
            exps,
            set,
            targets,
            history: History::default(),
        }
    }

    pub fn obj(&self, id: u64) -> &Obj {
        self.objs
            .get(&id)
            .unwrap_or_else(|| panic!("no object {id}"))
    }

    /// The expansion of object `id`.
    pub fn exp(&self, id: u64) -> &Expansion {
        self.exps.get(&id).expect("an expanded object")
    }

    /// The evaluation context of an ability of `source`: `SELF` = `source`, controller its
    /// controller.
    pub fn ctx(&self, source: u64) -> EvalContext {
        let controller = self.objs.get(&source).map_or(P1, |o| o.controller);
        let mut c = EvalContext::new(controller);
        c.source = Some(ObjectId::new(source));
        c
    }

    /// The context of a rule entry: its source and the targets bound to it.
    pub fn entry_ctx(&self, entry: &RuleEntry) -> EvalContext {
        let mut c = match entry.source {
            Some(s) => self.ctx(s.get()),
            None => EvalContext::new(entry.controller),
        };
        c.controller = entry.controller;
        if let Some(t) = self.targets.get(&entry.id) {
            c.targets = t.clone();
        }
        c
    }

    /// Whether the object selector JSON `sel` selects `subject` in `ctx` (real interpreter).
    /// A selector the DSL refuses, or an interpreter error, selects nothing (R12).
    pub fn selects_in(&self, sel: &Value, subject: u64, ctx: &EvalContext) -> bool {
        let Ok(ast) = serde_json::from_value::<ObjectSelectorAST>(sel.clone()) else {
            return false;
        };
        select_objects(self, ctx, &ast)
            .map(|r| r.items.contains(&ObjectId::new(subject)))
            .unwrap_or(false)
    }

    /// [`Board::selects_in`] with the context of an ability of `source`.
    pub fn selects(&self, sel: &Value, subject: u64, source: u64) -> bool {
        self.selects_in(sel, subject, &self.ctx(source))
    }

    /// Whether the entry's `param` selector selects `subject` (`SELF` = the entry's source).
    pub fn entry_selects(&self, entry: &RuleEntry, param: &str, subject: u64) -> bool {
        entry
            .modification
            .params
            .get(param)
            .is_some_and(|sel| self.selects_in(sel, subject, &self.entry_ctx(entry)))
    }

    /// The predicate JSON `pred` on object `subject` in `ctx` (real interpreter).
    pub fn pred_in(&self, pred: &Value, subject: u64, ctx: &EvalContext) -> bool {
        let ast = serde_json::from_value::<PredicateAST>(pred.clone())
            .unwrap_or_else(|e| panic!("the DSL decodes the predicate {pred}: {e}"));
        let view = self.obj(subject).view();
        eval_predicate_object(self, ctx, &ast, &view)
            .unwrap_or_else(|e| panic!("the predicate {pred} evaluates: {e:?}"))
    }

    /// The value expression JSON `expr` in `ctx` (real interpreter).
    pub fn value_in(&self, expr: &Value, ctx: &EvalContext) -> i64 {
        let ast = serde_json::from_value::<ValueExpressionAST>(expr.clone())
            .unwrap_or_else(|e| panic!("the DSL decodes the value {expr}: {e}"));
        eval_value(self, ctx, &ast).unwrap_or_else(|e| panic!("the value {expr} evaluates: {e:?}"))
    }

    /// The players the player selector JSON `sel` selects in `ctx` (real interpreter).
    pub fn players_in(&self, sel: &Value, ctx: &EvalContext) -> Vec<PlayerId> {
        let ast = serde_json::from_value::<PlayerSelectorAST>(sel.clone())
            .unwrap_or_else(|e| panic!("the DSL decodes the player selector {sel}: {e}"));
        resolve_players(self, ctx, &ast)
            .unwrap_or_else(|e| panic!("the player selector {sel} evaluates: {e:?}"))
            .items
    }
}

impl InterpEnv for Board {
    fn players(&self) -> Vec<PlayerId> {
        vec![P1, P2]
    }

    fn active_player(&self) -> Option<PlayerId> {
        Some(P1)
    }

    fn turn_number(&self) -> u64 {
        2
    }

    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        if zone == Zone::Battlefield {
            // Deliberately descending: the interpreter must not depend on the order (R3).
            self.objs
                .keys()
                .rev()
                .map(|&id| ObjectId::new(id))
                .collect()
        } else {
            Vec::new()
        }
    }

    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.objs.get(&id.get()).map(Obj::view)
    }

    fn lki(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }

    fn player_stat(&self, player: PlayerId, _stat: &PlayerStat) -> Option<i64> {
        [P1, P2].contains(&player).then_some(0)
    }

    fn devotion(&self, _player: PlayerId, _colors: &[String]) -> i64 {
        0
    }

    fn has_max_speed(&self, _player: PlayerId) -> bool {
        false
    }

    fn history(&self) -> &History {
        &self.history
    }

    fn attached_to(&self, _object: ObjectId) -> Option<Referent> {
        None
    }

    /// The other player is the defending player of any creature (two-player game).
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.objs
            .get(&attacker.get())
            .map(|o| if o.controller == P1 { P2 } else { P1 })
    }

    fn memory(&self, _object: ObjectId) -> Option<&Memory> {
        None
    }

    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        Vec::new()
    }

    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        Vec::new()
    }

    fn mana_spent_to_cast(&self, _spell: ObjectId, _color: Option<&str>) -> i64 {
        0
    }

    fn text_token_value(&self, _source: ObjectId, _token_id: &str) -> Option<String> {
        None
    }
}

/// `Referent::Object(n)`.
pub fn robj(n: u64) -> Referent {
    Referent::Object(ObjectId::new(n))
}

// ---------------------------------------------------------------------------------------------
// Deterministic randomness (fixed seed; no clock, R3/R7)
// ---------------------------------------------------------------------------------------------

/// xorshift64*.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// Fisher-Yates.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}
