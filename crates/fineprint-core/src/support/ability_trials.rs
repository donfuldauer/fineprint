// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolves every activated and every triggered ability of a definition once (REQ-ING-008,
//! REQ-ING-010a; CR 602.2, 603.3). The trial of a card casts it and resolves only the spell, so
//! without this an ability that can never resolve would register without a fault, on a land above all.
//!
//! The targets, modes and effect of the ability become the script of a synthetic spell, which gets
//! its targets and helpers as any spell of the smoke test does. Before it resolves, it becomes an
//! ability of a synthetic object with the characteristics of the card, in a zone where the ability
//! functions. So the costs are paid, and the conditions of a trigger are taken for granted. X is 1,
//! memory is empty, an object that is attached to something has a creature to be attached to, and the
//! event of a trigger is synthetic: its subject is an object that the matcher describes.
//!
//! Only a definition error is a fault. An ability for which the trial finds no legal target isn't
//! judged. One that needs something that only play knows ([`stands_alone`]) is judged by the errors
//! that no state of a match could avoid ([`Judge`]).
use super::{Plan, Wanted, check_face_with, placement, plan_face, target};
use crate::zones::ZoneKind;
use fineprint_dsl::ability::{
    AbilityBase, CostAST, EventSubject, ModeSetAST, SpellAbilityAST, TargetSlotAST, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, Zone};
use fineprint_dsl::mana::ManaCostDSL;
use fineprint_dsl::text::TextTokenStream;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The object that has the ability.
pub(super) struct Source {
    pub(super) definition: CardDefinitionDSL,
    pub(super) zone: ZoneKind,
    pub(super) setup: Setup,
}

/// What the match gives to an ability apart from its script.
#[derive(Clone, Debug, Default)]
pub(crate) struct Setup {
    /// What the object is attached to, if the ability names that. For an ability that functions
    /// in another zone, a permanent.
    pub(crate) host: Option<CardDefinitionDSL>,
    /// The ability and its event, if it is triggered.
    pub(crate) event: Option<TrialEvent>,
}

/// The event of the trial of a triggered ability.
#[derive(Clone, Debug)]
pub(crate) struct TrialEvent {
    pub(crate) ability: TriggeredAbilityAST,
    /// The subject of the event and whether an opponent controls it. `None` is the object that has
    /// the ability.
    pub(crate) subject: Option<(CardDefinitionDSL, bool)>,
}

impl TrialEvent {
    fn of(a: &TriggeredAbilityAST, d: &CardDefinitionDSL, text: &TextTokenStream) -> Option<Self> {
        let selector = match &a.trigger {
            Trigger::Event(m) => m.subject.as_ref(),
            Trigger::PhaseStep { .. } | Trigger::State(_) | Trigger::StateEach { .. } => None,
        };
        let subject = match selector {
            Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))) => None,
            Some(EventSubject::Object(selector)) => {
                let mut wanted = Wanted::of(selector, text).unwrap_or_default();
                if wanted.types.is_empty() {
                    wanted.types.push("Creature");
                }
                let opposing = wanted.opposing;
                Some((wanted.off_board(d, true).ok()?, opposing))
            }
            Some(EventSubject::Players(_)) | None => {
                let mut wanted = Wanted::default();
                wanted.types.push("Creature");
                Some((wanted.off_board(d, true).ok()?, false))
            }
        };
        Some(TrialEvent {
            ability: a.clone(),
            subject,
        })
    }
}

/// The parts of an activated or triggered ability that its resolution uses.
struct Script<'a> {
    base: &'a AbilityBase,
    targets: &'a Option<Vec<TargetSlotAST>>,
    modes: &'a Option<ModeSetAST>,
    effect: &'a Vec<Instruction>,
}

impl<'a> Script<'a> {
    fn of(a: &'a AbilityAST) -> Option<Self> {
        let (base, targets, modes, effect) = match a {
            AbilityAST::Activated(a) => (&a.base, &a.targets, &a.modes, &a.effect),
            AbilityAST::Triggered(a) => (&a.base, &a.targets, &a.modes, &a.effect),
            _ => return None,
        };
        Some(Script {
            base,
            targets,
            modes,
            effect,
        })
    }

