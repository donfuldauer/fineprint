// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the combat and evasion keyword macros (REQ-DSL-014; REQ-TURN-002 and
// REQ-TEST-001 for the seams they drive). Each macro has one behavioural test through a real
// engine seam: the evasion macros through the block solver (`check_block_declaration`) with
// selectors evaluated by the real DSL interpreter, banding through the combat damage step, and
// the triggered macros through trigger detection (`triggers::detect`) with their effects'
// selectors and values evaluated by the interpreter, plus a DSL encode/decode round trip.
// Then the registry, vocabulary, citation, parameter, multiplicity, determinism and
// hostile-input tests. Synthetic objects with plain ids and synthetic keyword instances only
// (R5: no card data).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{
    AbilityAST, Affected, EventBatch, EventKind, EventMatcher, EventSubject, FilterValue, Layer,
    PtValue, RuleKind, RuleModification, StaticAbilityAST, StaticEffect, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::effect::{DurationAST, Instruction, TapAction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
    ValueExpressionAST, Zone,
};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    COMBAT_IDS, EVERGREEN_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry,
    Multiplicity, register_combat, register_evergreen,
};
use crate::choice::{
    ChoiceContext, ChoicePayload, ChoiceSession, ChoiceTarget, Interrupt, PendingChoiceRequest,
};
use crate::combat::{
    Assignment, Attacked, BlockCandidate, BlockDeclaration, BlockHost, BlockIllegal, CombatDamage,
    CombatantFacts, DamageHost, DamageIllegal, DamageOutcome, DamageState, DamageStep,
    begin_damage, check_assignment, check_block_declaration, combat_damage_step,
};
use crate::events::{DamageTarget, History};
use crate::interp::{
    EvalContext, InterpEnv, ObjectView, PlayerStat, Referent, eval_predicate_object, eval_value,
    resolve_players, select_objects,
};
use crate::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use crate::memory::{Memory, MemoryTable};
use crate::objects::Characteristics;
use crate::triggers::{
    EventField, StateView, TriggerEnv, TriggerEvent, TriggerRegistration, WaitingTrigger, detect,
};
use crate::txn::{Transactional, Transactions};

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

// ---------------------------------------------------------------------------------------------
// Expansion helpers
// ---------------------------------------------------------------------------------------------

