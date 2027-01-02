// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that stand for activated abilities: which ones the host offers, and the rules of
//! those abilities that their DSL expansion does not state (REQ-DSL-014, REQ-ACT-001).
use super::environment::context;
use super::instructions::moved_key;
use super::*;
use crate::choice::{ChoiceContext, Interrupt};
use crate::events::Step;
use crate::interp::{AURA_CARD, EvalContext, FORMER_HOST, InterpEnv, Referent, SOURCE_OBJECTS};
use crate::memory::ChoiceValue;
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::{
    AbilityAST, ActivatedAbilityAST, EventSubject, KeywordInstanceAST, RuleKind, RuleModification,
    StaticEffect, Trigger,
};
use fineprint_dsl::card::LayoutBehavior;
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{ObjectSelectorAST, PredicateAST, ReferenceAST, Zone};
use std::sync::LazyLock;

/// The designation of a creature that was declared as an attacker this turn (CR 702.142a).
pub(super) const ATTACKED_THIS_TURN: &str = "attackedThisTurn";

/// Entry memory: the source of the ability that its own cost or effect moved (CR 400.7j).
const MOVED_SOURCE: &str = "source.moved";

/// Marks the context of an instruction whose body can move the source of its activated ability.
/// Card data can't bind the name.
pub(super) const FOLLOWS_SOURCE: &str = "$source.follows";

/// Entry memory: what the source of the ability was last attached to (CR 608.2h).
const HOST: &str = "source.host";

/// Whether `effect` reads a characteristic of what its source is attached to.
pub(super) fn reads_host(effect: &impl serde::Serialize) -> bool {
    fn reads(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get("ATTR")
                    .and_then(|a| a.get("ref")?.as_str())
                    .is_some_and(|r| matches!(r, "ENCHANTED" | "EQUIPPED" | "ATTACHED_TO"))
                    || m.values().any(reads)
            }
            serde_json::Value::Array(a) => a.iter().any(reads),
            _ => false,
        }
    }
    serde_json::to_value(effect).is_ok_and(|v| reads(&v))
}

/// The binding under which the source of a leaves-the-battlefield trigger is followed.
pub(super) const SELF_VAR: &str = "SELF";

/// The binding of what the source of a triggered ability became when an earlier instruction of
/// that ability moved it (CR 400.7j). CAST_FROM of SELF reads it.
pub(super) const MOVED_BY_ABILITY: &str = "SELF@movedByAbility";

/// The keywords whose expansion has activated abilities, ascending. SOLVED has one only when
/// the ability it wraps is activated (CR 702.169a).
const ACTIVATED: [&str; 25] = [
    "AURA_SWAP",
    "BOAST",
    "CRAFT",
    "CREW",
    "CYCLING",
    "EMBALM",
    "ENCORE",
    "EQUIP",
    "ETERNALIZE",
    "EXHAUST",
    "FORECAST",
    "FORTIFY",
    "LEVEL_UP",
    "NINJUTSU",
    "OUTLAST",
    "POWER_UP",
    "RECONFIGURE",
    "REINFORCE",
    "SADDLE",
    "SCAVENGE",
    "SOLVED",
    "STATION",
    "TRANSFIGURE",
    "TRANSMUTE",
    "UNEARTH",
];

/// Whether the keyword `id` can stand for an activated ability.
pub(crate) fn names_activated_keyword(id: &str) -> bool {
    ACTIVATED.iter().any(|k| k.eq_ignore_ascii_case(id))
}

/// The activated abilities `printed` states, itself or through a keyword.
pub(super) fn activations(printed: &[AbilityAST]) -> Vec<ActivatedAbilityAST> {
    marked_activations(printed)
        .into_iter()
        .map(|(a, _)| a)
        .collect()
}

/// What the keyword that an activated ability comes from says about it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Mark {
    /// An "equip luminary" ability (CR 702.6e).
    pub(super) luminary: bool,
    /// The keyword, one of [`ACTIVATED`].
    pub(super) keyword: Option<&'static str>,
}

/// [`activations`], each with its [`Mark`].
pub(super) fn marked_activations(printed: &[AbilityAST]) -> Vec<(ActivatedAbilityAST, Mark)> {
    marked(printed, Mark::default())
}

fn marked(printed: &[AbilityAST], mark: Mark) -> Vec<(ActivatedAbilityAST, Mark)> {
    let mut abilities = Vec::new();
    for ability in printed {
        match ability {
            AbilityAST::Activated(a) => abilities.push((a.clone(), mark)),
            AbilityAST::Keyword(k) => abilities.extend(of_keyword(k)),
            _ => {}
        }
    }
    abilities
}

