// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared test doubles and the brute-force oracle for the declare-attackers spec tests
//! (REQ-TURN-002; CR 506.3, 508.1, 508.1a-d, 508.1f, 508.1h, 508.1j, 508.1k, 508.1m, 302.6,
//! 310.9b, 701.15b-d, 702.3b, 702.20b, 734.1, 802.3, 802.3a). Black-box: written from the
//! #67 FP-065 brief only; nothing here reads the implementation.
//!
//! Each `spec_combat_attack*.rs` file includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): creatures, planeswalkers and battles are
//! plain synthetic ids, every label is `test.*`.
//!
//! Selector conventions of the test host (the brief leaves selectors to the host):
//! - `"attackers"`: `{"ids":[n, ...]}` selects the creatures with those ids; any other shape
//!   selects nothing.
//! - `"attackTarget"`: `{"players":[n, ...], "objects":[n, ...]}` selects those players and
//!   permanents; any other shape selects nothing.
//!
//! The oracle (`o_*`) recomputes S1-S6 of the brief from the test's own [`Rule`] model, never
//! from the implementation.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::casting::{
    LockedCost, ManaActivation, ManaComponent, PayError, PayState, PaymentMethodOffer,
};
use fineprint_core::combat::{AttackCandidate, AttackHost, Declaration};
use fineprint_core::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use fineprint_core::mana::{ManaPool, ManaType, ManaUnit, SpendPurpose};
use fineprint_core::memory::SpellHistory;
use fineprint_core::permanent::AttackTarget;
use fineprint_core::txn::Transactional;
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::expr::PlayerSelectorAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// ids
// ---------------------------------------------------------------------------------------------

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const P3: PlayerId = PlayerId::new(3);
pub const P4: PlayerId = PlayerId::new(4);

pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

pub fn pid(n: u64) -> PlayerId {
    PlayerId::new(n)
}

pub fn eid(n: u64) -> EffectId {
    EffectId::new(n)
}

/// `AttackTarget::Player(n)`.
pub fn tp(n: u64) -> AttackTarget {
    AttackTarget::Player(pid(n))
}

/// `AttackTarget::Permanent(n)`.
pub fn to(n: u64) -> AttackTarget {
    AttackTarget::Permanent(oid(n))
}

/// A declaration from `(creature, target)` pairs.
pub fn decl(pairs: &[(u64, AttackTarget)]) -> Declaration {
    pairs.iter().map(|&(c, t)| (oid(c), t)).collect()
}

/// `PAY_MANA{text}`.
pub fn pay_mana(text: &str) -> CostAST {
    CostAST::PayMana {
        mana: ManaCostDSL::parse(text).expect("a valid synthetic mana cost"),
    }
}

// ---------------------------------------------------------------------------------------------
// The rule model
// ---------------------------------------------------------------------------------------------

/// What one synthetic rule effect does (the brief's RULE PARAM CONVENTIONS).
#[derive(Clone, Debug)]
pub enum Form {
    /// ATTACK_RESTRICTION with no other param: selected creatures can't attack selected targets.
    CantAttack,
    /// ATTACK_RESTRICTION `"maxAttackers": n`.
    MaxAttackers(u64),
    /// ATTACK_RESTRICTION `"notAlone": true`.
    NotAlone,
    /// ATTACK_REQUIREMENT: selected creatures attack [selected targets] if able.
    Require,
    /// ATTACK_COST with these cost items, `"per":"EACH_ATTACKER"`.
    Cost(Vec<CostAST>),
    /// ATTACK_AS_THOUGH `"ignore":"DEFENDER"`.
    IgnoreDefender,
    /// Any kind with raw params and cost (R12 garbage).
    Raw(RuleKind, BTreeMap<String, Value>, Option<Vec<CostAST>>),
}

