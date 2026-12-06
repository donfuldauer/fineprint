// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::native` spec tests (REQ-DSL-015, REQ-TURN-003,
//! REQ-EVENT-001, REQ-CORE-006). Black-box: written from the work-item brief only, against the
//! public API of `fineprint_core::native`. Every card and native here is synthetic and
//! neutrally named (R5).
//!
//! Each `spec_native_*.rs` file includes this file with `mod spec_native_support;`; on its own it
//! is an empty test target. It provides:
//! - test natives (`n_*`) of the `NativeFn` shape, each a plain function item;
//! - [`Combo`]: a host double that combines the effects `Host` (real replacement bus) with a
//!   turn-control `RFake` and a `PlayerControl`, and can hide either seam;
//! - builders of synthetic card definitions with native nodes, and of declarations;
//! - [`Lcg`], a seeded generator for the property tests (R3: no system source).

#![allow(dead_code, unused_imports)]

#[path = "spec_effects_support.rs"]
pub mod eff;

#[path = "spec_turn_control_support.rs"]
pub mod tc;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, Interrupt, PendingChoiceRequest,
    Status,
};
use fineprint_core::effects::{EffectHost, ExileReturn, PlayPermission, Prohibited};
use fineprint_core::events::{EventBatch, GameEvent, History};
use fineprint_core::interp::{InterpEnv, ObjectView, PlayerStat, Referent};
use fineprint_core::knowledge::Knowledge;
use fineprint_core::memory::Memory;
use fineprint_core::native::*;
use fineprint_core::replacement::{BusReport, ReplacementRegistry};
use fineprint_core::turn::{PlayerControl, RestartHost};
use fineprint_core::txn::Transactional;
use fineprint_core::zones::{ZoneKind, Zones};
use fineprint_dsl::ability::{Layer, RuleKind};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::effect::{DurationAST, NativeEffectAST};
use fineprint_dsl::expr::Zone;
use serde_json::{Value, json};

pub use eff::{Host, Lcg};

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const P3: PlayerId = PlayerId::new(3);

// ---------------------------------------------------------------------------------------------
// keys, declarations, calls
// ---------------------------------------------------------------------------------------------

/// `NativeKey::new(id, version)`.
pub fn key(id: &str, version: u32) -> NativeKey {
    NativeKey::new(id, version)
}

/// A call with empty params and no declared layers or kinds.
pub fn ast(id: &str, version: u32) -> NativeEffectAST {
    NativeEffectAST::new(id, version)
}

/// A declaration of exactly `layers` and `kinds`.
pub fn decl(layers: &[Layer], kinds: &[RuleKind]) -> NativeDeclaration {
    NativeDeclaration::new(layers.iter().copied(), kinds.iter().copied())
}

/// The empty declaration.
pub fn empty_decl() -> NativeDeclaration {
    NativeDeclaration::default()
}

/// An id of the valid shape for an index: `native.t.s<i>`.
pub fn gen_id(i: u64) -> String {
    format!("native.t.s{i}")
}

/// A spec of the no-op native.
pub fn spec_of(id: &str, version: u32, declaration: NativeDeclaration) -> NativeSpec {
    NativeSpec::new(key(id, version), declaration, n_noop)
}

/// A registry holding a no-op native for each `(id, version, declaration)`, registered in the
/// given order (panics on a registration error).
pub fn registry_of(items: &[(&str, u32, NativeDeclaration)]) -> NativeRegistry {
    let mut r = NativeRegistry::new();
    for (id, v, d) in items {
        r.register(spec_of(id, *v, d.clone()))
            .unwrap_or_else(|e| panic!("registering {id}@{v}: {e}"));
    }
    r
}

/// A neutral-id no-op registry for definition tests: `native.t.alpha@1` (empty declaration),
/// `native.t.beta@1`, `native.t.beta@2` and `native.t.gamma@1` (declares layer 4 and
/// `COST_INCREASE`).
pub fn def_registry() -> NativeRegistry {
    registry_of(&[
        ("native.t.alpha", 1, empty_decl()),
        ("native.t.beta", 1, empty_decl()),
        ("native.t.beta", 2, empty_decl()),
        (
            "native.t.gamma",
            1,
            decl(&[Layer::L4], &[RuleKind::CostIncrease]),
        ),
    ])
}

// ---------------------------------------------------------------------------------------------
// test natives (NativeFn shape)
// ---------------------------------------------------------------------------------------------

/// Does nothing: no emit, empty output.
pub fn n_noop(
    _host: &mut dyn NativeHost,
    _call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    Ok(NativeOutput::default())
}

