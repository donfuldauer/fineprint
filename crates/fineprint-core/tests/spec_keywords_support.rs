// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic board, selector evaluator and rule-set builder for the keyword macro spec
//! tests (REQ-DSL-014, REQ-TEST-001; CR 702.1b, 113.2c). Black-box: written from the #70
//! FP-068 Independent Tester brief, the pinned public API of `fineprint_core::keywords` and the
//! expansion table of docs/DECISIONS.md "#70 FP-068 — Keyword macro registry"; nothing here
//! reads the implementation.
//!
//! Each `spec_keywords_*.rs` test file includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): objects are bare numbers with invented
//! characteristics, every label is `test.*`.
//!
//! The test host plays the part of the engine's (not yet written) instantiation step: it expands
//! each object's keyword instances with the real registry and turns every generated STATIC RULE
//! node into a real `RuleEffect` of that object (source = the object, every player affected,
//! timestamps in board order), binding a `TARGETING_RULE` to the object it protects with
//! `"target_object"` (docs/DECISIONS.md #70, seam gap 1). Selectors in the generated params are
//! evaluated by [`World::select`], a small evaluator of the `ObjectSelectorAST` JSON forms the
//! macros emit, over the synthetic objects; an unknown form selects nothing (R12).

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::keywords::{Expansion, KeywordFacts, KeywordRegistry};
use fineprint_core::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, RuleKind, RuleModification};
use fineprint_dsl::expr::PlayerSelectorAST;
use serde_json::{Value, json};

/// Player 1 (the attacking / active player in the combat tests).
pub const KP1: PlayerId = PlayerId::new(1);
/// Player 2.
pub const KP2: PlayerId = PlayerId::new(2);

/// A quality used across the tests: "black" (`HAS_COLOR`).
pub fn q_black() -> Value {
    json!({"pred": "HAS_COLOR", "value": {"name": "black"}})
}

/// A second quality: "red" (`HAS_COLOR`).
pub fn q_red() -> Value {
    json!({"pred": "HAS_COLOR", "value": {"name": "red"}})
}

/// A third quality: "artifact" (`HAS_CARD_TYPE`).
pub fn q_artifact() -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}})
}

/// A `PAY_LIFE n` cost item in the `CostAST` wire form.
pub fn life_cost(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": n}})
}