/// One synthetic rule effect. Application order = order in [`Host::rules`] (the timestamp is
/// the index + 1).
#[derive(Clone, Debug)]
pub struct Rule {
    /// The effect id.
    pub id: u64,
    /// The player whose rules it modifies.
    pub player: PlayerId,
    /// What it does.
    pub form: Form,
    /// The `"attackers"` selector: `None` = absent (every creature).
    pub attackers: Option<Vec<u64>>,
    /// The `"attackTarget"` selector: `None` = absent (every target); `(players, objects)`.
    pub target: Option<(Vec<u64>, Vec<u64>)>,
}

impl Rule {
    pub fn new(id: u64, form: Form) -> Rule {
        Rule {
            id,
            player: P1,
            form,
            attackers: None,
            target: None,
        }
    }

    pub fn attackers(mut self, ids: &[u64]) -> Rule {
        self.attackers = Some(ids.to_vec());
        self
    }

    pub fn target(mut self, players: &[u64], objects: &[u64]) -> Rule {
        self.target = Some((players.to_vec(), objects.to_vec()));
        self
    }

    pub fn for_player(mut self, p: PlayerId) -> Rule {
        self.player = p;
        self
    }

    fn kind(&self) -> RuleKind {
        match &self.form {
            Form::CantAttack | Form::MaxAttackers(_) | Form::NotAlone => {
                RuleKind::AttackRestriction
            }
            Form::Require => RuleKind::AttackRequirement,
            Form::Cost(_) => RuleKind::AttackCost,
            Form::IgnoreDefender => RuleKind::AttackAsThough,
            Form::Raw(k, ..) => *k,
        }
    }

    /// The rule modification with the brief's parameter conventions.
    pub fn modification(&self) -> RuleModification {
        let mut m = RuleModification::new(self.kind());
        if let Some(ids) = &self.attackers {
            m.params
                .insert("attackers".to_owned(), json!({ "ids": ids }));
        }
        if let Some((ps, os)) = &self.target {
            m.params.insert(
                "attackTarget".to_owned(),
                json!({ "players": ps, "objects": os }),
            );
        }
        match &self.form {
            Form::CantAttack | Form::Require => {}
            Form::MaxAttackers(n) => {
                m.params.insert("maxAttackers".to_owned(), json!(n));
            }
            Form::NotAlone => {
                m.params.insert("notAlone".to_owned(), json!(true));
            }
            Form::Cost(items) => {
                m.cost = Some(items.clone());
                m.params.insert("per".to_owned(), json!("EACH_ATTACKER"));
            }
            Form::IgnoreDefender => {
                m.params.insert("ignore".to_owned(), json!("DEFENDER"));
            }
            Form::Raw(_, params, cost) => {
                m.params = params.clone();
                m.cost = cost.clone();
            }
        }
        m
    }

    fn selects_creature(&self, c: u64) -> bool {
        self.attackers.as_ref().is_none_or(|ids| ids.contains(&c))
    }

    fn selects_target(&self, t: AttackTarget) -> bool {
        match &self.target {
            None => true,
            Some((ps, os)) => match t {
                AttackTarget::Player(p) => ps.contains(&p.get()),
                AttackTarget::Permanent(o) => os.contains(&o.get()),
            },
        }
    }
}

/// The post-layer environment of the rule set: a fixed player list.
struct Env(Vec<PlayerId>);

impl PostLayerEnvironment for Env {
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

/// Builds the real [`RuleSet`] from `rules` (pass B, timestamps in list order).
pub fn rule_set(players: &[PlayerId], rules: &[Rule]) -> RuleSet {
    let mut reg = PostLayerEffects::new();
    for (i, r) in rules.iter().enumerate() {
        let effect = RuleEffect {
            source: Some(oid(1000 + r.id)),
            controller: P2,
            timestamp: Timestamp::new(i as u64 + 1),
            origin: EffectOrigin::Static { granted_at: None },
            players: PlayerAffected::Fixed([r.player].into_iter().collect()),
            modification: r.modification(),
        };
        reg.register_rule(eid(r.id), effect)
            .expect("register rule effect");
    }
    build_rule_set(&reg, &Env(players.to_vec()))
}

// ---------------------------------------------------------------------------------------------
// The attack host
// ---------------------------------------------------------------------------------------------

/// A creature of the attacking player (the fields of `AttackCandidate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cand {
    pub id: u64,
    pub tapped: bool,
    pub battle: bool,
    pub haste: bool,
    pub since: bool,
    pub defender: bool,
    pub vigilance: bool,
}