/// The expansion of `keyword` with `params` on the synthetic card `card` by the evergreen +
/// combat registry; panics on an error (test helper).
fn cx(card: &str, keyword: &str, params: Value) -> Expansion {
    KeywordRegistry::with_combat()
        .expand(&kw(card, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The error of expanding `keyword` with `params`.
fn cerr(keyword: &str, params: Value) -> KeywordError {
    match KeywordRegistry::with_combat().expand(&kw("test.any_1_1", keyword, params.clone())) {
        Ok(_) => panic!("{keyword} {params} should fail"),
        Err(e) => e,
    }
}

/// Two instances of `keyword` with `params` on one synthetic card (ability ids `a0` and `a1`),
/// expanded together.
fn twice(card: &str, keyword: &str, params: Value) -> Expansion {
    let first = kw(card, keyword, params.clone());
    let mut second = kw(card, keyword, params);
    second.base.ability_id = format!("{card}.a1");
    KeywordRegistry::with_combat()
        .expand_all(&[first, second])
        .expect("expand_all")
}

/// `{"ref":"SELF"}` as JSON.
fn self_json() -> Value {
    json!({"ref": "SELF"})
}

/// `{"ref":"SELF"}` as a selector.
fn self_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// The params of a rule as a JSON object.
fn params(r: &RuleModification) -> Value {
    Value::Object(r.params.clone().into_iter().collect())
}

/// The DSL encode/decode round trip of every generated ability (REQ-DSL-014): it encodes, has a
/// canonical form and decodes back equal.
fn round_trip(e: &Expansion) {
    for a in &e.abilities {
        let v = serde_json::to_value(a).expect("encode");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST = serde_json::from_value(v).expect("decode");
        assert_eq!(&back, a);
    }
}

/// The one TRIGGERED ability of `e` (and nothing else, no facts).
fn only_trigger(e: &Expansion) -> TriggeredAbilityAST {
    assert_eq!(e.abilities.len(), 1);
    assert_eq!(e.facts, KeywordFacts::default());
    e.triggered()[0].clone()
}

/// The event matcher of a trigger.
fn matcher(t: &TriggeredAbilityAST) -> &EventMatcher {
    match &t.trigger {
        Trigger::Event(m) => m,
        other => panic!("not an event trigger: {other:?}"),
    }
}

/// The parts of a pump: `CREATE_CONTINUOUS_EFFECT` with one CHAR layer 7c `MODIFY_PT` part and
/// duration `UNTIL_END_OF_TURN` (affected, power, toughness).
fn pump(i: &Instruction) -> (ObjectSelectorAST, PtValue, PtValue) {
    let Instruction::CreateContinuousEffect {
        effects,
        duration: DurationAST::UntilEndOfTurn,
        lock_affected_set: None,
    } = i
    else {
        panic!("not an until-end-of-turn continuous effect: {i:?}");
    };
    let [StaticEffect::Char(c)] = effects.as_slice() else {
        panic!("not one CHAR part: {effects:?}");
    };
    assert_eq!(c.layer, Layer::L7c);
    assert_eq!(c.modification.op, "MODIFY_PT");
    assert!(c.modification.params.is_empty());
    assert_eq!(c.is_cda, None);
    let Affected::Selector(sel) = &c.affected else {
        panic!("not a selector");
    };
    (
        sel.clone(),
        c.modification.power.clone().expect("power"),
        c.modification.toughness.clone().expect("toughness"),
    )
}

// ---------------------------------------------------------------------------------------------
// A synthetic game read by the real interpreter
// ---------------------------------------------------------------------------------------------

/// Synthetic objects; every attacking creature attacks player 2.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Game {
    objects: BTreeMap<ObjectId, ObjectView>,
    defending: BTreeMap<ObjectId, PlayerId>,
    history: History,
}

impl Game {
    fn with(mut self, v: ObjectView) -> Game {
        if v.attacking {
            self.defending.insert(v.id, p(2));
        }
        self.objects.insert(v.id, v);
        self
    }
}

/// Empty characteristics with the card type `card_type`.
fn chars(card_type: &str) -> Characteristics {
    Characteristics {
        names: BTreeSet::new(),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: BTreeSet::new(),
        card_types: BTreeSet::from([card_type.to_owned()]),
        subtypes: BTreeSet::new(),
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: None,
        toughness: None,
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
}

/// A creature controlled by `controller` with power `power`.
fn creature(id: u64, controller: u64, power: i64) -> ObjectView {
    let mut v = ObjectView::new(o(id), Zone::Battlefield, p(controller), chars("Creature"));
    v.controller = Some(p(controller));
    v.power = Some(power);
    v.toughness = Some(power.max(1));
    v
}

/// A land controlled by `controller` with `supertypes` and `subtypes`.
fn land(id: u64, controller: u64, supertypes: &[&str], subtypes: &[&str]) -> ObjectView {
    let mut c = chars("Land");
    c.supertypes = supertypes.iter().map(|s| (*s).to_owned()).collect();
    c.subtypes = subtypes.iter().map(|s| (*s).to_owned()).collect();
    let mut v = ObjectView::new(o(id), Zone::Battlefield, p(controller), c);
    v.controller = Some(p(controller));
    v
}

fn keyword(mut v: ObjectView, k: &str) -> ObjectView {
    v.keywords.insert(k.to_owned());
    v
}

fn colored(mut v: ObjectView, colors: &[ColorBitmask]) -> ObjectView {
    let bits = colors.iter().fold(0u8, |acc, c| acc | c.bits());
    v.characteristics.colors = ColorBitmask::new(bits).expect("five colors");
    v
}

fn artifact(mut v: ObjectView) -> ObjectView {
    v.characteristics.card_types.insert("Artifact".to_owned());
    v
}

fn subtype(mut v: ObjectView, s: &str) -> ObjectView {
    v.characteristics.subtypes.insert(s.to_owned());
    v
}

fn attacking(mut v: ObjectView) -> ObjectView {
    v.attacking = true;
    v
}

fn blocking(mut v: ObjectView) -> ObjectView {
    v.blocking = true;
    v
}

fn tapped(mut v: ObjectView) -> ObjectView {
    v.tapped = true;
    v
}

impl InterpEnv for Game {
    fn players(&self) -> Vec<PlayerId> {
        vec![p(1), p(2)]
    }
    fn active_player(&self) -> Option<PlayerId> {
        Some(p(1))
    }
    fn turn_number(&self) -> u64 {
        1
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.objects
            .values()
            .filter(|v| v.zone == zone)
            .map(|v| v.id)
            .collect()
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.objects.get(&id).cloned()
    }
    fn lki(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }
    fn player_stat(&self, _player: PlayerId, _stat: &PlayerStat) -> Option<i64> {
        Some(0)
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
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.defending.get(&attacker).copied()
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

/// The evaluation context of an ability of `source` controlled by `controller`.
fn ctx(source: Option<ObjectId>, controller: PlayerId) -> EvalContext {
    let mut c = EvalContext::new(controller);
    c.source = source;
    c
}

/// The objects `sel` selects in `game` in context `c` (ascending).
fn selected(game: &Game, c: &EvalContext, sel: &ObjectSelectorAST) -> Vec<ObjectId> {
    let mut v = select_objects(game, c, sel).expect("select").items;
    v.sort_unstable();
    v
}

/// The value of a power or toughness in context `c`.
fn pt(game: &Game, c: &EvalContext, v: &PtValue) -> i64 {
    match v {
        PtValue::Int(i) => *i,
        PtValue::Expr(e) => eval_value(game, c, e).expect("value"),
    }
}

fn objs(ids: &[u64]) -> Vec<ObjectId> {
    ids.iter().map(|&n| o(n)).collect()
}

// ---------------------------------------------------------------------------------------------
// The block seam over the synthetic game
// ---------------------------------------------------------------------------------------------

/// Two players; every player selector matches (the instantiation step's job).
struct Seats;

impl PostLayerEnvironment for Seats {
    fn players(&self) -> Vec<PlayerId> {
        vec![p(1), p(2)]
    }

    fn matches_player(
        &self,
        _selector: &PlayerSelectorAST,
        _controller: PlayerId,
        _source: Option<ObjectId>,
        _candidate: PlayerId,
    ) -> bool {
        true
    }
}

/// The rule set of the RULE nodes of `keyed` (source object, controller, expansion), applying
/// to both players, timestamps in order.
fn rule_set(keyed: &[(u64, u64, Expansion)]) -> RuleSet {
    let mut reg = PostLayerEffects::new();
    let mut n = 0u64;
    for (source, controller, e) in keyed {
        for r in e.rules() {
            n += 1;
            reg.register_rule(
                EffectId::new(n),
                RuleEffect {
                    source: Some(o(*source)),
                    controller: p(*controller),
                    timestamp: Timestamp::new(n),
                    origin: EffectOrigin::Static { granted_at: None },
                    players: PlayerAffected::Fixed([p(1), p(2)].into_iter().collect()),
                    modification: r.clone(),
                },
            )
            .expect("register");
        }
    }
    build_rule_set(&reg, &Seats)
}

/// Player 2 declares blockers among its creatures; the selectors of the entries are evaluated
/// by the interpreter in the context of the entry's source (for an EVASION `blockedOnlyBy`, the
/// attacker), with `targets` as the bound targets.
struct Blocks {
    game: Game,
    rules: RuleSet,
    targets: Vec<Option<Referent>>,
}

impl Blocks {
    fn selects(&self, entry: &RuleEntry, key: &str, obj: ObjectId) -> bool {
        let Some(v) = entry.modification.params.get(key) else {
            return false;
        };
        let Ok(sel) = serde_json::from_value::<ObjectSelectorAST>(v.clone()) else {
            return false;
        };
        let mut c = ctx(entry.source, entry.controller);
        c.targets.clone_from(&self.targets);
        select_objects(&self.game, &c, &sel).is_ok_and(|r| r.items.contains(&obj))
    }
}

impl BlockHost for Blocks {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn defending_player(&self) -> PlayerId {
        p(2)
    }

    fn candidates(&self) -> Vec<BlockCandidate> {
        self.game
            .objects
            .values()
            .filter(|v| {
                v.controller == Some(p(2)) && v.characteristics.card_types.contains("Creature")
            })
            .map(|v| BlockCandidate {
                id: v.id,
                tapped: v.tapped,
                is_battle: false,
            })
            .collect()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.game.defending.keys().copied().collect()
    }

    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.selects(entry, "blockers", blocker)
    }

    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.selects(entry, "attackers", attacker)
    }

    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, _attacker: ObjectId) -> bool {
        self.selects(entry, "blockedOnlyBy", blocker)
    }
}

fn host(game: Game, keyed: &[(u64, u64, Expansion)]) -> Blocks {
    Blocks {
        game,
        rules: rule_set(keyed),
        targets: Vec::new(),
    }
}

/// The verdict of a declaration of `(blocker, attacker)` pairs.
fn blocks(h: &Blocks, pairs: &[(u64, u64)]) -> Result<u64, BlockIllegal> {
    let mut d = BlockDeclaration::new();
    for &(b, a) in pairs {
        d.entry(o(b)).or_default().insert(o(a));
    }
    check_block_declaration(h, &d)
}

fn legal(h: &Blocks, pairs: &[(u64, u64)]) -> bool {
    blocks(h, pairs).is_ok()
}

fn disobeyed(h: &Blocks, pairs: &[(u64, u64)]) -> bool {
    matches!(blocks(h, pairs), Err(BlockIllegal::RestrictionDisobeyed(_)))
}

// ---------------------------------------------------------------------------------------------
// The trigger seam over the synthetic game
// ---------------------------------------------------------------------------------------------

/// Trigger detection over the game: subjects and `filters` predicates are evaluated by the
/// interpreter in the context of the registration's source.
struct Triggers {
    game: Game,
    regs: Vec<TriggerRegistration>,
}

impl TriggerEnv for Triggers {
    fn registrations(&self, _view: StateView) -> Vec<TriggerRegistration> {
        self.regs.clone()
    }

    fn object_matches(
        &self,
        _view: StateView,
        reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool {
        select_objects(&self.game, &ctx(Some(reg.source), reg.controller), selector)
            .is_ok_and(|r| r.items.contains(&object))
    }

    fn player_matches(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _player: PlayerId,
        _group: &PlayerGroup,
    ) -> bool {
        false
    }

    fn predicate_holds(
        &self,
        _view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        let Some(EventField::Object(x)) = field else {
            return false;
        };
        self.game.object(*x).is_some_and(|v| {
            eval_predicate_object(&self.game, &ctx(Some(reg.source), reg.controller), pred, &v)
                .unwrap_or(false)
        })
    }

    fn condition_holds(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        _bindings: &BTreeMap<String, EventField>,
    ) -> bool {
        true
    }

    fn is_visible_to_all(&self, _object: ObjectId) -> bool {
        true
    }
}

/// The registrations of the TRIGGERED abilities of `e` on `source` controlled by `controller`.
fn regs(source: u64, controller: u64, e: &Expansion) -> Vec<TriggerRegistration> {
    e.triggered()
        .into_iter()
        .map(|t| TriggerRegistration {
            source: o(source),
            controller: p(controller),
            ability: t.clone(),
        })
        .collect()
}

/// The triggers `events` (one batch) fire.
fn fire(
    game: &Game,
    regs: Vec<TriggerRegistration>,
    events: &[TriggerEvent],
) -> Vec<WaitingTrigger> {
    let env = Triggers {
        game: game.clone(),
        regs,
    };
    detect(&env, &mut MemoryTable::new(), 1, events)
}

/// An event of `kind` whose subject is object `subject`.
fn ev(kind: EventKind, subject: u64) -> TriggerEvent {
    TriggerEvent::new(vec![kind]).with_object(Some(o(subject)), Some(o(subject)))
}

/// "`attacker` becomes blocked by `blocker`" (CR 509.3d; the field the macros read is "by").
fn blocked_by(attacker: u64, blocker: u64) -> TriggerEvent {
    ev(EventKind::BecomesBlocked, attacker).with_field("by", EventField::Object(o(blocker)))
}

/// The evaluation context of a waiting trigger with its actual event bindings.
fn trigger_ctx(w: &WaitingTrigger, controller: u64) -> EvalContext {
    let mut c = ctx(Some(w.source), p(controller));
    for (var, f) in &w.bindings {
        let refs = match f {
            EventField::Object(x) => vec![Referent::Object(*x)],
            EventField::Objects(xs) => xs.iter().copied().map(Referent::Object).collect(),
            EventField::Player(x) => vec![Referent::Player(*x)],
            EventField::Players(xs) => xs.iter().copied().map(Referent::Player).collect(),
            EventField::Value(_) => continue,
        };
        c.bindings.insert(var.clone(), refs);
    }
    c
}

// =============================================================================================
// Behavioural tests: evasion through the block solver
// =============================================================================================

/// REQ-DSL-014, REQ-TURN-002; CR 702.28b, 702.28c, 509.1b: shadow works both ways through the
/// block solver: a shadow attacker can be blocked only by shadow creatures (EVASION), and a
/// shadow creature can't block an attacker without shadow (BLOCK_RESTRICTION pair).
#[test]
fn req_dsl_014_shadow_both_directions_through_block_solver() {
    let e = cx("test.shade_2_2", "SHADOW", Value::Null);
    round_trip(&e);
    let rules = e.rules();
    assert_eq!(e.abilities.len(), 1);
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].kind, RuleKind::Evasion);
    assert_eq!(
        params(rules[0]),
        json!({"attackers": self_json(), "blockedOnlyBy": {"pred": "HAS_KEYWORD", "keyword": "SHADOW"}})
    );
    assert_eq!(rules[1].kind, RuleKind::BlockRestriction);
    assert_eq!(
        params(rules[1]),
        json!({
            "attackers": {"op": "NOT", "condition": {"pred": "HAS_KEYWORD", "keyword": "SHADOW"}},
            "blockers": {"pred": "HAS_KEYWORD", "keyword": "SHADOW"}
        })
    );
    // Attackers 11 (shadow) and 12 (plain); blockers 1 (plain) and 2 (shadow).
    let game = Game::default()
        .with(keyword(attacking(creature(11, 1, 2)), "SHADOW"))
        .with(attacking(creature(12, 1, 2)))
        .with(creature(1, 2, 2))
        .with(keyword(creature(2, 2, 2), "SHADOW"));
    let h = host(game, &[(11, 1, e.clone()), (2, 2, e.clone())]);
    assert!(disobeyed(&h, &[(1, 11)]));
    assert!(legal(&h, &[(2, 11)]));
    assert!(disobeyed(&h, &[(2, 12)]));
    assert!(legal(&h, &[(1, 12)]));
    // The second direction comes from the blocker's own shadow alone.
    let game = Game::default()
        .with(attacking(creature(12, 1, 2)))
        .with(keyword(creature(2, 2, 2), "SHADOW"));
    let h = host(game, &[(2, 2, e)]);
    assert!(disobeyed(&h, &[(2, 12)]));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.31b, 509.1b: through the block solver, a horsemanship
/// attacker can be blocked only by horsemanship creatures; a horsemanship creature can block an
/// attacker without it.
#[test]
fn req_dsl_014_horsemanship_one_direction_through_block_solver() {
    let e = cx("test.rider_2_2", "HORSEMANSHIP", Value::Null);
    round_trip(&e);
    assert_eq!(e.rules().len(), 1);
    assert_eq!(e.rules()[0].kind, RuleKind::Evasion);
    assert_eq!(
        params(e.rules()[0]),
        json!({"attackers": self_json(), "blockedOnlyBy": {"pred": "HAS_KEYWORD", "keyword": "HORSEMANSHIP"}})
    );
    let game = Game::default()
        .with(keyword(attacking(creature(11, 1, 2)), "HORSEMANSHIP"))
        .with(attacking(creature(12, 1, 2)))
        .with(creature(1, 2, 2))
        .with(keyword(creature(2, 2, 2), "HORSEMANSHIP"));
    let h = host(game, &[(11, 1, e.clone()), (2, 2, e)]);
    assert!(disobeyed(&h, &[(1, 11)]));
    assert!(legal(&h, &[(2, 11)]));
    assert!(legal(&h, &[(2, 12)]));
    assert!(legal(&h, &[(1, 12)]));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.36b, 702.36c, 509.1b: through the block solver, a fear
/// attacker can be blocked only by artifact creatures and/or black creatures.
#[test]
fn req_dsl_014_fear_through_block_solver() {
    let e = cx("test.dread_2_2", "FEAR", Value::Null);
    round_trip(&e);
    assert_eq!(
        params(e.rules()[0]),
        json!({
            "attackers": self_json(),
            "blockedOnlyBy": {"op": "OR", "conditions": [
                {"op": "AND", "conditions": [{"pred": "IS_CREATURE"}, {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}]},
                {"op": "AND", "conditions": [{"pred": "IS_CREATURE"}, {"pred": "HAS_COLOR", "value": {"name": "black"}}]}
            ]}
        })
    );
    let game = Game::default()
        .with(colored(
            keyword(attacking(creature(11, 1, 2)), "FEAR"),
            &[ColorBitmask::BLACK],
        ))
        .with(colored(creature(1, 2, 2), &[ColorBitmask::GREEN]))
        .with(colored(
            creature(2, 2, 2),
            &[ColorBitmask::BLACK, ColorBitmask::GREEN],
        ))
        .with(artifact(creature(3, 2, 2)))
        .with(colored(artifact(creature(4, 2, 2)), &[ColorBitmask::GREEN]));
    // Two instances are redundant: one entry, same verdicts (CR 702.36c).
    let both = KeywordRegistry::with_combat()
        .expand_all(&[
            kw("test.dread_2_2", "FEAR", Value::Null),
            kw("test.dread_2_2", "FEAR", Value::Null),
        ])
        .expect("expand_all");
    assert_eq!(both, e);
    let h = host(game, &[(11, 1, e)]);
    assert!(disobeyed(&h, &[(1, 11)]));
    assert!(legal(&h, &[(2, 11)]));
    assert!(legal(&h, &[(3, 11)]));
    assert!(legal(&h, &[(4, 11)]));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.13b, 509.1b: through the block solver, an intimidate
/// attacker can be blocked only by artifact creatures and/or creatures that share a color with
/// it; a colorless one only by artifact creatures.
#[test]
fn req_dsl_014_intimidate_through_block_solver() {
    let e = cx("test.menacer_2_2", "INTIMIDATE", Value::Null);
    round_trip(&e);
    let only_by = &e.rules()[0].params["blockedOnlyBy"];
    assert_eq!(only_by["op"], "OR");
    assert_eq!(only_by["conditions"].as_array().map(Vec::len), Some(6));
    assert_eq!(
        only_by["conditions"][3],
        json!({"op": "AND", "conditions": [
            {"pred": "IS_CREATURE"},
            {"pred": "HAS_COLOR", "value": {"name": "black"}},
            {"pred": "COMPARE", "cmp": "GE",
             "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                 {"pred": "SAME_AS", "ref": "SELF"},
                 {"pred": "HAS_COLOR", "value": {"name": "black"}}]}},
             "rhs": {"LITERAL": 1}}
        ]})
    );
    // Attackers: 11 red, 12 colorless, 13 red and green. Blockers: 1 red, 2 green, 3 colorless
    // artifact creature, 4 blue.
    let game = Game::default()
        .with(colored(
            keyword(attacking(creature(11, 1, 2)), "INTIMIDATE"),
            &[ColorBitmask::RED],
        ))
        .with(keyword(attacking(creature(12, 1, 2)), "INTIMIDATE"))
        .with(colored(
            keyword(attacking(creature(13, 1, 2)), "INTIMIDATE"),
            &[ColorBitmask::RED, ColorBitmask::GREEN],
        ))
        .with(colored(creature(1, 2, 2), &[ColorBitmask::RED]))
        .with(colored(creature(2, 2, 2), &[ColorBitmask::GREEN]))
        .with(artifact(creature(3, 2, 2)))
        .with(colored(creature(4, 2, 2), &[ColorBitmask::BLUE]));
    let h = host(game, &[(11, 1, e.clone()), (12, 1, e.clone()), (13, 1, e)]);
    assert!(legal(&h, &[(1, 11)]));
    assert!(disobeyed(&h, &[(2, 11)]));
    assert!(legal(&h, &[(3, 11)]));
    assert!(disobeyed(&h, &[(4, 11)]));
    assert!(disobeyed(&h, &[(1, 12)]));
    assert!(disobeyed(&h, &[(2, 12)]));
    assert!(legal(&h, &[(3, 12)]));
    assert!(legal(&h, &[(2, 13)]));
    assert!(legal(&h, &[(1, 13)]));
    assert!(disobeyed(&h, &[(4, 13)]));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.118b, 509.1b: through the block solver, a skulk attacker
/// can't be blocked by creatures with greater power (equal or less is fine), read at
/// declaration.
#[test]
fn req_dsl_014_skulk_through_block_solver() {
    let e = cx("test.sneak_2_2", "SKULK", Value::Null);
    round_trip(&e);
    assert_eq!(
        params(e.rules()[0]),
        json!({"attackers": self_json(), "blockedOnlyBy": {"pred": "POWER", "cmp": "LE", "value": {"ATTR": {"ref": "SELF", "attr": "POWER"}}}})
    );
    let game = Game::default()
        .with(keyword(attacking(creature(11, 1, 2)), "SKULK"))
        .with(creature(1, 2, 3))
        .with(creature(2, 2, 2))
        .with(creature(3, 2, 1));
    let mut h = host(game, &[(11, 1, e)]);
    assert!(disobeyed(&h, &[(1, 11)]));
    assert!(legal(&h, &[(2, 11)]));
    assert!(legal(&h, &[(3, 11)]));
    // The attacker's current power is read: at power 3 the 3-power blocker may block.
    if let Some(v) = h.game.objects.get_mut(&o(11)) {
        v.power = Some(3);
    }
    assert!(legal(&h, &[(1, 11)]));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.14a, 702.14c, 702.14d, 702.14e, 509.1b: through the block
/// solver, a landwalk attacker can't be blocked while the defending player controls a land with
/// every specified type (snow swampwalk: one land that is both); islandwalk ignores the
/// attacking player's lands; "nonbasic" is a land without the Basic supertype; a blocker with
/// the same landwalk still can't block (no cancelling).
#[test]
fn req_dsl_014_landwalk_through_block_solver() {
    let snow_swamp = json!({"types": [
        {"kind": "SUPERTYPE", "value": "Snow"},
        {"kind": "SUBTYPE", "value": "Swamp"}
    ]});
    let e_snow = cx("test.walker_2_2", "LANDWALK", snow_swamp);
    round_trip(&e_snow);
    assert_eq!(e_snow.rules()[0].kind, RuleKind::Evasion);
    assert_eq!(
        params(e_snow.rules()[0]),
        json!({
            "attackers": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                {"pred": "SAME_AS", "ref": "SELF"},
                {"pred": "CONTROLS",
                 "selector": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                     {"pred": "IS_LAND"},
                     {"pred": "HAS_SUPERTYPE", "value": {"name": "Snow"}},
                     {"pred": "HAS_SUBTYPE", "value": {"name": "Swamp"}}]},
                 "player": {"ref": "DEFENDING_PLAYER"}}]},
            "blockedOnlyBy": {"op": "AND", "conditions": [
                {"pred": "IS_CREATURE"}, {"op": "NOT", "condition": {"pred": "IS_CREATURE"}}]}
        })
    );
    let e_island = cx("test.walker_2_2", "LANDWALK", json!({"types": ["Island"]}));
    let e_nonbasic = cx(
        "test.walker_2_2",
        "LANDWALK",
        json!({"types": [{"kind": "SUPERTYPE", "value": "Basic", "not": true}]}),
    );
    assert_eq!(
        e_nonbasic.rules()[0].params["attackers"]["conditions"][1]["selector"]["conditions"][1],
        json!({"op": "NOT", "condition": {"pred": "HAS_SUPERTYPE", "value": {"name": "Basic"}}})
    );
    let creatures = Game::default()
        .with(keyword(attacking(creature(11, 1, 2)), "LANDWALK"))
        .with(keyword(attacking(creature(12, 1, 2)), "LANDWALK"))
        .with(keyword(attacking(creature(13, 1, 2)), "LANDWALK"))
        .with(creature(1, 2, 2))
        .with(keyword(creature(2, 2, 2), "LANDWALK"));
    let keyed = [
        (11, 1, e_snow.clone()),
        (12, 1, e_island),
        (13, 1, e_nonbasic),
        // The blocker's own snow swampwalk changes nothing (CR 702.14d).
        (2, 2, e_snow),
    ];
    // Board A: the defender controls a basic non-snow Swamp; the attacker controls an Island.
    let a = creatures
        .clone()
        .with(land(31, 2, &["Basic"], &["Swamp"]))
        .with(land(32, 1, &["Basic"], &["Island"]));
    let h = host(a, &keyed);
    assert!(legal(&h, &[(1, 11)]));
    assert!(legal(&h, &[(2, 11)]));
    assert!(legal(&h, &[(1, 12)]));
    assert!(legal(&h, &[(1, 13)]));
    // Board B: the defender controls a snow basic Swamp, a basic Island and a nonbasic land.
    let b = creatures
        .with(land(31, 2, &["Basic", "Snow"], &["Swamp"]))
        .with(land(33, 2, &["Basic"], &["Island"]))
        .with(land(34, 2, &[], &[]));
    let h = host(b, &keyed);
    assert!(disobeyed(&h, &[(1, 11)]));
    assert!(disobeyed(&h, &[(2, 11)]));
    assert!(disobeyed(&h, &[(1, 12)]));
    assert!(disobeyed(&h, &[(1, 13)]));
    assert!(legal(&h, &[]));
}