fn of_keyword(k: &KeywordInstanceAST) -> Vec<(ActivatedAbilityAST, Mark)> {
    let Some(&keyword) = ACTIVATED.iter().find(|&&id| id == k.keyword) else {
        return vec![];
    };
    let luminary = k.keyword == "EQUIP"
        && k.params
            .as_ref()
            .and_then(|p| p.get("luminary"))
            .and_then(serde_json::Value::as_bool)
            == Some(true);
    let mark = Mark {
        luminary,
        keyword: Some(keyword),
    };
    super::combat::ALL_KEYWORDS
        .expand(k)
        // CR 702.169a. The ability that SOLVED wraps can be a keyword itself. The expansion
        // depth is bounded by the parameters, which nest strictly.
        .map(|e| marked(&e.abilities, mark))
        .unwrap_or_default()
}

/// CR 400.7j. Makes `ctx` follow its source to `new`. `ATTR` still reads the source as the ability
/// had it (CR 608.2h, 113.7a).
pub(super) fn follow_to(ctx: &mut EvalContext, new: ObjectId) {
    if let Some(old) = ctx.source {
        note_source_objects(ctx, old, new);
    }
    ctx.source = Some(new);
}

fn note_source_objects(ctx: &mut EvalContext, old: ObjectId, followed: ObjectId) {
    ctx.bindings
        .entry(SOURCE_OBJECTS.into())
        .or_insert_with(|| vec![Referent::Object(old), Referent::Object(followed)]);
}

/// Whether `i` moves the source of its ability.
fn moves_source(i: &Instruction) -> bool {
    matches!(
        i,
        Instruction::Move {
            objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
            ..
        }
    )
}

/// The instructions that `i` carries out in place: the bodies of an option, a condition, a loop or
/// a mode. What a trigger that it creates does is another ability.
fn inner(i: &Instruction) -> Vec<&Instruction> {
    use Instruction::*;
    match i {
        If {
            then, otherwise, ..
        } => then.iter().chain(otherwise.iter().flatten()).collect(),
        Unless { body, if_paid, .. } => body.iter().chain(if_paid.iter().flatten()).collect(),
        DealDamageGroup { body }
        | LibraryUntil { body, .. }
        | RandomTrial { body, .. }
        | FollowDamage { body, .. }
        | FollowMove { body, .. }
        | ChooseFrom { body, .. }
        | ForEach { body, .. }
        | Repeat { body, .. }
        | RepeatWhile { body, .. }
        | May { body, .. } => body.iter().collect(),
        ChooseMode { modes, .. } => modes.iter().flat_map(|m| &m.effect).collect(),
        ReflexiveTrigger {
            if_action_taken, ..
        } => if_action_taken.iter().collect(),
        _ => vec![],
    }
}

/// Whether a MOVE in `i`, at any depth, moves objects that `test` accepts.
fn has_move(i: &Instruction, test: fn(&ObjectSelectorAST) -> bool) -> bool {
    match i {
        Instruction::Move { objects, .. } => test(objects),
        _ => inner(i).into_iter().any(|i| has_move(i, test)),
    }
}

/// Whether an event's subject is what the source is attached to, alone or with what is said about
/// it ("enchanted Gate").
fn is_host(subject: &EventSubject) -> bool {
    fn names(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(all) => all.iter().any(names),
            PredicateAST::SameAs { reference } => matches!(
                reference,
                ReferenceAST::Enchanted | ReferenceAST::AttachedTo
            ),
            _ => false,
        }
    }
    match subject {
        EventSubject::Object(ObjectSelectorAST::Ref(reference)) => matches!(
            reference,
            ReferenceAST::Enchanted | ReferenceAST::AttachedTo
        ),
        EventSubject::Object(ObjectSelectorAST::Filter(filter)) => {
            filter.predicate.as_deref().is_some_and(names)
        }
        _ => false,
    }
}

/// Whether `objects` is the source of the ability, by reference or by a filter for it.
fn names_source(objects: &ObjectSelectorAST) -> bool {
    fn same(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(all) | PredicateAST::Or(all) => all.iter().any(same),
            PredicateAST::SameAs { reference } => *reference == ReferenceAST::SelfRef,
            _ => false,
        }
    }
    match objects {
        ObjectSelectorAST::Ref(r) => *r == ReferenceAST::SelfRef,
        ObjectSelectorAST::Filter(f) => f.predicate.as_deref().is_some_and(same),
    }
}