impl Cand {
    /// Untapped, controlled since the turn began, no abilities.
    pub fn ready(id: u64) -> Cand {
        Cand {
            id,
            tapped: false,
            battle: false,
            haste: false,
            since: true,
            defender: false,
            vigilance: false,
        }
    }

    pub fn tapped(mut self) -> Cand {
        self.tapped = true;
        self
    }

    pub fn battle(mut self) -> Cand {
        self.battle = true;
        self
    }

    pub fn sick(mut self) -> Cand {
        self.since = false;
        self
    }

    pub fn haste(mut self) -> Cand {
        self.haste = true;
        self
    }

    pub fn defender(mut self) -> Cand {
        self.defender = true;
        self
    }

    pub fn vigilance(mut self) -> Cand {
        self.vigilance = true;
        self
    }

    pub fn to_candidate(self) -> AttackCandidate {
        AttackCandidate {
            id: oid(self.id),
            tapped: self.tapped,
            is_battle: self.battle,
            has_haste: self.haste,
            controlled_since_turn_began: self.since,
            has_defender: self.defender,
            has_vigilance: self.vigilance,
        }
    }
}

/// The synthetic attack host.
#[derive(Clone, Debug)]
pub struct Host {
    pub attacker: PlayerId,
    pub players: Vec<PlayerId>,
    pub defenders: BTreeSet<PlayerId>,
    pub cands: Vec<Cand>,
    /// `(planeswalker, controller)`.
    pub pws: Vec<(u64, u64)>,
    /// `(battle, protector)`.
    pub battles: Vec<(u64, u64)>,
    /// creature -> goading players.
    pub goads: BTreeMap<u64, BTreeSet<PlayerId>>,
    pub rules: Vec<Rule>,
    pub set: RuleSet,
    /// `candidates()` returns the creatures in reverse order.
    pub reverse: bool,
}

impl Host {
    /// `P1` attacks; `n` players `P1..Pn`; every other player is a defending player.
    pub fn new(n: u64) -> Host {
        let players: Vec<PlayerId> = (1..=n).map(pid).collect();
        let defenders = (2..=n).map(pid).collect();
        let set = rule_set(&players, &[]);
        Host {
            attacker: P1,
            players,
            defenders,
            cands: Vec::new(),
            pws: Vec::new(),
            battles: Vec::new(),
            goads: BTreeMap::new(),
            rules: Vec::new(),
            set,
            reverse: false,
        }
    }

    pub fn cand(mut self, c: Cand) -> Host {
        self.cands.push(c);
        self
    }

    /// Ready creatures with these ids.
    pub fn ready(mut self, ids: &[u64]) -> Host {
        for &i in ids {
            self.cands.push(Cand::ready(i));
        }
        self
    }

    pub fn defenders(mut self, ps: &[u64]) -> Host {
        self.defenders = ps.iter().map(|&p| pid(p)).collect();
        self
    }

    pub fn pw(mut self, id: u64, controller: u64) -> Host {
        self.pws.push((id, controller));
        self
    }

    pub fn battle(mut self, id: u64, protector: u64) -> Host {
        self.battles.push((id, protector));
        self
    }

    pub fn goad(mut self, creature: u64, goaders: &[u64]) -> Host {
        let e = self.goads.entry(creature).or_default();
        for &g in goaders {
            e.insert(pid(g));
        }
        self
    }