// =============================================================================================
// Behavioural test: banding through the combat damage step
// =============================================================================================

/// A combat damage host whose banding facts are derived from the creatures' DAMAGE_ASSIGNMENT
/// nodes (the host's job, #69 D12): `BANDING`, or `BANDS_WITH_OTHER` with the quality, which
/// the interpreter evaluates. Player 1 is active, player 2 defends.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Band {
    game: Game,
    facts: BTreeMap<ObjectId, CombatantFacts>,
    /// blocker -> the attackers it blocks.
    blocks: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// The DAMAGE_ASSIGNMENT nodes of each creature: (assignment, quality text).
    assignments: BTreeMap<ObjectId, Vec<(String, Option<String>)>>,
    dealt: Vec<Vec<CombatDamage>>,
}

impl Band {
    fn new() -> Band {
        Band {
            game: Game::default(),
            facts: BTreeMap::new(),
            blocks: BTreeMap::new(),
            assignments: BTreeMap::new(),
            dealt: Vec::new(),
        }
    }

    /// Creature `v` with `toughness`, its keyword expansions and the attackers it blocks
    /// (empty for an attacker).
    fn add(mut self, v: ObjectView, toughness: i64, e: &[Expansion], blocking: &[u64]) -> Band {
        let id = v.id;
        let mut facts = KeywordFacts::default();
        let mut assignments = Vec::new();
        for x in e {
            facts.merge(&x.facts);
            for r in x.rules() {
                if r.kind == RuleKind::DamageAssignment {
                    assignments.push((
                        r.params["assignment"].as_str().unwrap_or("").to_owned(),
                        r.params
                            .get("quality")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    ));
                }
            }
        }
        self.facts.insert(
            id,
            CombatantFacts {
                controller: v.controller.unwrap_or(v.owner),
                power: v.power.unwrap_or(0),
                toughness,
                marked_damage: 0,
                first_strike: facts.first_strike,
                double_strike: facts.double_strike,
                deathtouch: facts.deathtouch,
                trample: facts.trample,
            },
        );
        self.assignments.insert(id, assignments);
        if !blocking.is_empty() {
            self.blocks
                .insert(id, blocking.iter().map(|&a| o(a)).collect());
        }
        self.game = self.game.with(v);
        self
    }