/// Whether `v` refers to `SELF`.
fn mentions_source(v: &impl serde::Serialize) -> bool {
    fn mentions(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get("ref").is_some_and(|r| r == "SELF") || m.values().any(mentions)
            }
            serde_json::Value::Array(a) => a.iter().any(mentions),
            _ => false,
        }
    }
    serde_json::to_value(v).is_ok_and(|v| mentions(&v))
}

/// CR 400.7j. Whether `i`, at any depth, can move the source of its ability again: by name, or
/// with a filter that may select it.
fn can_move_source(i: &Instruction) -> bool {
    has_move(i, |o| {
        matches!(o, ObjectSelectorAST::Filter(_)) || names_source(o)
    })
}

/// Whether the instructions look for the source as the object that it became: a MOVE names it, or
/// an effect asks for its later cast from exile.
fn expects_source(instructions: &[Instruction]) -> bool {
    instructions.iter().any(|i| {
        has_move(i, names_source)
            || matches!(i, Instruction::CreateContinuousEffect { effects, .. }
                if effects.iter().any(|eff| matches!(eff, StaticEffect::Char(c)
                    if c.modification.params.contains_key("untilSourceCastFromExile"))))
    })
}

/// Whether `i` moves or casts the source of its ability, itself or in the body of an option or
/// condition.
fn follows_source(i: &Instruction) -> bool {
    let any = |body: &[Instruction]| body.iter().any(follows_source);
    match i {
        Instruction::CastFrom { objects, .. } => {
            matches!(objects, ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        }
        Instruction::May { body, .. } => any(body),
        Instruction::Unless { body, if_paid, .. } => {
            any(body) || if_paid.as_deref().is_some_and(any)
        }
        Instruction::If {
            then, otherwise, ..
        } => any(then) || otherwise.as_deref().is_some_and(any),
        _ => moves_source(i),
    }
}

/// CR 702.84a. The replacement of an unearthed permanent. It belongs to the resolved ability, so
/// it applies whatever abilities the permanent has.
static UNEARTHED: LazyLock<Vec<AbilityAST>> = LazyLock::new(|| {
    serde_json::from_value(serde_json::json!({
        "kind": "KEYWORD", "abilityId": "unearthed", "keyword": "UNEARTH",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}
    }))
    .ok()
    .and_then(|k| super::combat::ALL_KEYWORDS.expand(&k).ok())
    .map(|e| {
        e.abilities
            .into_iter()
            .filter(|a| matches!(a, AbilityAST::Replacement(_)))
            .collect()
    })
    .unwrap_or_default()
});

impl World {
    /// CR 702.57b. A forecast ability can be activated only during an upkeep step; its timing
    /// already limits it to the turn of the card's owner. `true` for every other ability.
    pub(super) fn keyword_step_allows(&self, id: ObjectId, ability_id: &str) -> bool {
        self.events.step() == Some(Step::Upkeep)
            || !self.is_keyword_activation(id, ability_id, "FORECAST")
    }

    /// Preserve the existing checkpoint for games without the corresponding
    /// history reader. A printed ability can itself grant the condition.
    pub(super) fn uses_turn_fact(&self, key: &str) -> bool {
        self.uses_text(&[&format!("\"{key}\"")])
    }

    /// The same for every key that starts with `prefix`.
    pub(super) fn uses_fact_prefix(&self, prefix: &str) -> bool {
        self.uses_text(&[&format!("\"{prefix}")])
    }

    /// Whether the JSON text of an ability of a card in the match has one of `keys`.
    pub(super) fn uses_text(&self, keys: &[&str]) -> bool {
        let has = |text: String| keys.iter().any(|key| text.contains(key));
        keys.iter().any(|key| self.texts.has(&self.defs, key))
            || self
                .play
                .injected
                .iter()
                .any(|r| serde_json::to_string(&r.ability).is_ok_and(has))
    }

    /// CR 702.142a. Remembers the creatures declared as attackers, when a card in the match
    /// asks for them.
    pub(super) fn record_attacked(&mut self, declaration: &crate::combat::Declaration) {
        if !declaration.is_empty() && self.uses_turn_fact("turn.controllerAttacked") {
            for &id in declaration.keys() {
                if let Some(player) = self.live_controller(id) {
                    self.play.attacking_players.insert(player);
                }
            }
        }
        // An ability can have, grant or state the condition.
        let asks = |word| self.texts.has(&self.defs, word);
        if !declaration.is_empty() && (asks(ATTACKED_THIS_TURN) || asks("\"BOAST\"")) {
            self.play.attacked.extend(declaration.keys().copied());
        }
    }