    pub fn rule(mut self, r: Rule) -> Host {
        self.rules.push(r);
        self.set = rule_set(&self.players, &self.rules);
        self
    }

    pub fn reversed(mut self) -> Host {
        self.reverse = true;
        self
    }

    fn rule_of(&self, id: EffectId) -> Option<&Rule> {
        self.rules.iter().find(|r| eid(r.id) == id)
    }
}

/// `{"ids":[..]}` contains `n`; any other shape selects nothing.
fn json_ids_contain(v: Option<&Value>, key: &str, n: u64) -> bool {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_u64() == Some(n)))
}

/// The host's reading of `"attackers"`.
pub fn host_attacker_matches(entry: &RuleEntry, creature: ObjectId) -> bool {
    let p = &entry.modification.params;
    match p.get("attackers") {
        None => true,
        some => json_ids_contain(some, "ids", creature.get()),
    }
}

/// The host's reading of `"attackTarget"`.
pub fn host_target_matches(entry: &RuleEntry, target: AttackTarget) -> bool {
    let p = &entry.modification.params;
    match p.get("attackTarget") {
        None => true,
        some => match target {
            AttackTarget::Player(q) => json_ids_contain(some, "players", q.get()),
            AttackTarget::Permanent(o) => json_ids_contain(some, "objects", o.get()),
        },
    }
}

impl AttackHost for Host {
    fn rule_set(&self) -> &RuleSet {
        &self.set
    }

    fn attacking_player(&self) -> PlayerId {
        self.attacker
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        let mut v: Vec<AttackCandidate> = self.cands.iter().map(|c| c.to_candidate()).collect();
        if self.reverse {
            v.reverse();
        }
        v
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        self.defenders.clone()
    }

    fn planeswalkers(&self) -> Vec<(ObjectId, PlayerId)> {
        self.pws.iter().map(|&(o, p)| (oid(o), pid(p))).collect()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        self.battles
            .iter()
            .map(|&(o, p)| (oid(o), pid(p)))
            .collect()
    }

    fn goaded_by(&self, creature: ObjectId) -> BTreeSet<PlayerId> {
        self.goads.get(&creature.get()).cloned().unwrap_or_default()
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        host_attacker_matches(entry, creature)
    }

    fn target_matches(&self, entry: &RuleEntry, _creature: ObjectId, target: AttackTarget) -> bool {
        host_target_matches(entry, target)
    }
}

// ---------------------------------------------------------------------------------------------
// The oracle (S1-S6 recomputed from the Rule model)
// ---------------------------------------------------------------------------------------------

/// A declaration in oracle form: ascending creature ids.
pub type ODecl = Vec<(u64, AttackTarget)>;

pub fn to_decl(d: &ODecl) -> Declaration {
    d.iter().map(|&(c, t)| (oid(c), t)).collect()
}

/// The rules of the attacking player of `form`'s kind, in application order (S3: `applying`).
fn applicable<'a>(
    h: &'a Host,
    pick: impl Fn(&Form) -> bool + 'a,
) -> impl Iterator<Item = &'a Rule> {
    h.rules
        .iter()
        .filter(move |r| r.player == h.attacker && pick(&r.form))
}

/// S2: the legal targets, players ascending then permanents ascending.
pub fn o_targets(h: &Host) -> Vec<AttackTarget> {
    let mut players: Vec<PlayerId> = h
        .defenders
        .iter()
        .copied()
        .filter(|&p| p != h.attacker)
        .collect();
    players.sort();
    let mut perms: Vec<u64> = Vec::new();
    for &(o, c) in &h.pws {
        if h.defenders.contains(&pid(c)) && pid(c) != h.attacker {
            perms.push(o);
        }
    }
    for &(o, p) in &h.battles {
        if h.defenders.contains(&pid(p)) && pid(p) != h.attacker {
            perms.push(o);
        }
    }
    perms.sort_unstable();
    perms.dedup();
    players
        .into_iter()
        .map(AttackTarget::Player)
        .chain(perms.into_iter().map(|o| AttackTarget::Permanent(oid(o))))
        .collect()
}