    /// Whether `c` has the quality `q` (canonical selector text).
    fn has_quality(&self, q: &str, c: ObjectId) -> bool {
        serde_json::from_str::<ObjectSelectorAST>(q).is_ok_and(|sel| {
            select_objects(&self.game, &ctx(None, p(1)), &sel).is_ok_and(|r| r.items.contains(&c))
        })
    }

    /// CR 702.22j-k: `c` has banding, or "bands with other [q]" while it and another creature
    /// of `group` have the quality.
    fn bands(&self, c: ObjectId, group: &BTreeSet<ObjectId>) -> bool {
        self.assignments.get(&c).is_some_and(|list| {
            list.iter().any(|(kind, q)| match (kind.as_str(), q) {
                ("BANDING", _) => true,
                ("BANDS_WITH_OTHER", Some(q)) => {
                    self.has_quality(q, c)
                        && group.iter().any(|&d| d != c && self.has_quality(q, d))
                }
                _ => false,
            })
        })
    }
}

impl DamageHost for Band {
    fn active_player(&self) -> PlayerId {
        p(1)
    }

    fn defending_players(&self) -> Vec<PlayerId> {
        vec![p(2)]
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.game.defending.keys().copied().collect()
    }

    fn blockers(&self) -> Vec<ObjectId> {
        self.blocks.keys().copied().collect()
    }

    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
        self.facts.get(&creature).copied()
    }

    fn attacked(&self, attacker: ObjectId) -> Attacked {
        if self.game.defending.contains_key(&attacker) {
            Attacked::Player(p(2))
        } else {
            Attacked::Nothing
        }
    }

    fn is_blocked(&self, attacker: ObjectId) -> bool {
        self.blocks.values().any(|v| v.contains(&attacker))
    }

    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .iter()
            .filter(|(_, v)| v.contains(&attacker))
            .map(|(b, _)| *b)
            .collect()
    }

    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .get(&blocker)
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default()
    }

    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
        let group = self.blockers_of(attacker);
        group
            .iter()
            .find(|&&b| self.bands(b, &group))
            .and_then(|b| self.facts.get(b))
            .map(|f| f.controller)
    }

    fn blocks_banding(&self, blocker: ObjectId) -> bool {
        let group = self.blocking(blocker);
        group.iter().any(|&a| self.bands(a, &group))
    }
}

impl Transactional for Band {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(p(1))
    }

    fn carry_durable(restored: Band, _before: &Band, _after: &Band) -> Band {
        restored
    }
}

impl DamageState for Band {
    fn deal_combat_damage(&mut self, damage: &[CombatDamage]) {
        self.dealt.push(damage.to_vec());
    }
}

type Procedure = Box<dyn Fn(&mut Band, &mut ChoiceContext<'_>) -> Result<DamageOutcome, Interrupt>>;

/// The first request of the combat damage step of `h`.
fn first_request(h: &Band) -> PendingChoiceRequest {
    let start = begin_damage(h);
    let procedure: Procedure = Box::new(move |s: &mut Band, c: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = combat_damage_step(&mut txn, c, &start, DamageStep::Only)?;
        *s = txn.into_state().expect("no open transaction");
        Ok(out)
    });
    ChoiceSession::replay(h.clone(), procedure, &[])
        .expect("session")
        .pending()
        .expect("a pending request")
        .clone()
}