    /// CR 508.1d, 702.141a. Each token attacks the named player this turn if able.
    pub(super) fn attack_requirement(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        tokens: &[ObjectId],
        player: &serde_json::Value,
    ) -> Result<(), Interrupt> {
        let var = "$mustAttack";
        let mut rule = RuleModification::new(RuleKind::AttackRequirement);
        rule.params.insert(
            "attackers".into(),
            serde_json::json!({"ref": "BOUND", "var": var}),
        );
        rule.params.insert("attackTarget".into(), player.clone());
        let step = Instruction::CreateContinuousEffect {
            effects: vec![StaticEffect::Rule(rule)],
            duration: DurationAST::UntilEndOfTurn,
            lock_affected_set: None,
        };
        // One requirement for each creature.
        for &token in tokens {
            let mut local = ctx.clone();
            local
                .bindings
                .insert(var.into(), vec![Referent::Object(token)]);
            self.instruction(choices, &local, &step)?;
        }
        Ok(())
    }

    /// CR 702.84a. The "exile it instead" replacement of `source`, if it was unearthed.
    pub(super) fn unearthed_replacement(&self, source: ObjectId) -> Vec<AbilityAST> {
        let Some(permanent) = self.permanents.get(source) else {
            return vec![];
        };
        if self.memories.get(source).is_none() {
            return vec![];
        }
        let Some(view) = InterpEnv::object(self, source) else {
            return vec![];
        };
        let ctx = context(permanent.controller(), source);
        UNEARTHED
            .iter()
            .filter(|a| {
                a.base().condition.as_ref().is_some_and(|c| {
                    crate::interp::eval_predicate_object(self, &ctx, c, &view) == Ok(true)
                })
            })
            .cloned()
            .collect()
    }

    /// CR 400.7j. Notes that paying the cost of the ability `entry` moved its source.
    pub(super) fn note_moved_source(&mut self, entry: ObjectId, source: ObjectId) {
        let returns = self.play.stack.iter().any(|e| {
            e.id == entry
                && (expects_source(&e.instructions)
                    || e.instructions.iter().any(can_move_source)
                        && mentions_source(&e.instructions))
        });
        if returns && self.zones.object(source).is_none() {
            self.memories
                .get_mut_or_default(entry)
                .set_choice(MOVED_SOURCE, ChoiceValue::Number(1));
        }
    }

    /// CR 608.2h, 113.7a. Notes the object `host` that the source of the ability `entry` is
    /// attached to, if the ability reads it.
    pub(super) fn note_host(&mut self, entry: ObjectId, host: Option<Referent>) {
        if let Some(Referent::Object(host)) = host
            && let Ok(host) = i64::try_from(host.get())
            && let Some(e) = self.play.stack.iter().find(|e| e.id == entry)
            && reads_host(&e.instructions)
        {
            self.memories
                .get_mut_or_default(entry)
                .set_choice(HOST, ChoiceValue::Number(host));
        }
    }

    /// CR 608.2h. Before an instruction of `e`, binds what its source is attached to now, else
    /// what it was attached to when that was last noted.
    pub(super) fn follow_host(&mut self, ctx: &mut EvalContext, e: &StackEntry) {
        self.note_host(
            e.id,
            e.source.and_then(|id| InterpEnv::attached_to(self, id)),
        );
        if let Some(ChoiceValue::Number(host)) =
            self.memories.get(e.id).and_then(|m| m.choice(HOST))
            && let Ok(host) = u64::try_from(*host)
        {
            ctx.bindings.insert(
                FORMER_HOST.into(),
                vec![Referent::Object(ObjectId::new(host))],
            );
        }
    }