/// S1 without the target check.
pub fn o_eligible(h: &Host, c: &Cand) -> bool {
    let ignores_defender =
        applicable(h, |f| matches!(f, Form::IgnoreDefender)).any(|r| r.selects_creature(c.id));
    !c.tapped && !c.battle && (c.haste || c.since) && (!c.defender || ignores_defender)
}

/// S1 + S2: the options, ascending creature ids.
pub fn o_options(h: &Host) -> Vec<(u64, Vec<AttackTarget>)> {
    let targets = o_targets(h);
    if targets.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<(u64, Vec<AttackTarget>)> = h
        .cands
        .iter()
        .filter(|c| o_eligible(h, c))
        .map(|c| (c.id, targets.clone()))
        .collect();
    v.sort_by_key(|(id, _)| *id);
    v
}

/// S3: every applicable restriction is obeyed.
pub fn o_restrictions_ok(h: &Host, d: &ODecl) -> bool {
    for r in applicable(h, |f| {
        matches!(f, Form::CantAttack | Form::MaxAttackers(_) | Form::NotAlone)
    }) {
        let ok = match r.form {
            Form::CantAttack => !d
                .iter()
                .any(|&(c, t)| r.selects_creature(c) && r.selects_target(t)),
            Form::MaxAttackers(n) => {
                let count = d
                    .iter()
                    .filter(|&&(c, t)| r.selects_creature(c) && r.selects_target(t))
                    .count() as u64;
                count <= n
            }
            Form::NotAlone => !(d.len() == 1 && r.selects_creature(d[0].0)),
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// S6: whether the pair `(c, t)` needs an attack cost.
pub fn o_cost_gated(h: &Host, c: u64, t: AttackTarget) -> bool {
    applicable(h, |f| matches!(f, Form::Cost(_)))
        .any(|r| r.selects_creature(c) && r.selects_target(t))
}

/// Whether the declaration needs any attack cost.
pub fn o_has_cost(h: &Host, d: &ODecl) -> bool {
    d.iter().any(|&(c, t)| o_cost_gated(h, c, t))
}

/// S4: the requirements obeyed by creature `c` attacking `t`.
pub fn o_obeyed_one(h: &Host, c: u64, t: AttackTarget) -> u64 {
    let mut n = 0;
    for r in applicable(h, |f| matches!(f, Form::Require)) {
        if r.selects_creature(c) && r.selects_target(t) {
            n += 1;
        }
    }
    if let Some(gs) = h.goads.get(&c) {
        for &g in gs {
            n += 1;
            if matches!(t, AttackTarget::Player(p) if p != g) {
                n += 1;
            }
        }
    }
    n
}

/// S4: requirements obeyed by the whole declaration.
pub fn o_obeyed(h: &Host, d: &ODecl) -> u64 {
    d.iter().map(|&(c, t)| o_obeyed_one(h, c, t)).sum()
}

/// S4/S5: requirements obeyed by the attackers whose pair needs no cost.
pub fn o_obeyed_cost_free_part(h: &Host, d: &ODecl) -> u64 {
    d.iter()
        .filter(|&&(c, t)| !o_cost_gated(h, c, t))
        .map(|&(c, t)| o_obeyed_one(h, c, t))
        .sum()
}

/// Every declaration: each eligible creature stays home or attacks one of its legal targets.
pub fn o_declarations(h: &Host) -> Vec<ODecl> {
    let opts = o_options(h);
    let mut out: Vec<ODecl> = vec![Vec::new()];
    for (c, ts) in &opts {
        let mut next = Vec::with_capacity(out.len() * (ts.len() + 1));
        for d in &out {
            next.push(d.clone());
            for &t in ts {
                let mut e = d.clone();
                e.push((*c, t));
                next.push(e);
            }
        }
        out = next;
    }
    out
}

/// The number of declarations [`o_declarations`] would return.
pub fn o_declaration_count(h: &Host) -> u64 {
    o_options(h)
        .iter()
        .map(|(_, ts)| ts.len() as u64 + 1)
        .product()
}

/// S5: the maximum over restriction-respecting, cost-free declarations.
pub fn o_max(h: &Host) -> u64 {
    o_declarations(h)
        .iter()
        .filter(|d| o_restrictions_ok(h, d) && !o_has_cost(h, d))
        .map(|d| o_obeyed(h, d))
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// xorshift (R3: hand-written, fixed seeds)
// ---------------------------------------------------------------------------------------------

/// A deterministic xorshift64* generator.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform-ish in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// True with probability `num/den`.
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }
}

// ---------------------------------------------------------------------------------------------
// The AttackState / PayState double
// ---------------------------------------------------------------------------------------------

/// A synthetic game for `declare_attackers`: the attack host plus a mana pool, scripted mana
/// abilities, tapped creatures, the attack record and a call log. Every field is in the hash.
#[derive(Clone, Debug)]
pub struct Game {
    pub host: Host,
    /// Creatures tapped by `tap_creature`.
    pub tapped: BTreeSet<u64>,
    /// `set_attacking` results.
    pub attacking: BTreeMap<u64, AttackTarget>,
    /// The attacking player's pool.
    pub pool: ManaPool,
    pub empty_pool: ManaPool,
    /// `(source, ability id)` -> colorless units it adds.
    pub abilities: BTreeMap<(u64, String), u64>,
    /// Abilities already activated (each once, a {T} ability).
    pub used: BTreeSet<(u64, String)>,
    /// Every changing host call, in order.
    pub calls: Vec<String>,
    /// The declarations passed to `queue_attack_triggers`.
    pub trigger_batches: Vec<Vec<(u64, AttackTarget)>>,
}

impl Game {
    pub fn new(host: Host) -> Game {
        Game {
            host,
            tapped: BTreeSet::new(),
            attacking: BTreeMap::new(),
            pool: ManaPool::default(),
            empty_pool: ManaPool::default(),
            abilities: BTreeMap::new(),
            used: BTreeSet::new(),
            calls: Vec::new(),
            trigger_batches: Vec::new(),
        }
    }

    /// Adds `n` colorless units from source 900.
    pub fn with_mana(mut self, n: u64) -> Game {
        for _ in 0..n {
            self.pool.add(ManaUnit::new(ManaType::Colorless, oid(900)));
        }
        self
    }

    /// A mana ability of `source` adding `n` colorless units.
    pub fn with_ability(mut self, source: u64, id: &str, n: u64) -> Game {
        self.abilities.insert((source, id.to_owned()), n);
        self
    }

    pub fn pool_len(&self) -> usize {
        self.pool.units().len()
    }

    pub fn count_calls(&self, prefix: &str) -> usize {
        self.calls.iter().filter(|c| c.starts_with(prefix)).count()
    }
}

impl Transactional for Game {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(self.host.attacker)
    }

    fn carry_durable(restored: Game, _before: &Game, _after: &Game) -> Game {
        restored
    }
}

impl AttackHost for Game {
    fn rule_set(&self) -> &RuleSet {
        &self.host.set
    }

    fn attacking_player(&self) -> PlayerId {
        self.host.attacker
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        self.host
            .cands
            .iter()
            .map(|c| {
                let mut c = *c;
                c.tapped = c.tapped || self.tapped.contains(&c.id);
                c.to_candidate()
            })
            .collect()
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        self.host.defending_players()
    }

    fn planeswalkers(&self) -> Vec<(ObjectId, PlayerId)> {
        self.host.planeswalkers()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        self.host.battles()
    }

    fn goaded_by(&self, creature: ObjectId) -> BTreeSet<PlayerId> {
        self.host.goaded_by(creature)
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        host_attacker_matches(entry, creature)
    }

    fn target_matches(&self, entry: &RuleEntry, _creature: ObjectId, target: AttackTarget) -> bool {
        host_target_matches(entry, target)
    }
}

impl PayState for Game {
    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        if player == self.host.attacker {
            &self.pool
        } else {
            &self.empty_pool
        }
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        if player == self.host.attacker {
            &mut self.pool
        } else {
            &mut self.empty_pool
        }
    }

    fn available_mana_abilities(&self, player: PlayerId) -> Vec<(ObjectId, String)> {
        if player != self.host.attacker {
            return Vec::new();
        }
        self.abilities
            .keys()
            .filter(|k| !self.used.contains(*k))
            .map(|(s, id)| (oid(*s), id.clone()))
            .collect()
    }

    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        let key = (source.get(), ability_id.to_owned());
        let Some(&n) = self.abilities.get(&key) else {
            return Err(PayError::Illegal("test: unknown mana ability".to_owned()));
        };
        if player != self.host.attacker || self.used.contains(&key) {
            return Err(PayError::Unpayable);
        }
        self.used.insert(key);
        self.calls.push(format!("activate:{ability_id}"));
        for _ in 0..n {
            self.pool.add(ManaUnit::new(ManaType::Colorless, source));
        }
        Ok(ManaActivation::default())
    }

    fn cost_is_late(&self, _player: PlayerId, _item: &CostAST) -> bool {
        false
    }

    fn pay_cost_item(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        self.calls.push(format!("item:{item:?}"));
        Ok(ManaActivation::default())
    }

    fn pay_life(&mut self, _player: PlayerId, _amount: u64) -> Result<(), PayError> {
        Err(PayError::Unpayable)
    }

    fn payment_methods(
        &self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        Vec::new()
    }

    fn apply_payment_method(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _offer: &PaymentMethodOffer,
        _objects: &[ObjectId],
        _remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        Err(PayError::Illegal("test: no payment methods".to_owned()))
    }

    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, _history: SpellHistory) {
        self.calls.push("record_cast".to_owned());
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {
        self.calls.push("queue_cast_triggers".to_owned());
    }

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        SpendPurpose::new(["test.attack"])
    }
}