/// The recipients of a division request.
fn recipients(req: &PendingChoiceRequest) -> Vec<(ChoiceTarget, u64)> {
    match &req.payload {
        ChoicePayload::DivideValue { recipients, .. } => recipients.clone(),
        other => panic!("not a division: {other:?}"),
    }
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.22a, 702.22b, 702.22j, 702.22k, 702.22m, 510.1c, 510.1d:
/// banding's DAMAGE_ASSIGNMENT node changes who divides combat damage, through the combat
/// damage step: an attacker blocked by a banding creature is divided by the defending player
/// among its blockers only (no lethal floor from the macro, decision D-A), a blocker blocking a
/// banding attacker by the active player, and "bands with other [quality]" needs another
/// creature with the quality. Without the node the controller chooses.
#[test]
fn req_dsl_014_banding_chooser_through_damage_step() {
    let banding = cx("test.bander_0_2", "BANDING", Value::Null);
    round_trip(&banding);
    assert_eq!(banding.abilities.len(), 1);
    assert_eq!(banding.facts, KeywordFacts::default());
    assert_eq!(banding.rules()[0].kind, RuleKind::DamageAssignment);
    assert_eq!(
        params(banding.rules()[0]),
        json!({"objects": self_json(), "assignment": "BANDING"})
    );
    let trample = cx("test.stomper_6_6", "TRAMPLE", Value::Null);
    // Attacker 1 (6/6 trample) blocked by 11 and 12 (0/2 each); 11 may have banding.
    let board = |e11: &[Expansion]| {
        Band::new()
            .add(
                attacking(creature(1, 1, 6)),
                6,
                std::slice::from_ref(&trample),
                &[],
            )
            .add(creature(11, 2, 0), 2, e11, &[1])
            .add(creature(12, 2, 0), 2, &[], &[1])
    };
    let with = board(std::slice::from_ref(&banding));
    let without = board(&[]);
    let req = first_request(&with);
    assert_eq!(req.chooser, p(2));
    assert_eq!(req.reason.cr, "CR 702.22j");
    assert_eq!(
        recipients(&req),
        vec![
            (ChoiceTarget::Object(o(11)), 0),
            (ChoiceTarget::Object(o(12)), 0)
        ]
    );
    assert_eq!(first_request(&without).chooser, p(1));
    let mut over = Assignment::new();
    over.insert(
        o(1),
        vec![
            (DamageTarget::Object(o(11)), 2),
            (DamageTarget::Object(o(12)), 2),
            (DamageTarget::Player(p(2)), 2),
        ],
    );
    assert_eq!(
        check_assignment(&with, &over),
        Err(DamageIllegal::BadRecipientOrTotal(o(1)))
    );
    assert_eq!(check_assignment(&without, &over), Ok(()));
    let mut lopsided = Assignment::new();
    lopsided.insert(o(1), vec![(DamageTarget::Object(o(12)), 6)]);
    assert_eq!(check_assignment(&with, &lopsided), Ok(()));
    // CR 702.22k: blocker 13 blocks banding attacker 2 and attacker 3: the active player divides.
    let blocker_board = |e2: &[Expansion]| {
        Band::new()
            .add(attacking(creature(2, 1, 1)), 1, e2, &[])
            .add(attacking(creature(3, 1, 1)), 1, &[], &[])
            .add(creature(13, 2, 2), 2, &[], &[2, 3])
    };
    let req = first_request(&blocker_board(std::slice::from_ref(&banding)));
    assert_eq!(req.reason.source, Some(o(13)));
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.reason.cr, "CR 702.22k");
    assert_eq!(first_request(&blocker_board(&[])).chooser, p(2));
    // CR 702.22b, 702.22j: bands with other [quality] needs another blocker with the quality.
    let quality = json!({"pred": "HAS_SUBTYPE", "value": {"name": "Testfolk"}});
    let bwo = cx(
        "test.kin_bander_0_2",
        "BANDING",
        json!({"bandsWithOther": quality}),
    );
    round_trip(&bwo);
    assert_eq!(
        params(bwo.rules()[0]),
        json!({
            "objects": self_json(),
            "assignment": "BANDS_WITH_OTHER",
            "quality": "{\"pred\":\"HAS_SUBTYPE\",\"value\":{\"name\":\"Testfolk\"}}"
        })
    );
    let kin_board = |other_has_quality: bool| {
        let other = creature(15, 2, 0);
        let other = if other_has_quality {
            subtype(other, "Testfolk")
        } else {
            other
        };
        Band::new()
            .add(attacking(creature(4, 1, 3)), 3, &[], &[])
            .add(
                subtype(creature(14, 2, 0), "Testfolk"),
                2,
                std::slice::from_ref(&bwo),
                &[4],
            )
            .add(other, 2, &[], &[4])
    };
    assert_eq!(first_request(&kin_board(true)).chooser, p(2));
    assert_eq!(first_request(&kin_board(false)).chooser, p(1));
}

// =============================================================================================
// Behavioural tests: triggers through trigger detection
// =============================================================================================