    /// CR 400.7e, 400.7j. Before instruction `index` of `e`, finds the object that the source
    /// became: for an activated ability, when its own cost or effect moved it; for a triggered
    /// ability, only for an instruction that moves or casts the source, since the others refer
    /// to it as it last existed, and only when an earlier instruction of the ability moved it or
    /// (to move it) when leaving the battlefield is what it triggered on.
    /// `ATTR` reads the source that [`SOURCE_OBJECTS`] keeps (CR 608.2h, 113.7a).
    pub(super) fn follow_source(&mut self, ctx: &mut EvalContext, e: &StackEntry, index: usize) {
        use crate::triggers::{LookBackKind, look_back_kind};
        let Some(source) = e.source else {
            return;
        };
        let present = self.zones.object(source).is_some();
        match &e.kind {
            EntryKind::Activated if present => {
                let later = &e.instructions[index + 1..];
                if has_move(&e.instructions[index], names_source) && !later.is_empty()
                    || can_move_source(&e.instructions[index]) && mentions_source(&later)
                {
                    self.memories
                        .get_mut_or_default(e.id)
                        .set_choice(MOVED_SOURCE, ChoiceValue::Number(1));
                }
            }
            EntryKind::Activated => {
                let ours = self
                    .memories
                    .get(e.id)
                    .is_some_and(|m| m.choice(MOVED_SOURCE).is_some());
                if ours {
                    // What the cost made of the source, else the source itself.
                    let first = self.moved_before_effect(source).unwrap_or(source);
                    note_source_objects(ctx, source, first);
                    let now = self.moves_by_effect(first).0;
                    // An ability that no MOVE of which names the source still has it as it last
                    // existed, until the effect moves the card (CR 113.7a).
                    if (now != first || expects_source(&e.instructions))
                        && let Some(new) = self.public_object(now)
                    {
                        follow_to(ctx, new);
                    }
                }
            }
            EntryKind::Triggered(t) => {
                let left = matches!(
                    t.snapshot.as_ref().map(|a| &a.trigger),
                    Some(Trigger::Event(m))
                        if matches!(
                            m.subject,
                            Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)))
                        ) && matches!(
                            look_back_kind(m),
                            Some(LookBackKind::LeavesBattlefield | LookBackKind::Sacrificed)
                        )
                );
                // CR 400.7f. An Aura finds its own card in the graveyard, if it went there with or
                // after the permanent that it enchanted.
                let host_left = matches!(
                    t.snapshot.as_ref().map(|a| &a.trigger),
                    Some(Trigger::Event(m))
                        if m.subject.as_ref().is_some_and(is_host) && matches!(
                            look_back_kind(m),
                            Some(LookBackKind::LeavesBattlefield | LookBackKind::Sacrificed)
                        )
                );
                let aura_card = (host_left && !present)
                    .then(|| self.public_successor(source))
                    .flatten()
                    .filter(|&id| {
                        let zone = self.zones.object(id).map(|o| o.zone.kind());
                        zone == Some(crate::zones::ZoneKind::Graveyard)
                    });
                if let Some(card) = aura_card {
                    ctx.bindings
                        .insert(AURA_CARD.into(), vec![Referent::Object(card)]);
                }
                // CR 400.7j. What the event that this triggered on made of the source.
                if left && let Some(first) = self.moved_before_effect(source) {
                    note_source_objects(ctx, source, first);
                }
                // The object whose move is the ability's own, once it made one.
                let ours = self
                    .memories
                    .get(e.id)
                    .and_then(|m| match m.choice(MOVED_SOURCE) {
                        Some(ChoiceValue::Number(n)) => u64::try_from(*n).ok(),
                        _ => None,
                    })
                    .map(ObjectId::new);
                let found = match ours {
                    Some(old) => self.public_successor(old),
                    None if present => Some(source),
                    None if left => self.public_successor(source),
                    None => aura_card,
                };
                let Some(found) = found else {
                    return;
                };
                if found != source {
                    ctx.bindings
                        .insert(moved_key(SELF_VAR), vec![Referent::Object(found)]);
                    if ours.is_some() {
                        ctx.bindings
                            .insert(MOVED_BY_ABILITY.into(), vec![Referent::Object(found)]);
                    }
                }
                // Noted only for a later instruction that looks for it, so the state of other
                // abilities keeps its encoding.
                if moves_source(&e.instructions[index])
                    && e.instructions[index + 1..].iter().any(follows_source)
                    && let Ok(id) = i64::try_from(found.get())
                {
                    self.memories
                        .get_mut_or_default(e.id)
                        .set_choice(MOVED_SOURCE, ChoiceValue::Number(id));
                }
            }
            _ => {}
        }
        if matches!(e.kind, EntryKind::Activated)
            && inner(&e.instructions[index])
                .into_iter()
                .any(can_move_source)
        {
            ctx.bindings.insert(FOLLOWS_SOURCE.into(), vec![]);
        }
    }

    /// CR 400.7j. Before an instruction in a body that [`World::follow_source`] marked, finds the
    /// object that the source became when an earlier instruction of the body moved it.
    pub(super) fn follow_source_inside(&self, ctx: &mut EvalContext) {
        if !ctx.bindings.contains_key(FOLLOWS_SOURCE) {
            return;
        }
        if let Some(source) = ctx.source
            && self.zones.object(source).is_none()
        {
            // The cost can have moved it before the effect did.
            let first = match ctx.bindings.get(SOURCE_OBJECTS).map(Vec::as_slice) {
                Some([_, Referent::Object(first)]) => *first,
                _ => source,
            };
            let moved = [source, first].into_iter().find_map(|id| {
                let now = self.moves_by_effect(id).0;
                self.public_object(now).filter(|new| *new != id)
            });
            if let Some(new) = moved {
                follow_to(ctx, new);
            }
        }
    }

    /// CR 712.11a. Puts double-faced cards onto the battlefield with the back face up; any other
    /// card stays where it is.
    pub(super) fn enter_transformed(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let Instruction::Move {
            objects: objects @ ObjectSelectorAST::Ref(_),
            to_zone: Zone::Battlefield,
            ..
        } = i
        else {
            return Err(unsupported("MOVE transformed"));
        };
        let selected = crate::interp::select_objects(self, ctx, objects).map_err(broken)?;
        let old = match selected.items.as_slice() {
            [] => return Ok(()),
            [one] => *one,
            _ => return Err(unsupported("multiple transformed entrants")),
        };
        let Some(card) = self.zones.object(old).map(|o| o.card) else {
            return Ok(());
        };
        let turns = self.defs.get(&card).is_some_and(|d| {
            d.layout == LayoutBehavior::DfcNonmodal
                && d.faces.get(1).is_some_and(|f| {
                    !super::play::has_type(f, "Instant") && !super::play::has_type(f, "Sorcery")
                })
        });
        if !turns {
            return Ok(());
        }
        let mut step = i.clone();
        if let Instruction::Move { transformed, .. } = &mut step {
            *transformed = None;
        }
        let before = self.clone();
        // CR 614.12. The entry reads the face that will be up.
        self.play.back_faces.insert(old);
        self.craft_returns(card);
        let entered = self.assemble_entry(&before, |w| {
            let moved = w.move_action(choices, ctx, &step);
            w.play.back_faces.remove(&old);
            moved?;
            if let Some(new) = w.zones.object_of_card(card) {
                w.play.back_faces.remove(&new);
                if w.permanents.get(new).is_some() {
                    w.show_back(new)?;
                    w.craft_returned(new);
                }
            }
            Ok(())
        });
        self.play.back_faces.remove(&old);
        self.play.links.entry_ended();
        entered?;
        self.place_entry_lore(choices)
    }

    /// Turns the back face of a nonmodal double-faced permanent up without an event.
    pub(super) fn show_back(&mut self, id: ObjectId) -> Result<(), Interrupt> {
        let nonmodal = self
            .zones
            .object(id)
            .and_then(|o| self.defs.get(&o.card))
            .is_some_and(|d| d.layout == LayoutBehavior::DfcNonmodal);
        if nonmodal {
            self.permanents
                .get_mut(id)
                .map_err(|e| failure(format!("{e:?}")))?
                .transformed = true;
        }
        Ok(())
    }

    /// CR 702.151b. An Equipment with reconfigure is not a creature while it is attached to one.
    pub(super) fn sync_reconfigured(&mut self) -> Result<(), Interrupt> {
        let attached: Vec<_> = self
            .permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                !self.play.cost_layers.contains_key(&id)
                    && matches!(
                        self.permanents.attached_to(id),
                        Some(AttachTarget::Permanent(_))
                    )
                    && self.can_reconfigure(id)
            })
            .collect();
        for id in attached {
            let controller = self
                .live_controller(id)
                .ok_or_else(|| failure("missing controller".into()))?;
            self.cost_layer(id, controller, "RECONFIGURE")?;
        }
        Ok(())
    }

    /// CR 301.5c. Only an Equipment with reconfigure can equip a creature while it is one.
    pub(super) fn can_reconfigure(&self, id: ObjectId) -> bool {
        InterpEnv::object(self, id).is_some_and(|o| {
            o.keywords
                .iter()
                .any(|k| k.eq_ignore_ascii_case("RECONFIGURE"))
        })
    }
}