impl fineprint_core::combat::AttackState for Game {
    fn tap_creature(&mut self, id: ObjectId) -> Result<(), PayError> {
        if !self.tapped.insert(id.get()) {
            return Err(PayError::Illegal("test: already tapped".to_owned()));
        }
        self.calls.push(format!("tap:{}", id.get()));
        Ok(())
    }

    fn set_attacking(&mut self, id: ObjectId, target: AttackTarget) {
        self.calls.push(format!("set_attacking:{}", id.get()));
        self.attacking.insert(id.get(), target);
    }

    fn queue_attack_triggers(&mut self, declaration: &Declaration) {
        self.calls.push("queue_attack_triggers".to_owned());
        self.trigger_batches
            .push(declaration.iter().map(|(c, t)| (c.get(), *t)).collect());
    }
}

/// A compact description of a host for failure messages.
pub fn describe(h: &Host) -> String {
    let rules: Vec<String> = h
        .rules
        .iter()
        .map(|r| {
            format!(
                "#{} p{} {:?} attackers={:?} target={:?}",
                r.id,
                r.player.get(),
                r.form,
                r.attackers,
                r.target
            )
        })
        .collect();
    format!(
        "defenders={:?} cands={:?} pws={:?} battles={:?} goads={:?} rules={rules:#?}",
        h.defenders.iter().map(|p| p.get()).collect::<Vec<_>>(),
        h.cands,
        h.pws,
        h.battles,
        h.goads
    )
}