/// A `PAY_MANA` cost item.
pub fn mana_cost(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// The real evergreen registry.
pub fn registry() -> KeywordRegistry {
    KeywordRegistry::evergreen()
}

/// A keyword instance with ability id `id`, keyword `keyword` and optional params (a JSON object;
/// any other JSON value is stored as no params).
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

/// A parameterless instance.
pub fn bare(keyword: &str) -> KeywordInstanceAST {
    inst("a1", keyword, None)
}

/// Expands one instance with the evergreen registry; panics with the error.
pub fn expand(k: &KeywordInstanceAST) -> Expansion {
    registry()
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

/// The generated STATIC RULE nodes of `kind`.
pub fn rules_of(e: &Expansion, kind: RuleKind) -> Vec<RuleModification> {
    e.rules()
        .into_iter()
        .filter(|r| r.kind == kind)
        .cloned()
        .collect()
}

/// All-false facts with no trample.
pub fn no_facts() -> KeywordFacts {
    KeywordFacts::default()
}

// ---------------------------------------------------------------------------------------------
// Synthetic objects
// ---------------------------------------------------------------------------------------------

/// One synthetic object (a permanent or a spell): characteristics plus keyword instances.
#[derive(Clone, Debug)]
pub struct Obj {
    pub id: u64,
    pub controller: PlayerId,
    pub owner: PlayerId,
    pub colors: BTreeSet<String>,
    pub types: BTreeSet<String>,
    pub power: i64,
    pub toughness: i64,
    pub instances: Vec<KeywordInstanceAST>,
}

impl Obj {
    /// A colorless creature `p`/`t` controlled and owned by `controller`.
    pub fn creature(id: u64, controller: PlayerId, p: i64, t: i64) -> Obj {
        Obj {
            id,
            controller,
            owner: controller,
            colors: BTreeSet::new(),
            types: ["Creature".to_owned()].into_iter().collect(),
            power: p,
            toughness: t,
            instances: Vec::new(),
        }
    }

    /// A non-creature object with these card types.
    pub fn thing(id: u64, controller: PlayerId, types: &[&str]) -> Obj {
        Obj {
            id,
            controller,
            owner: controller,
            colors: BTreeSet::new(),
            types: types.iter().map(|t| (*t).to_owned()).collect(),
            power: 0,
            toughness: 0,
            instances: Vec::new(),
        }
    }

    /// Adds a color.
    pub fn color(mut self, c: &str) -> Obj {
        self.colors.insert(c.to_owned());
        self
    }

    /// Adds parameterless keyword instances (ability ids `a<id>_<n>`).
    pub fn kw(mut self, keywords: &[&str]) -> Obj {
        for k in keywords {
            let n = self.instances.len();
            self.instances
                .push(inst(&format!("a{}_{n}", self.id), k, None));
        }
        self
    }

    /// Adds one keyword instance with params.
    pub fn kwp(mut self, keyword: &str, params: Value) -> Obj {
        let n = self.instances.len();
        self.instances
            .push(inst(&format!("a{}_{n}", self.id), keyword, Some(params)));
        self
    }

    /// The keyword ids this object has (`HAS_KEYWORD`, CR 702.1d).
    pub fn keywords(&self) -> BTreeSet<String> {
        self.instances.iter().map(|k| k.keyword.clone()).collect()
    }
}

/// The post-layer environment of the synthetic rule set: the listed players.
struct Players(Vec<PlayerId>);

impl PostLayerEnvironment for Players {
    fn players(&self) -> Vec<PlayerId> {
        self.0.clone()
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

/// The synthetic world: objects, their real expansions and the real rule set built from them.
#[derive(Clone, Debug)]
pub struct World {
    pub players: Vec<PlayerId>,
    pub objs: BTreeMap<u64, Obj>,
    pub exps: BTreeMap<u64, Expansion>,
    pub set: RuleSet,
}

impl World {
    /// Two players; every RULE node of every object's expansion is registered.
    pub fn new(objs: Vec<Obj>) -> World {
        World::filtered(objs, |_| true)
    }

    /// As [`World::new`], registering only the RULE nodes whose kind `keep` accepts.
    pub fn filtered(objs: Vec<Obj>, keep: impl Fn(RuleKind) -> bool) -> World {
        let reg = registry();
        let players = vec![KP1, KP2];
        let mut effects = PostLayerEffects::new();
        let mut map = BTreeMap::new();
        let mut exps = BTreeMap::new();
        let mut next = 1u64;
        for o in objs {
            let exp = reg
                .expand_all(&o.instances)
                .unwrap_or_else(|e| panic!("object {} should expand: {e:?}", o.id));
            for r in exp.rules() {
                if !keep(r.kind) {
                    continue;
                }
                let mut m = r.clone();
                // The instantiation step (DECISIONS #70 seam gap 1): bind the protected object.
                if m.kind == RuleKind::TargetingRule {
                    m.params.insert("target_object".to_owned(), json!(o.id));
                }
                let effect = RuleEffect {
                    source: Some(ObjectId::new(o.id)),
                    controller: o.controller,
                    timestamp: Timestamp::new(next),
                    origin: EffectOrigin::Static { granted_at: None },
                    players: PlayerAffected::Fixed(players.iter().copied().collect()),
                    modification: m,
                };
                effects
                    .register_rule(EffectId::new(next), effect)
                    .expect("register a keyword rule effect");
                next += 1;
            }
            exps.insert(o.id, exp);
            map.insert(o.id, o);
        }
        let set = build_rule_set(&effects, &Players(players.clone()));
        World {
            players,
            objs: map,
            exps,
            set,
        }
    }

    pub fn obj(&self, id: u64) -> &Obj {
        self.objs
            .get(&id)
            .unwrap_or_else(|| panic!("no object {id}"))
    }

    /// The merged facts of object `id`'s expansion.
    pub fn facts(&self, id: u64) -> KeywordFacts {
        self.exps.get(&id).map(|e| e.facts).unwrap_or_default()
    }

    /// The expansion of object `id`.
    pub fn exp(&self, id: u64) -> &Expansion {
        self.exps.get(&id).expect("an expanded object")
    }

    /// Whether `sel` (a player selector) selects `candidate`, read for an object controlled by
    /// `you`.
    pub fn player_selects(&self, sel: &Value, you: PlayerId, candidate: PlayerId) -> bool {
        if let Some(r) = sel.get("ref").and_then(Value::as_str) {
            return match r {
                "CONTROLLER" | "YOU" => candidate == you,
                "EACH_OPPONENT" | "OPPONENT" => candidate != you,
                _ => false,
            };
        }
        match sel.get("players").and_then(Value::as_str) {
            Some("ALL_PLAYERS") => true,
            Some("OPPONENTS") => candidate != you,
            _ => false,
        }
    }

    /// Whether the object selector `sel` selects object `subject`, with `{"ref":"SELF"}` =
    /// `self_id`. Unknown forms select nothing.
    pub fn select(&self, sel: &Value, subject: u64, self_id: Option<u64>) -> bool {
        let Some(o) = self.objs.get(&subject) else {
            return false;
        };
        let you = self_id
            .and_then(|s| self.objs.get(&s))
            .map_or(o.controller, |s| s.controller);
        if let Some(op) = sel.get("op").and_then(Value::as_str) {
            let conds = sel.get("conditions").and_then(Value::as_array);
            return match op {
                "AND" => conds.is_some_and(|c| c.iter().all(|x| self.select(x, subject, self_id))),
                "OR" => conds.is_some_and(|c| c.iter().any(|x| self.select(x, subject, self_id))),
                "NOT" => sel
                    .get("condition")
                    .is_some_and(|x| !self.select(x, subject, self_id)),
                _ => false,
            };
        }
        if let Some(pred) = sel.get("pred").and_then(Value::as_str) {
            let name = || {
                sel.get("value")
                    .and_then(|v| v.get("name"))
                    .and_then(Value::as_str)
            };
            return match pred {
                "IS_CREATURE" => o.types.contains("Creature"),
                "HAS_CARD_TYPE" => name().is_some_and(|n| o.types.contains(n)),
                "HAS_COLOR" => name().is_some_and(|n| o.colors.contains(n)),
                "HAS_KEYWORD" => sel
                    .get("keyword")
                    .and_then(Value::as_str)
                    .is_some_and(|k| o.keywords().contains(k)),
                "CONTROLLED_BY" => sel
                    .get("player")
                    .is_some_and(|p| self.player_selects(p, you, o.controller)),
                "OWNED_BY" => sel
                    .get("player")
                    .is_some_and(|p| self.player_selects(p, you, o.owner)),
                "SAME_AS" => {
                    sel.get("ref").and_then(Value::as_str) == Some("SELF")
                        && Some(subject) == self_id
                }
                _ => false,
            };
        }
        if let Some(r) = sel.get("ref").and_then(Value::as_str) {
            return r == "SELF" && Some(subject) == self_id;
        }
        if let Some(ids) = sel.get("ids").and_then(Value::as_array) {
            return ids.iter().any(|x| x.as_u64() == Some(subject));
        }
        // A zones-only filter selects every object (all synthetic objects are in play).
        sel.get("zones").is_some()
    }

    /// Whether the `param` selector of `entry` selects `subject` (`SELF` = the entry's source).
    pub fn entry_selects(&self, entry: &RuleEntry, param: &str, subject: u64) -> bool {
        let self_id = entry.source.map(|s| s.get());
        entry
            .modification
            .params
            .get(param)
            .is_some_and(|sel| self.select(sel, subject, self_id))
    }

    /// Whether some `kind` entry's `param` selector selects `subject`.
    pub fn any_entry_selects(&self, kind: RuleKind, param: &str, subject: u64) -> bool {
        self.set
            .entries(kind)
            .iter()
            .any(|e| self.entry_selects(e, param, subject))
    }
}

/// Parses a `"quality"` string a TARGETING_RULE carries back to JSON.
pub fn quality_json(text: &str) -> Value {
    serde_json::from_str(text).expect("the quality string is JSON text")
}