/// The batch of one `LifeChange`.
pub fn life_batch(player: PlayerId, delta: i64) -> EventBatch {
    EventBatch::from_events(vec![GameEvent::LifeChange { player, delta }])
}

/// Emits one batch (`LifeChange` of `call.controller` by `params.n`, default 3) through the host
/// and reports the bus report.
pub fn n_gain(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let delta = call.params.get("n").and_then(Value::as_i64).unwrap_or(3);
    let report = host.emit(choices, life_batch(call.controller, delta))?;
    Ok(NativeOutput { bus: vec![report] })
}

/// Emits two batches in order (`P1` +1, then `P2` +2) and reports both bus reports in order.
pub fn n_two_batches(
    host: &mut dyn NativeHost,
    _call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let a = host.emit(choices, life_batch(P1, 1))?;
    let b = host.emit(choices, life_batch(P2, 2))?;
    Ok(NativeOutput { bus: vec![a, b] })
}

/// Emits one `LifeChange` of the controller whose delta encodes the call: `params.n` (default 0)
/// plus 100 times the source object id (0 without a source).
pub fn n_probe(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let n = call.params.get("n").and_then(Value::as_i64).unwrap_or(0);
    let src = call
        .source
        .map_or(0, |s| i64::try_from(s.get()).unwrap_or(0));
    let report = host.emit(choices, life_batch(call.controller, n + 100 * src))?;
    Ok(NativeOutput { bus: vec![report] })
}

/// The error the failing native returns.
pub const FAIL_TEXT: &str = "test native failed on purpose";

/// Fails with a procedure error before touching the host.
pub fn n_fail(
    _host: &mut dyn NativeHost,
    _call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    Err(Interrupt::Error(ChoiceError::Procedure(
        FAIL_TEXT.to_string(),
    )))
}

/// Emits one batch, then fails: the host changed but nothing is reported.
pub fn n_emit_then_fail(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    host.emit(choices, life_batch(call.controller, 1))?;
    Err(Interrupt::Error(ChoiceError::Procedure(
        FAIL_TEXT.to_string(),
    )))
}

/// Asks the controller one question (a one-candidate `CHOOSE_PLAYER`), then emits one batch.
/// The first run suspends with `Interrupt::Pending`, which must propagate unchanged.
pub fn n_ask_then_gain(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let mut req = tc::request(call.controller, &[], false);
    req.request_id = choices.next_request_id();
    let _answer = choices.ask(req)?;
    let report = host.emit(choices, life_batch(call.controller, 3))?;
    Ok(NativeOutput { bus: vec![report] })
}

// ---------------------------------------------------------------------------------------------
// hosts
// ---------------------------------------------------------------------------------------------

// `Host` is a type of the test crate, so this local impl is allowed. The default seams are `None`.
impl NativeHost for Host {}

/// The host double with both turn seams switchable: the effects `Host` (real replacement bus),
/// a turn-control [`tc::RFake`] and a [`PlayerControl`]. Every `EffectHost` and `InterpEnv`
/// method delegates to `host`.
#[derive(Clone)]
pub struct Combo {
    pub host: Host,
    pub control: PlayerControl,
    pub rfake: tc::RFake,
    pub with_control: bool,
    pub with_restart: bool,
}

impl Combo {
    /// Two players in both parts; both seams present.
    pub fn new() -> Combo {
        let mut rfake = tc::RFake::new(2, 10);
        rfake.m.starting = Some(P1);
        Combo {
            host: Host::new(),
            control: PlayerControl::new(),
            rfake,
            with_control: true,
            with_restart: true,
        }
    }

    /// The same, with neither seam.
    pub fn bare() -> Combo {
        Combo {
            with_control: false,
            with_restart: false,
            ..Combo::new()
        }
    }
}

impl Default for Combo {
    fn default() -> Combo {
        Combo::new()
    }
}

impl Transactional for Combo {
    fn state_hash(&self) -> Digest {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(self.host.hash().as_bytes());
        bytes.extend_from_slice(format!("{:?}", self.control).as_bytes());
        bytes.extend_from_slice(self.rfake.state_hash().as_bytes());
        sha256(&bytes)
    }