/// REQ-DSL-014, REQ-TURN-002; CR 702.23a, 702.23b, 702.23c, 509.3c: rampage triggers once when
/// its creature becomes blocked, however many creatures block it (ONE_OR_MORE batch), and its
/// bonus, +N/+N until end of turn for each creature blocking it beyond the first, is read once
/// on resolution; instances trigger separately.
#[test]
fn req_dsl_014_rampage_through_trigger_detection() {
    let e = cx("test.stampeder_3_3", "RAMPAGE", json!({"n": 2}));
    round_trip(&e);
    let t = only_trigger(&e);
    assert_eq!(t.base.ability_id, "test.stampeder_3_3.a0.k0");
    let m = matcher(&t);
    assert_eq!(m.kind, EventKind::BecomesBlocked);
    assert_eq!(m.subject, Some(EventSubject::Object(self_sel())));
    assert_eq!(m.batch, Some(EventBatch::OneOrMore));
    assert_eq!(m.filters, None);
    assert_eq!(
        m.bind,
        Some(BTreeMap::from([(
            "by".to_owned(),
            "$rampageBlockers".to_owned()
        )]))
    );
    assert_eq!((t.intervening_if.clone(), t.targets.clone()), (None, None));
    assert_eq!(t.effect.len(), 1);
    let (affected, power, toughness) = pump(&t.effect[0]);
    assert_eq!(affected, self_sel());
    assert_eq!(power, toughness);
    // Attacker 11 (rampage) blocked by 1, 2 and 3; attacker 12 blocked by 4.
    let game = Game::default()
        .with(attacking(creature(11, 1, 3)))
        .with(attacking(creature(12, 1, 3)))
        .with(blocking(creature(1, 2, 1)))
        .with(blocking(creature(2, 2, 1)))
        .with(blocking(creature(3, 2, 1)))
        .with(blocking(creature(4, 2, 1)));
    let events = [
        blocked_by(11, 1),
        blocked_by(11, 2),
        blocked_by(11, 3),
        blocked_by(12, 4),
    ];
    let fired = fire(&game, regs(11, 1, &e), &events);
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].event_indices, vec![0, 1, 2]);
    assert_eq!(
        fired[0].bindings.get("$rampageBlockers"),
        Some(&EventField::Objects(vec![o(1), o(2), o(3)]))
    );
    let c = trigger_ctx(&fired[0], 1);
    assert_eq!(selected(&game, &c, &affected), objs(&[11]));
    assert_eq!(pt(&game, &c, &power), 4);
    // One blocker: no bonus. A blocker removed from combat before resolution is not counted
    // (CR 702.23b); the unrelated blocker 4 never is.
    let one = fire(&game, regs(11, 1, &e), &events[..1]);
    assert_eq!(one.len(), 1);
    assert_eq!(pt(&game, &trigger_ctx(&one[0], 1), &power), 0);
    let mut later = game.clone();
    if let Some(v) = later.objects.get_mut(&o(3)) {
        v.blocking = false;
    }
    assert_eq!(pt(&later, &c, &power), 2);
    // Two instances trigger separately (CR 702.23c).
    let two = twice("test.stampeder_3_3", "RAMPAGE", json!({"n": 1}));
    assert_eq!(fire(&game, regs(11, 1, &two), &events).len(), 2);
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.25a, 702.25b, 509.3d, 509.3f: flanking triggers once for
/// each blocking creature without flanking, binding it, and gives it -1/-1 until end of turn;
/// a blocker with flanking, or becoming blocked without a blocking creature, does not trigger.
#[test]
fn req_dsl_014_flanking_through_trigger_detection() {
    let e = cx("test.flanker_2_2", "FLANKING", Value::Null);
    round_trip(&e);
    let t = only_trigger(&e);
    let m = matcher(&t);
    assert_eq!(m.kind, EventKind::BecomesBlocked);
    assert_eq!(m.subject, Some(EventSubject::Object(self_sel())));
    assert_eq!(m.batch, Some(EventBatch::Each));
    assert_eq!(
        m.filters,
        Some(BTreeMap::from([(
            "by".to_owned(),
            FilterValue::Predicate(PredicateAST::Not(Box::new(PredicateAST::HasKeyword {
                keyword: "FLANKING".to_owned()
            })))
        )]))
    );
    assert_eq!(
        m.bind,
        Some(BTreeMap::from([(
            "by".to_owned(),
            "$flankingBlocker".to_owned()
        )]))
    );
    let (affected, power, toughness) = pump(&t.effect[0]);
    assert_eq!(
        affected,
        ObjectSelectorAST::Ref(ReferenceAST::Bound {
            var: "$flankingBlocker".to_owned()
        })
    );
    assert_eq!((power, toughness), (PtValue::Int(-1), PtValue::Int(-1)));
    let game = Game::default()
        .with(keyword(attacking(creature(11, 1, 2)), "FLANKING"))
        .with(blocking(creature(1, 2, 2)))
        .with(keyword(blocking(creature(2, 2, 2)), "FLANKING"))
        .with(blocking(creature(3, 2, 2)));
    let events = [blocked_by(11, 1), blocked_by(11, 2), blocked_by(11, 3)];
    let fired = fire(&game, regs(11, 1, &e), &events);
    assert_eq!(fired.len(), 2);
    let shrunk: Vec<Vec<ObjectId>> = fired
        .iter()
        .map(|w| selected(&game, &trigger_ctx(w, 1), &affected))
        .collect();
    assert_eq!(shrunk, vec![objs(&[1]), objs(&[3])]);
    // Blocked by an effect (no blocking creature): no trigger.
    assert!(fire(&game, regs(11, 1, &e), &[ev(EventKind::BecomesBlocked, 11)]).is_empty());
    // Two instances trigger separately (CR 702.25b).
    let two = twice("test.flanker_2_2", "FLANKING", Value::Null);
    assert_eq!(fire(&game, regs(11, 1, &two), &events).len(), 4);
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.45a, 702.45b, 509.3a, 509.3c: bushido triggers once when
/// its creature blocks (even several attackers) and once when it becomes blocked (even by
/// several creatures), each +N/+N until end of turn on itself; both in one combat trigger both.
#[test]
fn req_dsl_014_bushido_through_trigger_detection() {
    let e = cx("test.duelist_2_2", "BUSHIDO", json!({"n": 2}));
    round_trip(&e);
    let ts = e.triggered();
    assert_eq!(e.abilities.len(), 2);
    assert_eq!(ts[0].base.ability_id, "test.duelist_2_2.a0.k0");
    assert_eq!(ts[1].base.ability_id, "test.duelist_2_2.a0.k1");
    assert_eq!(matcher(ts[0]).kind, EventKind::Blocks);
    assert_eq!(matcher(ts[1]).kind, EventKind::BecomesBlocked);
    for t in &ts {
        let m = matcher(t);
        assert_eq!(m.subject, Some(EventSubject::Object(self_sel())));
        assert_eq!(m.batch, Some(EventBatch::OneOrMore));
        assert_eq!((m.filters.clone(), m.bind.clone()), (None, None));
        let (affected, power, toughness) = pump(&t.effect[0]);
        assert_eq!(affected, self_sel());
        assert_eq!((power, toughness), (PtValue::Int(2), PtValue::Int(2)));
    }
    let game = Game::default()
        .with(attacking(creature(11, 1, 2)))
        .with(attacking(creature(12, 1, 2)))
        .with(blocking(creature(21, 2, 2)))
        .with(blocking(creature(22, 2, 2)));
    // 21 blocks two attackers (events per blocked pair): one trigger, k0.
    let fired = fire(
        &game,
        regs(21, 2, &e),
        &[ev(EventKind::Blocks, 21), ev(EventKind::Blocks, 21)],
    );
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].ability_id, "test.duelist_2_2.a0.k0");
    // 11 is blocked by 21 and 22: one trigger, k1.
    let fired = fire(
        &game,
        regs(11, 1, &e),
        &[blocked_by(11, 21), blocked_by(11, 22)],
    );
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].ability_id, "test.duelist_2_2.a0.k1");
    // Blocks and becomes blocked in one batch: both.
    let fired = fire(
        &game,
        regs(21, 2, &e),
        &[ev(EventKind::Blocks, 21), blocked_by(21, 12)],
    );
    assert_eq!(fired.len(), 2);
    // Another creature's events: nothing.
    assert!(fire(&game, regs(22, 2, &e), &[ev(EventKind::Blocks, 21)]).is_empty());
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.83a, 702.83b: exalted triggers for each exalted permanent
/// when a creature its controller controls attacks alone, and pumps that creature, not the
/// exalted permanent; an opponent's lone attacker and a non-alone attack trigger nothing.
#[test]
fn req_dsl_014_exalted_through_trigger_detection() {
    let e = cx("test.herald_1_1", "EXALTED", Value::Null);
    round_trip(&e);
    let t = only_trigger(&e);
    let m = matcher(&t);
    assert_eq!(m.kind, EventKind::AttacksAlone);
    assert_eq!(
        serde_json::to_value(&m.subject).expect("subject"),
        json!({"op": "AND", "conditions": [{"pred": "IS_CREATURE"}, {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]})
    );
    assert_eq!(
        m.bind,
        Some(BTreeMap::from([(
            "object".to_owned(),
            "$exaltedAttacker".to_owned()
        )]))
    );
    let (affected, power, toughness) = pump(&t.effect[0]);
    assert_eq!((power, toughness), (PtValue::Int(1), PtValue::Int(1)));
    // 30 (player 1, exalted, not attacking), 31 (player 1, exalted, attacks alone), 40 (player 2).
    let game = Game::default()
        .with(creature(30, 1, 1))
        .with(attacking(creature(31, 1, 2)))
        .with(attacking(creature(40, 2, 2)));
    let mut all = regs(30, 1, &e);
    all.extend(regs(31, 1, &e));
    let fired = fire(&game, all.clone(), &[ev(EventKind::AttacksAlone, 31)]);
    assert_eq!(fired.len(), 2);
    for w in &fired {
        assert_eq!(selected(&game, &trigger_ctx(w, 1), &affected), objs(&[31]));
    }
    assert!(fire(&game, all.clone(), &[ev(EventKind::AttacksAlone, 40)]).is_empty());
    assert!(fire(&game, all, &[ev(EventKind::Attacks, 31)]).is_empty());
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.130a, 702.130b, 509.3c: afflict triggers once when its
/// creature becomes blocked and the defending player loses N life; instances trigger
/// separately.
#[test]
fn req_dsl_014_afflict_through_trigger_detection() {
    let e = cx("test.tormentor_3_2", "AFFLICT", json!({"n": 3}));
    round_trip(&e);
    let t = only_trigger(&e);
    let m = matcher(&t);
    assert_eq!(m.kind, EventKind::BecomesBlocked);
    assert_eq!(m.subject, Some(EventSubject::Object(self_sel())));
    assert_eq!(m.batch, Some(EventBatch::OneOrMore));
    let [Instruction::LoseLife { player, amount }] = t.effect.as_slice() else {
        panic!("not LOSE_LIFE: {:?}", t.effect);
    };
    assert_eq!(
        *player,
        PlayerSelectorAST::Ref(ReferenceAST::DefendingPlayer)
    );
    assert_eq!(*amount, ValueExpressionAST::Literal(3));
    let game = Game::default()
        .with(attacking(creature(11, 1, 3)))
        .with(blocking(creature(1, 2, 1)))
        .with(blocking(creature(2, 2, 1)));
    let fired = fire(
        &game,
        regs(11, 1, &e),
        &[blocked_by(11, 1), blocked_by(11, 2)],
    );
    assert_eq!(fired.len(), 1);
    let c = trigger_ctx(&fired[0], 1);
    assert_eq!(
        resolve_players(&game, &c, player).expect("players").items,
        vec![p(2)]
    );
    assert_eq!(eval_value(&game, &c, amount), Ok(3));
    let two = twice("test.tormentor_3_2", "AFFLICT", json!({"n": 3}));
    assert_eq!(
        fire(&game, regs(11, 1, &two), &[blocked_by(11, 1)]).len(),
        2
    );
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.39a, 702.39b, 508.2a: provoke triggers when its creature
/// attacks ("you may"), targets a creature the defending player controls, and makes it block
/// this creature this combat if able (BLOCK_REQUIREMENT, through the block solver once the
/// target is bound) and untaps it.
#[test]
fn req_dsl_014_provoke_through_trigger_detection() {
    let e = cx("test.taunter_2_2", "PROVOKE", Value::Null);
    round_trip(&e);
    let t = only_trigger(&e);
    assert_eq!(matcher(&t).kind, EventKind::Attacks);
    assert_eq!(matcher(&t).subject, Some(EventSubject::Object(self_sel())));
    assert_eq!(t.optional, Some(true));
    let slots = t.targets.clone().expect("targets");
    assert_eq!(slots.len(), 1);
    assert_eq!((slots[0].slot, slots[0].min, slots[0].max), (0, 1, 1));
    let [
        Instruction::CreateContinuousEffect {
            effects,
            duration: DurationAST::UntilEndOfCombat,
            lock_affected_set: None,
        },
        Instruction::TapOrUntap {
            objects,
            action: TapAction::Untap,
        },
    ] = t.effect.as_slice()
    else {
        panic!("unexpected effect: {:?}", t.effect);
    };
    assert_eq!(
        *objects,
        ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 })
    );
    let [StaticEffect::Rule(requirement)] = effects.as_slice() else {
        panic!("not one RULE part");
    };
    assert_eq!(requirement.kind, RuleKind::BlockRequirement);
    assert_eq!(
        params(requirement),
        json!({"blockers": {"ref": "TARGET", "slot": 0}, "attackers": self_json()})
    );
    // 11 (player 1, provoke) and 12 attack; player 2 has 1 (tapped) and 2; player 1 has 13.
    let game = Game::default()
        .with(attacking(creature(11, 1, 2)))
        .with(attacking(creature(12, 1, 2)))
        .with(tapped(creature(1, 2, 2)))
        .with(creature(2, 2, 2))
        .with(creature(13, 1, 2));
    let fired = fire(
        &game,
        regs(11, 1, &e),
        &[ev(EventKind::Attacks, 11), ev(EventKind::Attacks, 12)],
    );
    assert_eq!(fired.len(), 1);
    assert_eq!(
        selected(&game, &trigger_ctx(&fired[0], 1), &slots[0].selector),
        objs(&[1, 2])
    );
    // Resolved with target 2 (untapped by the effect): 2 must block 11 if able.
    let resolved = Expansion {
        abilities: vec![AbilityAST::Static(StaticAbilityAST {
            base: t.base.clone(),
            effects: effects.clone(),
        })],
        facts: KeywordFacts::default(),
    };
    let mut h = host(game, &[(11, 1, resolved)]);
    h.targets = vec![Some(Referent::Object(o(2)))];
    assert_eq!(
        blocks(&h, &[]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    assert!(matches!(
        blocks(&h, &[(2, 12)]),
        Err(BlockIllegal::FewerRequirementsThanMax { .. })
    ));
    assert_eq!(blocks(&h, &[(2, 11)]), Ok(1));
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.134a, 702.134b, 508.2a: mentor triggers when its creature
/// attacks and targets an attacking creature with less power, which gets a +1/+1 counter.
#[test]
fn req_dsl_014_mentor_through_trigger_detection() {
    let e = cx("test.teacher_3_3", "MENTOR", Value::Null);
    round_trip(&e);
    let t = only_trigger(&e);
    assert_eq!(matcher(&t).kind, EventKind::Attacks);
    assert_eq!(matcher(&t).subject, Some(EventSubject::Object(self_sel())));
    assert_eq!(t.optional, None);
    let slots = t.targets.clone().expect("targets");
    assert_eq!((slots[0].slot, slots[0].min, slots[0].max), (0, 1, 1));
    assert_eq!(
        serde_json::to_value(&slots[0].selector).expect("selector"),
        json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
            {"pred": "IS_CREATURE"}, {"pred": "ATTACKING"},
            {"pred": "POWER", "cmp": "LT", "value": {"ATTR": {"ref": "SELF", "attr": "POWER"}}}]})
    );
    assert_eq!(
        t.effect,
        vec![Instruction::PutCounters {
            maximum_total: None,
            up_to: false,
            divided: None,
            objects: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 }),
            kind: "+1/+1".to_owned(),
            count: ValueExpressionAST::Literal(1),
        }]
    );
    // 11 (power 3, mentor) attacks with 12 (power 2) and 13 (power 3); 14 (power 1) stays home.
    let game = Game::default()
        .with(attacking(creature(11, 1, 3)))
        .with(attacking(creature(12, 1, 2)))
        .with(attacking(creature(13, 1, 3)))
        .with(creature(14, 1, 1));
    let fired = fire(
        &game,
        regs(11, 1, &e),
        &[ev(EventKind::Attacks, 11), ev(EventKind::Attacks, 12)],
    );
    assert_eq!(fired.len(), 1);
    assert_eq!(
        selected(&game, &trigger_ctx(&fired[0], 1), &slots[0].selector),
        objs(&[12])
    );
}