    /// The same as a spell ability without what belongs to costs and to the announcement of a trigger.
    fn spell(&self) -> SpellAbilityAST {
        let mut modes = self.modes.clone();
        if let Some(set) = &mut modes {
            set.once_per = None;
            set.random = None;
            for mode in &mut set.modes {
                mode.cost = None;
            }
        }
        SpellAbilityAST {
            base: AbilityBase::new(self.base.ability_id.clone()),
            targets: self.targets.clone(),
            modes,
            effect: self.effect.clone(),
        }
    }

    /// Where the trial puts the object of the ability, if the ability can resolve from there.
    fn zone(&self, d: &CardDefinitionDSL) -> Option<ZoneKind> {
        let first = self.base.functions_in.as_ref().and_then(|z| z.first());
        let zone = match first {
            None => placement(d).unwrap_or(ZoneKind::Battlefield),
            Some(Zone::Battlefield) => ZoneKind::Battlefield,
            Some(Zone::Graveyard) => ZoneKind::Graveyard,
            Some(Zone::Hand) => ZoneKind::Hand,
            Some(Zone::Library) => ZoneKind::Library,
            Some(Zone::Exile) => ZoneKind::Exile,
            Some(Zone::Command) => ZoneKind::Command,
            Some(Zone::Stack) => ZoneKind::Stack,
            Some(Zone::Ante | Zone::OutsideGame) => return None,
        };
        // CR 304.4, 307.4.
        let spell = d.faces.first().is_some_and(|f| {
            f.card_types
                .iter()
                .any(|t| t == "Instant" || t == "Sorcery")
        });
        (zone != ZoneKind::Battlefield || !spell).then_some(zone)
    }
}

/// Whether the trial knows everything that `script` names. Its event, its attached object and its X
/// are synthetic, and it has no payment, no link and no value from the match, so a part that reads one
/// of them could fail only here. Natives read such values by their own rules.
fn stands_alone(script: &Value) -> bool {
    const KNOWN: [&str; 8] = [
        "SELF",
        "CONTROLLER",
        "OWNER",
        "ACTIVE_PLAYER",
        "EACH_OPPONENT",
        "TARGET",
        "CONTROLLER_OF",
        "OWNER_OF",
    ];
    let mut read = BTreeSet::new();
    let mut bound = BTreeSet::new();
    let mut todo = vec![script];
    while let Some(v) = todo.pop() {
        match v {
            Value::Object(map) => {
                for (key, v) in map {
                    match (key.as_str(), v) {
                        ("MEMORY", _) => return false,
                        ("ref", Value::String(name)) if !KNOWN.contains(&name.as_str()) => {
                            return false;
                        }
                        ("op", Value::String(name)) if name == "NATIVE_EFFECT" => return false,
                        ("var" | "chosen", Value::String(name)) => {
                            read.insert(name);
                        }
                        (_, Value::String(name)) if name == "X" => return false,
                        (_, Value::String(name)) => {
                            bound.insert(name);
                        }
                        _ => todo.push(v),
                    }
                }
            }
            Value::Array(items) => todo.extend(items),
            Value::String(name) if name == "X" => return false,
            _ => {}
        }
    }
    read.is_subset(&bound)
}

/// The variables that the engine itself gives to an effect.
const GIVEN: [&str; 20] = [
    "$cascade",
    "$champion",
    "$cumulative",
    "$echoController",
    "$effectRecipient",
    "$entryX",
    "$eventAmount",
    "$eventPlayer",
    "$exploit",
    "$it",
    "$libraryBatch",
    "$libraryMatched",
    "$libraryOther",
    "$newlyMoved",
    "$stepEnchanted",
    "$stepPlayer",
    "$storm",
    "$triggerSubject",
    "$v",
    "$who",
];