    fn priority_player(&self) -> Option<PlayerId> {
        None
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl NativeHost for Combo {
    fn player_control_mut(&mut self) -> Option<&mut PlayerControl> {
        if self.with_control {
            Some(&mut self.control)
        } else {
            None
        }
    }

    fn restart_host(&mut self) -> Option<&mut dyn RestartHost> {
        if self.with_restart {
            let r: &mut dyn RestartHost = &mut self.rfake;
            Some(r)
        } else {
            None
        }
    }
}

impl InterpEnv for Combo {
    fn players(&self) -> Vec<PlayerId> {
        self.host.players()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.host.active_player()
    }
    fn turn_number(&self) -> u64 {
        self.host.turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.host.objects_in(zone)
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.host.object(id)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        InterpEnv::lki(&self.host, id)
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        self.host.player_stat(player, stat)
    }
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        self.host.devotion(player, colors)
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.host.has_max_speed(player)
    }
    fn history(&self) -> &History {
        self.host.history()
    }
    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        self.host.attached_to(object)
    }
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.host.defending_player(attacker)
    }
    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        InterpEnv::memory(&self.host, object)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.host.spells_cast_this_turn()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.host.creatures_died_this_turn()
    }
    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64 {
        self.host.mana_spent_to_cast(spell, color)
    }
    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String> {
        self.host.text_token_value(source, token_id)
    }
}

impl EffectHost for Combo {
    fn zones(&self) -> &Zones {
        EffectHost::zones(&self.host)
    }
    fn knowledge(&self) -> &Knowledge {
        EffectHost::knowledge(&self.host)
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        self.host.knowledge_mut()
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.host.emit(choices, batch)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        self.host.registry_mut()
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.host.next_effect_id()
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.host.random_below(n)
    }
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.host.shuffle_library(player)
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        self.host.prohibited(what)
    }
    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool {
        self.host.duration_already_ended(duration, source)
    }
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.host.grant_play_permission(grant, duration)
    }
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.host.schedule_exile_return(ret, duration)
    }
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.host.expire_effect(effect, duration)
    }
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.host.clear_damage_and_remove_from_combat(object)
    }
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[fineprint_dsl::ability::CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.host.pay_unless_cost(choices, payer, cost, source)
    }
}

// ---------------------------------------------------------------------------------------------
// driving an invocation through a choice session
// ---------------------------------------------------------------------------------------------

/// The result of an invocation: the report, or the procedure error as data.
pub type Inv = Result<NativeReport, ChoiceError>;

/// Answers every request with its timeout default.
pub fn defaults(req: &PendingChoiceRequest) -> ChoiceResponse {
    req.default_on_timeout.clone()
}

/// The procedure running `registry.invoke(..)`: `Interrupt::Error` becomes data, `Pending`
/// stays an interrupt.
pub fn invoke_proc<'r, S: NativeHost>(
    registry: &'r NativeRegistry,
    call: &'r NativeEffectAST,
    controller: PlayerId,
    source: Option<ObjectId>,
) -> impl Fn(&mut S, &mut ChoiceContext<'_>) -> Result<Inv, Interrupt> + 'r {
    move |h: &mut S, c: &mut ChoiceContext<'_>| match registry
        .invoke(h, call, controller, source, c)
    {
        Ok(r) => Ok(Ok(r)),
        Err(Interrupt::Error(e)) => Ok(Err(e)),
        Err(p @ Interrupt::Pending(_)) => Err(p),
    }
}

/// Runs one invocation on `base` to completion (requests answered with their defaults) and
/// returns the final host and the outcome.
pub fn invoke<S: NativeHost + Transactional + Clone>(
    registry: &NativeRegistry,
    base: S,
    call: &NativeEffectAST,
    controller: PlayerId,
    source: Option<ObjectId>,
) -> (S, Inv) {
    tc::run_session(
        base,
        invoke_proc::<S>(registry, call, controller, source),
        defaults,
    )
    .expect("the session runs")
}

// ---------------------------------------------------------------------------------------------
// synthetic card definitions with native nodes
// ---------------------------------------------------------------------------------------------

/// The JSON of a native node with empty params and no declared layers or kinds.
pub fn node(id: &str, version: u64) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": version, "params": {}})
}

/// The JSON of a native node with `params`.
pub fn node_with(id: &str, version: u64, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": version, "params": params})
}

/// The JSON of a native node declaring `layers` (wire strings) and `kinds` (wire strings).
pub fn node_declaring(id: &str, version: u64, layers: &[&str], kinds: &[&str]) -> Value {
    let mut v = node(id, version);
    let m = v.as_object_mut().expect("object");
    if !layers.is_empty() {
        m.insert("layers".to_string(), json!(layers));
    }
    if !kinds.is_empty() {
        m.insert("ruleKinds".to_string(), json!(kinds));
    }
    v
}

/// A harmless non-native instruction.
pub fn draw_instruction() -> Value {
    json!({"op": "DRAW", "count": {"LITERAL": 1}, "player": {"ref": "CONTROLLER"}})
}