/// REQ-DSL-014, REQ-TURN-002; CR 702.149a, 702.149b, 508.2a: training triggers when its creature
/// attacks with at least one other attacking creature of greater power (checked as attackers
/// are declared, not an intervening "if"), putting a +1/+1 counter on itself; equal power,
/// attacking alone or a bigger creature staying home trigger nothing.
#[test]
fn req_dsl_014_training_through_trigger_detection() {
    let e = cx("test.trainee_2_2", "TRAINING", Value::Null);
    round_trip(&e);
    let t = only_trigger(&e);
    assert_eq!(matcher(&t).kind, EventKind::Attacks);
    assert_eq!(t.intervening_if, None);
    assert_eq!(
        t.effect,
        vec![Instruction::PutCounters {
            maximum_total: None,
            up_to: false,
            divided: None,
            objects: self_sel(),
            kind: "+1/+1".to_owned(),
            count: ValueExpressionAST::Literal(1),
        }]
    );
    let board = |other_power: i64, other_attacks: bool| {
        let other = creature(12, 1, other_power);
        Game::default()
            .with(attacking(creature(11, 1, 2)))
            .with(if other_attacks {
                attacking(other)
            } else {
                other
            })
    };
    let attack = [ev(EventKind::Attacks, 11), ev(EventKind::Attacks, 12)];
    let fired = fire(&board(3, true), regs(11, 1, &e), &attack);
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].event_indices, vec![0]);
    assert!(fire(&board(2, true), regs(11, 1, &e), &attack).is_empty());
    assert!(fire(&board(3, false), regs(11, 1, &e), &attack[..1]).is_empty());
    let alone = Game::default().with(attacking(creature(11, 1, 2)));
    assert!(fire(&alone, regs(11, 1, &e), &attack[..1]).is_empty());
}

// =============================================================================================
// Registry, vocabulary and citations
// =============================================================================================

/// REQ-DSL-014: COMBAT_IDS lists the fifteen ids ascending and equals what `register_combat`
/// registers; a repeated registration is DuplicateMacro.
#[test]
fn req_dsl_014_combat_ids_match_registration() {
    assert_eq!(COMBAT_IDS.len(), 15);
    let mut sorted = COMBAT_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, COMBAT_IDS.to_vec());
    assert_eq!(
        COMBAT_IDS.to_vec(),
        vec![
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
        ]
    );
    let mut r = KeywordRegistry::new();
    register_combat(&mut r).expect("register");
    assert_eq!(r.ids(), COMBAT_IDS.to_vec());
    assert_eq!(
        register_combat(&mut r),
        Err(KeywordError::DuplicateMacro("AFFLICT".to_owned()))
    );
    assert_eq!(r.ids(), COMBAT_IDS.to_vec());
}

/// REQ-DSL-014: evergreen and combat compose in either order on one registry, share no id, and
/// `with_combat` is their union.
#[test]
fn req_dsl_014_evergreen_and_combat_compose() {
    assert!(COMBAT_IDS.iter().all(|id| !EVERGREEN_IDS.contains(id)));
    let mut union: Vec<&str> = EVERGREEN_IDS.iter().chain(COMBAT_IDS).copied().collect();
    union.sort_unstable();
    let mut a = KeywordRegistry::new();
    register_evergreen(&mut a).expect("evergreen");
    register_combat(&mut a).expect("combat");
    let mut b = KeywordRegistry::new();
    register_combat(&mut b).expect("combat");
    register_evergreen(&mut b).expect("evergreen");
    assert_eq!(a.ids(), union);
    assert_eq!(b.ids(), union);
    assert_eq!(KeywordRegistry::with_combat().ids(), union);
    assert_eq!(union.len(), 34);
    // The evergreen registry is unchanged.
    assert_eq!(KeywordRegistry::evergreen().ids(), EVERGREEN_IDS.to_vec());
}

/// REQ-DSL-014; SRS 14.7: every combat macro is a RulesVocabulary keyword ability with the same
/// name and heading rule, and its cr_rules are sub-rules of that heading.
#[test]
fn req_dsl_014_combat_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    let mut r = KeywordRegistry::new();
    register_combat(&mut r).expect("register");
    for m in r.iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(k.name, m.name, "{}", m.id);
        assert_eq!(k.rule_ref, m.cr_ref, "{}", m.id);
        assert!(!m.cr_rules.is_empty(), "{}", m.id);
        for rule in m.cr_rules {
            let rest = rule.strip_prefix(m.cr_ref).unwrap_or("");
            assert!(
                rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_lowercase()),
                "{}: {rule} under {}",
                m.id,
                m.cr_ref
            );
        }
    }
}

/// REQ-DOC-001, REQ-DSL-014: every combat macro's cr_ref and cr_rules are in
/// docs/cr-citations.json, cited from keywords/combat.
#[test]
fn req_doc_001_every_combat_macro_rule_is_indexed() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cr-citations.json");
    let text = std::fs::read_to_string(&path).expect("read docs/cr-citations.json");
    let index: Value = serde_json::from_str(&text).expect("citation index JSON");
    let mut r = KeywordRegistry::new();
    register_combat(&mut r).expect("register");
    for m in r.iter() {
        for rule in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
            let locations = index["citations"][*rule]["locations"]
                .as_array()
                .unwrap_or_else(|| panic!("{}: {rule} is not in the citation index", m.id));
            assert!(
                locations.iter().any(|l| l
                    .as_str()
                    .is_some_and(|s| s.starts_with("crates/fineprint-core/src/keywords/combat"))),
                "{}: {rule} is not cited from keywords/combat",
                m.id
            );
        }
    }
}

// =============================================================================================
// Parameters, multiplicity, determinism, hostile input
// =============================================================================================

fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: x, .. } if x == param)
}

/// REQ-DSL-014; R12: parameter errors of every combat macro: undeclared params are
/// UnknownParam, absent required ones MissingParam, wrong shapes BadParam (n must be an integer
/// from 1 to 2^53 - 1; landwalk words and the banding quality are checked).
#[test]
fn req_dsl_014_combat_param_errors() {
    let reg = KeywordRegistry::with_combat();
    for id in [
        "SHADOW",
        "HORSEMANSHIP",
        "FEAR",
        "INTIMIDATE",
        "SKULK",
        "FLANKING",
        "EXALTED",
        "PROVOKE",
        "MENTOR",
        "TRAINING",
    ] {
        assert!(
            matches!(cerr(id, json!({"n": 1})), KeywordError::UnknownParam { ref param, .. } if param == "n"),
            "{id}"
        );
        assert!(reg.get(id).is_some_and(|m| m.params.is_empty()), "{id}");
    }
    for id in ["RAMPAGE", "BUSHIDO", "AFFLICT"] {
        assert!(
            matches!(cerr(id, Value::Null), KeywordError::MissingParam { ref param, .. } if param == "n"),
            "{id}"
        );
        for bad in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!("2"),
            Value::Null,
            json!(true),
            json!([1]),
            json!(9_007_199_254_740_992_u64),
        ] {
            assert!(is_bad(&cerr(id, json!({"n": bad})), "n"), "{id} {bad}");
        }
        assert!(matches!(
            cerr(id, json!({"n": 1, "extra": 1})),
            KeywordError::UnknownParam { ref param, .. } if param == "extra"
        ));
        let e = cx("test.any_1_1", id, json!({"n": 9_007_199_254_740_991_u64}));
        round_trip(&e);
    }
    assert!(matches!(
        cerr("LANDWALK", Value::Null),
        KeywordError::MissingParam { ref param, .. } if param == "types"
    ));
    for bad in [
        Value::Null,
        json!([]),
        json!("Island"),
        json!({"kind": "SUBTYPE", "value": "Island"}),
        json!([""]),
        json!([3]),
        json!([null]),
        json!([{"kind": "LAND_TYPE", "value": "Island"}]),
        json!([{"value": "Island"}]),
        json!([{"kind": "SUBTYPE"}]),
        json!([{"kind": "SUBTYPE", "value": ""}]),
        json!([{"kind": "SUBTYPE", "value": 7}]),
        json!([{"kind": "SUBTYPE", "value": "Island", "not": "yes"}]),
        json!([{"kind": "SUBTYPE", "value": "Island", "not": null}]),
        json!([{"kind": "SUBTYPE", "value": "Island", "extra": 1}]),
        json!(["Island", {"kind": "TYPE"}]),
        json!(["\u{fffe}"]),
    ] {
        assert!(
            is_bad(&cerr("LANDWALK", json!({"types": bad})), "types"),
            "{bad}"
        );
    }
    // Every word kind is accepted; "not": false is the plain word.
    let e = cx(
        "test.walker_2_2",
        "LANDWALK",
        json!({"types": [{"kind": "TYPE", "value": "Artifact"}, {"kind": "SUBTYPE", "value": "Forest", "not": false}]}),
    );
    assert_eq!(
        e.rules()[0].params["attackers"]["conditions"][1]["selector"]["conditions"],
        json!([{"pred": "IS_LAND"},
               {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}},
               {"pred": "HAS_SUBTYPE", "value": {"name": "Forest"}}])
    );
    for bad in [Value::Null, json!(3), json!("q"), json!({}), json!([])] {
        assert!(
            is_bad(
                &cerr("BANDING", json!({"bandsWithOther": bad})),
                "bandsWithOther"
            ),
            "{bad}"
        );
    }
}