/// What paying `cost` does to an object whose qualities the ability can read.
fn paid_verb(cost: &CostAST) -> Option<&'static str> {
    match cost {
        CostAST::Sacrifice { .. } => Some("sacrificed"),
        CostAST::Discard { .. } => Some("discarded"),
        CostAST::TapObjects { .. } => Some("tapped"),
        CostAST::ExileFromZone { .. } => Some("exiled"),
        CostAST::ExileToGraveyard { .. } => Some("exiled"),
        CostAST::ReturnToHand { .. } => Some("returned"),
        CostAST::Grouped { cost, .. } => paid_verb(cost),
        CostAST::Behold { exile: false, .. } => Some("beheld"),
        CostAST::RemoveCounters { .. } => Some("countersRemoved"),
        CostAST::RevealMany { .. } => Some("revealed"),
        CostAST::Mill { .. } => Some("milled"),
        CostAST::RollDie { .. } => Some("rolled"),
        _ => None,
    }
}

/// Tells an error of the definition from one of the trial.
struct Judge {
    /// The trial lacks something, so only an error that no state of a match avoids counts.
    lenient: bool,
    /// The variables that a part of the ability binds.
    bound: BTreeSet<String>,
    /// What the costs of the ability do to an object, as in `cost.object.sacrificed.power`. The
    /// payment stores the qualities of that object (CR 608.2h), and the trial pays nothing.
    paid: BTreeSet<&'static str>,
}

impl Judge {
    fn of(a: &AbilityAST, zone: ZoneKind, script: &Value) -> Judge {
        // CR 605.3b, 605.4a. A mana ability doesn't use the stack, and play reads its production in a
        // way of its own. No spell with an ability on the stack is among the entries there.
        let lenient = a.base().is_mana_ability == Some(true)
            || zone == ZoneKind::Stack
            || !stands_alone(script);
        let mut bound = BTreeSet::new();
        let root = serde_json::to_value(a).unwrap_or_default();
        let mut todo = vec![("", &root)];
        while let Some((key, v)) = todo.pop() {
            match v {
                Value::Object(map) => {
                    // The names that an event and a delayed trigger capture are members.
                    bound.extend(map.keys().filter(|k| k.starts_with('$')).cloned());
                    todo.extend(map.iter().map(|(k, v)| (k.as_str(), v)));
                }
                Value::Array(items) => todo.extend(items.iter().map(|v| (key, v))),
                Value::String(name) if name.starts_with('$') && key != "var" => {
                    bound.insert(name.clone());
                }
                _ => {}
            }
        }
        let paid = match a {
            AbilityAST::Activated(a) => a.cost.iter().filter_map(paid_verb).collect(),
            _ => BTreeSet::new(),
        };
        if paid.contains("sacrificed") {
            bound.insert("$costSacrificed".into());
            bound.insert("$costSacrificedBefore".into());
            bound.insert("$costSacrificedAttachments".into());
            bound.insert("$costSacrificedAll".into());
        }
        if paid.contains("tapped") {
            bound.insert("$costTapped".into());
            bound.insert("$costTappedAll".into());
            bound.insert("$costTapped1".into());
            bound.insert("$costTapped2".into());
        }
        if paid.contains("beheld") {
            bound.insert("$costBeheld".into());
        }
        if paid.contains("exiled") {
            bound.insert("$costExiled".into());
            bound.insert("$costExiledBefore".into());
            bound.insert("$costExiledAll".into());
        }
        Judge {
            lenient,
            bound,
            paid,
        }
    }

    /// Whether `why` is about a quality of an object that the costs of the ability take.
    fn paid_with(&self, why: &str) -> bool {
        why.split_once("cost.object.")
            .and_then(|(_, key)| key.split(|c: char| !c.is_ascii_alphanumeric()).next())
            .is_some_and(|verb| self.paid.contains(verb))
    }

    /// The name of the variable that `why` says is unbound.
    fn unbound(why: &str) -> Option<&str> {
        let rest = why
            .split_once("unbound variable ")
            .or_else(|| why.split_once("UnboundVariable(\""))?
            .1;
        let end = rest
            .char_indices()
            .find(|(i, c)| !(c.is_ascii_alphanumeric() || *c == '_' || (*i == 0 && *c == '$')))
            .map_or(rest.len(), |(i, _)| i);
        rest.get(..end)
    }