/// A synthetic definition JSON: one face per entry of `faces`, one spell ability per entry of a
/// face, each ability holding the given effect list. The shape follows tests/fixtures/cards.
pub fn card_json(faces: &[Vec<Vec<Value>>]) -> Value {
    let face_values: Vec<Value> = faces
        .iter()
        .enumerate()
        .map(|(f, abilities)| {
            let abs: Vec<Value> = abilities
                .iter()
                .enumerate()
                .map(|(a, effects)| {
                    json!({
                        "abilityId": format!("f{f}a{a}"),
                        "effect": effects,
                        "kind": "SPELL",
                        "textSpan": [0, 0]
                    })
                })
                .collect();
            json!({
                "abilities": abs,
                "cardTypes": ["Sorcery"],
                "faceKind": if f == 0 { "MAIN" } else { "BACK" },
                "manaCost": "{2}{U}",
                "name": format!("test.native_face_{f}"),
                "subtypes": [],
                "supertypes": [],
                "text": []
            })
        })
        .collect();
    json!({
        "cardDefId": "test.native_card",
        "colorIdentity": 2,
        "definitionHash": "0000000000000000000000000000000000000000000000000000000000000000",
        "digitalOnly": false,
        "dslVersion": "1.0",
        "faces": face_values,
        "layout": if faces.len() > 1 { "DFC_NONMODAL" } else { "NORMAL" },
        "legalities": {"testformat": "LEGAL"},
        "source": {
            "oracleTextHash": "0000000000000000000000000000000000000000000000000000000000000000",
            "origin": "PARSER",
            "rulesBaseline": "test-baseline"
        },
        "supportStatus": "AUTO_PARSED"
    })
}

/// Decodes a definition JSON (plain serde; the hash is not checked by it).
pub fn decode_def(v: Value) -> CardDefinitionDSL {
    serde_json::from_value(v).expect("a valid synthetic definition")
}

/// A one-face, one-ability definition holding `effects`, sealed so its hash is valid.
pub fn def_of(effects: Vec<Value>) -> CardDefinitionDSL {
    decode_def(card_json(&[vec![effects]]))
        .seal()
        .expect("seals")
}

/// A definition of `faces` (see [`card_json`]), sealed.
pub fn def_faces(faces: &[Vec<Vec<Value>>]) -> CardDefinitionDSL {
    decode_def(card_json(faces)).seal().expect("seals")
}

/// The `(key, count)` pairs of a usage in iteration order. Works whether `iter()` yields owned or
/// borrowed items.
pub fn pairs(usage: &NativeUsage) -> Vec<(NativeKey, u64)> {
    use std::borrow::Borrow;
    fn conv<K: Borrow<NativeKey>, C: Borrow<u64>>(k: K, c: C) -> (NativeKey, u64) {
        (k.borrow().clone(), *c.borrow())
    }
    usage.iter().map(|(k, c)| conv(k, c)).collect()
}

/// A usage built from `(key, count)` pairs through `add`.
pub fn usage_of(items: &[(NativeKey, u64)]) -> NativeUsage {
    let mut u = NativeUsage::new();
    for (k, n) in items {
        for _ in 0..*n {
            u.add(k.clone());
        }
    }
    u
}

/// The `Display` strings of the errors, in order.
pub fn texts(errors: &[NativeError]) -> Vec<String> {
    errors.iter().map(ToString::to_string).collect()
}

// ---------------------------------------------------------------------------------------------
// random generators for property tests
// ---------------------------------------------------------------------------------------------

/// A random valid key (small id alphabet so collisions happen).
pub fn rand_key(rng: &mut Lcg) -> NativeKey {
    let segs = rng.range(1, 3);
    let mut id = String::from("native");
    for _ in 0..segs {
        id.push('.');
        id.push(rng.pick(&['a', 'b', 'c']));
        if rng.below(2) == 0 {
            id.push('_');
            id.push(rng.pick(&['0', '1', '2']));
        }
    }
    NativeKey::new(id, u32::try_from(rng.range(1, 4)).expect("small"))
}

/// A random subset of `items`.
pub fn rand_subset<T: Copy>(rng: &mut Lcg, items: &[T]) -> Vec<T> {
    items
        .iter()
        .copied()
        .filter(|_| rng.below(3) == 0)
        .collect()
}

/// A random declaration over (a part of) the layers and kinds.
pub fn rand_decl(rng: &mut Lcg) -> NativeDeclaration {
    let layers = rand_subset(rng, &Layer::ALL[..5]);
    let kinds = rand_subset(rng, &RuleKind::ALL[..5]);
    NativeDeclaration::new(layers, kinds)
}