/// REQ-DSL-014; CR 702.13c, 702.14e, 702.22m, 702.28c, 702.31c, 702.36c, 702.118c, 702.23c,
/// 702.25b, 702.39b, 702.45b, 702.130b, 702.134b, 702.149b: Redundant macros drop an equal
/// instance (different landwalk types or banding qualities are different kinds); Independent
/// ones stack.
#[test]
fn req_dsl_014_combat_multiplicity() {
    let reg = KeywordRegistry::with_combat();
    for id in [
        "BANDING",
        "FEAR",
        "HORSEMANSHIP",
        "INTIMIDATE",
        "LANDWALK",
        "SHADOW",
        "SKULK",
    ] {
        assert_eq!(
            reg.get(id).map(|m| m.multiplicity),
            Some(Multiplicity::Redundant),
            "{id}"
        );
    }
    for id in [
        "AFFLICT", "BUSHIDO", "EXALTED", "FLANKING", "MENTOR", "PROVOKE", "RAMPAGE", "TRAINING",
    ] {
        assert_eq!(
            reg.get(id).map(|m| m.multiplicity),
            Some(Multiplicity::Independent),
            "{id}"
        );
    }
    let count = |ks: &[(&str, Value)]| {
        let list: Vec<_> = ks
            .iter()
            .map(|(k, v)| kw("test.any_1_1", k, v.clone()))
            .collect();
        reg.expand_all(&list).expect("expand_all").abilities.len()
    };
    for id in [
        "SHADOW",
        "HORSEMANSHIP",
        "FEAR",
        "INTIMIDATE",
        "SKULK",
        "BANDING",
    ] {
        assert_eq!(count(&[(id, Value::Null), (id, Value::Null)]), 1, "{id}");
    }
    let island = json!({"types": ["Island"]});
    assert_eq!(
        count(&[
            ("LANDWALK", island.clone()),
            ("LANDWALK", island),
            ("LANDWALK", json!({"types": ["Swamp"]})),
        ]),
        2
    );
    assert_eq!(
        count(&[
            ("BANDING", Value::Null),
            ("BANDING", json!({"bandsWithOther": {"pred": "IS_LAND"}})),
            ("BANDING", json!({"bandsWithOther": {"pred": "IS_LAND"}})),
        ]),
        2
    );
    for id in ["FLANKING", "EXALTED", "PROVOKE", "MENTOR", "TRAINING"] {
        assert_eq!(count(&[(id, Value::Null), (id, Value::Null)]), 2, "{id}");
    }
    for id in ["RAMPAGE", "AFFLICT"] {
        assert_eq!(
            count(&[(id, json!({"n": 1})), (id, json!({"n": 1}))]),
            2,
            "{id}"
        );
    }
    assert_eq!(
        count(&[("BUSHIDO", json!({"n": 1})), ("BUSHIDO", json!({"n": 1}))]),
        4
    );
}

/// REQ-DSL-014: no combat macro adds a fact; every generated ability clones the instance base
/// with the id "<instance id>.k<N>" and encodes and decodes back equal.
#[test]
fn req_dsl_014_combat_ids_and_bases() {
    let samples = [
        ("AFFLICT", json!({"n": 1})),
        ("BANDING", Value::Null),
        ("BUSHIDO", json!({"n": 1})),
        ("EXALTED", Value::Null),
        ("FEAR", Value::Null),
        ("FLANKING", Value::Null),
        ("HORSEMANSHIP", Value::Null),
        ("INTIMIDATE", Value::Null),
        ("LANDWALK", json!({"types": ["Island"]})),
        ("MENTOR", Value::Null),
        ("PROVOKE", Value::Null),
        ("RAMPAGE", json!({"n": 1})),
        ("SHADOW", Value::Null),
        ("SKULK", Value::Null),
        ("TRAINING", Value::Null),
    ];
    let ids: Vec<&str> = samples.iter().map(|(k, _)| *k).collect();
    assert_eq!(ids, COMBAT_IDS.to_vec());
    for (id, params) in samples {
        let mut k = kw("test.any_1_1", id, params);
        k.base.ability_word = Some("test word".to_owned());
        let e = KeywordRegistry::with_combat().expand(&k).expect("expand");
        assert_eq!(e.facts, KeywordFacts::default(), "{id}");
        round_trip(&e);
        for (n, a) in e.abilities.iter().enumerate() {
            let base = match a {
                AbilityAST::Static(s) => &s.base,
                AbilityAST::Triggered(t) => &t.base,
                other => panic!("{id}: unexpected ability {other:?}"),
            };
            assert_eq!(base.ability_id, format!("test.any_1_1.a0.k{n}"));
            assert_eq!(base.ability_word.as_deref(), Some("test word"));
        }
    }
}

/// The canonical bytes of an expansion's abilities.
fn canonical(e: &Expansion) -> Vec<Vec<u8>> {
    e.abilities
        .iter()
        .map(|a| to_canonical_vec(a).expect("canonical"))
        .collect()
}

/// REQ-DSL-014; R3: for every generated `n` in 1..=64 the expansions of rampage, bushido and
/// afflict are byte-stable across two expansions and differ between different `n`.
#[test]
fn req_dsl_014_count_expansions_are_deterministic() {
    let reg = KeywordRegistry::with_combat();
    for id in ["RAMPAGE", "BUSHIDO", "AFFLICT"] {
        let mut previous: Option<Vec<Vec<u8>>> = None;
        for n in 1..=64u64 {
            let k = kw("test.any_1_1", id, json!({"n": n}));
            let a = canonical(&reg.expand(&k).expect("expand"));
            let b = canonical(&reg.expand(&k.clone()).expect("expand"));
            assert_eq!(a, b, "{id} {n}");
            assert!(previous.as_ref() != Some(&a), "{id} {n}");
            previous = Some(a);
        }
    }
}

/// A small deterministic generator (R3: no clock, no OS randomness).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        let n = u64::try_from(items.len()).unwrap_or(1);
        items[usize::try_from(self.below(n)).unwrap_or(0)]
    }
}

/// A random JSON value of bounded depth, biased toward the shapes the macros read.
fn random_value(rng: &mut Lcg, depth: u32) -> Value {
    const WORDS: [&str; 13] = [
        "kind",
        "value",
        "not",
        "SUBTYPE",
        "TYPE",
        "SUPERTYPE",
        "Island",
        "",
        "pred",
        "IS_LAND",
        "op",
        "ref",
        "SELF",
    ];
    match rng.below(if depth == 0 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(i64::try_from(rng.next()).unwrap_or(0) - (1 << 30)),
        3 => Value::String(rng.pick(&WORDS).to_owned()),
        4 => json!(1.25),
        5 | 6 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_value(rng, depth - 1))
                .collect(),
        ),
        _ => Value::Object(
            (0..rng.below(4))
                .map(|_| (rng.pick(&WORDS).to_owned(), random_value(rng, depth - 1)))
                .collect(),
        ),
    }
}

/// REQ-DSL-014; R12: random JSON params (bounded run, fixed seed) never panic any combat macro;
/// every error has a message.
#[test]
fn req_dsl_014_random_combat_params_never_panic() {
    let reg = KeywordRegistry::with_combat();
    let mut rng = Lcg(0x0071_0069);
    let names = ["n", "types", "bandsWithOther", "extra"];
    let mut expanded = 0usize;
    for _ in 0..4000 {
        let id = rng.pick(COMBAT_IDS);
        let mut params = BTreeMap::new();
        for _ in 0..rng.below(3) {
            let name = rng.pick(&names);
            params.insert(name.to_owned(), random_value(&mut rng, 4));
        }
        let mut k = kw("test.any_1_1", id, Value::Null);
        k.params = Some(params);
        match reg.expand(&k) {
            Ok(e) => {
                round_trip(&e);
                expanded += 1;
            }
            Err(e) => assert!(!e.to_string().is_empty()),
        }
        let _ = reg.expand_all(std::slice::from_ref(&k));
    }
    assert!(expanded > 0);
}