    /// Whether the definition error `why` would also stop the ability in play.
    fn blames(&self, why: &str) -> bool {
        /// Errors about the form of the definition, which no state changes.
        const FORM: [&str; 6] = [
            "malformed parameter of a native effect",
            "unknown text token",
            "UnknownTextToken(",
            "` must be ",
            "unknown predefined token",
            "invalid token: ",
        ];
        // What else is registered decides, before this card or after it, so it is no fault of the
        // definition. Play leaves the instruction out and says so.
        if why.contains("unknown token definition") {
            return false;
        }
        // CR 205.3d, 707.9. The copied object decides whether an added subtype fits, and the
        // trial copies only one.
        if why.contains("corresponds to none of the card types")
            && why.contains("instruction=CREATE_COPY_TOKEN")
        {
            return false;
        }
        if !self.lenient {
            return true;
        }
        match Self::unbound(why) {
            Some("cost") => !self.paid_with(why),
            Some(name) => !self.bound.contains(name) && !GIVEN.contains(&name),
            None => FORM.iter().any(|form| why.contains(form)),
        }
    }
}

/// Whether `v` names the object that the source is attached to.
fn names_host(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.iter().any(|(k, v)| {
            (k == "ref"
                && v.as_str()
                    .is_some_and(|r| matches!(r, "EQUIPPED" | "ENCHANTED" | "ATTACHED_TO")))
                || (k == "var" && v == "$stepEnchanted")
                || names_host(v)
        }),
        Value::Array(items) => items.iter().any(names_host),
        _ => false,
    }
}

/// The trial of one ability: the spell that has its script, and its object.
fn trial_of(
    d: &CardDefinitionDSL,
    face: usize,
    a: &AbilityAST,
    script: &Script<'_>,
) -> Option<(Plan, CardDefinitionDSL, Source, Judge)> {
    let zone = script.zone(d)?;
    let spell = AbilityAST::Spell(script.spell());
    let written = serde_json::to_value(&spell).ok()?;
    let judge = Judge::of(a, zone, &written);
    // The other abilities have trials of their own.
    let mut bare = d.clone();
    for f in &mut bare.faces {
        f.abilities.clear();
    }
    let mut card = target(&bare, "Sorcery").ok()?;
    card.card_def_id.push_str("-ability");
    let front = card.faces.first_mut()?;
    front.mana_cost = Some(ManaCostDSL::parse("{0}").ok()?);
    // A selector or a value of the ability can name a word of its text.
    let text = &d.faces.get(face)?.text;
    front.text = text.clone();
    front.abilities.push(spell);
    let plan = plan_face(&card, 0).ok()?;
    let definition = bare;
    // An empty battlefield would hide the errors of a selector of permanents. The object that has
    // the ability is a permanent only if the ability functions there.
    let host = (zone != ZoneKind::Battlefield || names_host(&written))
        .then(|| target(&definition, "Creature").ok())
        .flatten();
    let event = match a {
        AbilityAST::Triggered(a) => TrialEvent::of(a, &definition, text),
        _ => None,
    };
    let source = Source {
        definition,
        zone,
        setup: Setup { host, event },
    };
    Some((plan, card, source, judge))
}

/// REQ-ING-008, REQ-ING-010a. The first activated or triggered ability of `d`, on any face, whose
/// definition play can't carry out when it resolves.
pub(super) fn check(
    d: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    for (face, f) in d.faces.iter().enumerate() {
        for a in &f.abilities {
            // CR 702.178a, 702.186b. The trial takes the condition of the grant for granted.
            let granted = match a {
                AbilityAST::Keyword(k) => {
                    let params = serde_json::to_value(&k.params).unwrap_or_default();
                    crate::api::conditional_ability(&k.keyword, Some(&params))
                }
                _ => None,
            };
            let own = granted.as_ref().unwrap_or(a);
            let Some(script) = Script::of(own) else {
                continue;
            };
            let Some((mut plan, card, source, judge)) = trial_of(d, face, own, &script) else {
                continue;
            };
            // A trial that can't be set up says nothing about the ability.
            let fault = check_face_with(&card, 0, &mut plan, false, catalog, Some(&source));
            if let Ok(Some(why)) = fault
                && judge.blames(&why)
            {
                let id = &a.base().ability_id;
                return Err(format!("{id}: {} ability {id}: {why}", a.kind()));
            }
        }
    }
    Ok(())
}
