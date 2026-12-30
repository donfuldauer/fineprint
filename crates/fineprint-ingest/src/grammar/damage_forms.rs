// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sentences that change damage before it is dealt (REQ-ING-005, REQ-EVENT-001, REQ-DSL-009;
//! CR 614.1a, 614.9, 615.5, 615.7, 615.8, 609.7a): preventions, redirections and other amounts, for
//! a while or as long as a permanent has the ability, with what the ability does with the damage.
//!
//! Only a line that the rest of the grammar leaves as residue comes here. [`mark`] puts such a
//! sentence and its follow-ups between two control characters, which printed text never has, and the
//! grammar hands what is between them to [`Targets::damage_rule`]. Every word of a sentence has to
//! be read; otherwise the line stays residue.

use super::replacement::{dealer, quality_of_sources};
use super::selection;
use super::semantic::{Core, Rule, Targets};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::vocab::RulesVocabulary;
use pest::Parser;
use serde_json::{Value, json};

const START: char = '\u{1}';
const END: char = '\u{2}';
/// The id of the ability in a rule effect. A printed ability has the id of its line.
const RULE: &str = "damage";
/// The variable of "a source of your choice".
const PICKED: &str = "$pickedSource";

/// What a sentence of a resolving ability about damage begins with.
const HEADS: [&str; 6] = [
    "prevent all ",
    "prevent the next ",
    "the next time ",
    "each time ",
    "all ",
    "the next ",
];
/// The durations that can come first.
const DURATIONS: [(&str, &str); 2] = [
    ("until end of turn, ", "UNTIL_END_OF_TURN"),
    ("until your next turn, ", "UNTIL_YOUR_NEXT_TURN"),
];
/// What a sentence about the prevented damage begins with.
const SEQUELS: [&str; 6] = [
    "if damage from ",
    "if damage is prevented this way, ",
    "when damage is prevented this way, ",
    "for each 1 damage prevented this way, ",
    "you gain life equal to the damage prevented this way",
    "you gain that much life",
];

/// `text` with marks around every sentence of a resolving ability that changes damage.
pub(super) fn mark(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    let mut found = false;
    while !rest.is_empty() {
        let end = rest.find(". ").map_or(rest.len(), |at| at + 2);
        let end = rest.find('\n').map_or(end, |at| end.min(at + 1));
        let (sentence, mut after) = rest.split_at(end);
        let body = sentence.trim_end_matches([' ', '.', '\n']);
        let Some(at) = head(body) else {
            out.push_str(sentence);
            rest = after;
            continue;
        };
        found = true;
        let mut stop = body.len();
        let sequel = |after: &str| {
            let one = after.split(". ").next().unwrap_or(after);
            SEQUELS.iter().any(|s| after.starts_with(s)) || one.contains(" prevented this way")
        };
        while sequel(after) && rest[stop..].starts_with(". ") {
            let more = after.find(". ").or(after.find('\n')).unwrap_or(after.len());
            let more = after[..more].trim_end_matches('.').len();
            stop = rest.len() - after.len() + more;
            let next = (after.len() - more).min(2);
            after = if after[more..].starts_with(". ") {
                &after[more + next..]
            } else {
                ""
            };
        }
        out.push_str(&rest[..at]);
        out.push(START);
        out.push_str(&rest[at..stop]);
        out.push(END);
        rest = &rest[stop..];
        // What ends the sentence stays outside.
        let tail = rest.len() - rest.trim_start_matches(['.', ' ', '\n']).len();
        out.push_str(&rest[..tail]);
        rest = &rest[tail..];
    }
    found.then_some(out)
}

/// Where a sentence about damage starts in `body`.
fn head(body: &str) -> Option<usize> {
    if !body.contains("damage") || !(body.contains(" would ") || body.contains("damage target ")) {
        return None;
    }
    let mut starts = vec![0];
    for lead in [": ", ", ", "• ", "— ", " and ", ", then "] {
        starts.extend(body.match_indices(lead).map(|(at, _)| at + lead.len()));
    }
    starts.sort_unstable();
    starts.into_iter().find(|&at| {
        let tail = &body[at..];
        let timed = DURATIONS.iter().find_map(|(d, _)| tail.strip_prefix(d));
        HEADS.iter().any(|h| timed.unwrap_or(tail).starts_with(h))
            || (timed.is_some() || tail.contains(" this turn"))
                && timed
                    .unwrap_or(tail)
                    .strip_prefix("if ")
                    .and_then(|t| t.split_once(", "))
                    .is_some_and(|(damage, _)| damage.contains(" would "))
    })
}

/// Whom or what one side of the damage is.
enum Party {
    /// A reference or a group of players, as the subject of an event.
    Named(Value),
    /// A predicate with its zones.
    Group(Value),
}

impl Party {
    fn subject(self) -> Value {
        match self {
            Party::Named(v) | Party::Group(v) => v,
        }
    }
    /// The same as a predicate, for a list of several.
    fn predicate(self) -> Option<Value> {
        Some(match self {
            Party::Named(v) if v == json!({"players":"ALL_PLAYERS"}) => json!({"pred":"IS_PLAYER"}),
            Party::Named(mut v) => {
                let player = matches!(
                    v["ref"].as_str()?,
                    "CONTROLLER" | "EACH_OPPONENT" | "THAT_PLAYER"
                );
                v["pred"] = json!("SAME_AS");
                if player {
                    json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},v]})
                } else {
                    v
                }
            }
            Party::Group(mut v) => {
                v.as_object_mut()?.remove("zones");
                json!({"op":"AND","conditions":[{"pred":"IS_PERMANENT"},v]})
            }
        })
    }
}

/// What the sentence does with the damage.
#[derive(Clone)]
enum Change {
    /// `PREVENT`, with the part that it leaves or prevents.
    Prevent {
        amount: Option<Value>,
        half: Option<&'static str>,
        then: Vec<Value>,
    },
    /// `PREVENT` of everything but this amount.
    Leave(u32),
    /// Any other list of operations.
    Ops(Vec<Value>),
}

/// The damage that a sentence is about.
#[derive(Default)]
struct Scope {
    filters: serde_json::Map<String, Value>,
    /// The filter of what the damage would be dealt to.
    to: Option<Value>,
    /// A source that the player picks: the candidates.
    picked: Option<Value>,
}

fn event_amount() -> Value {
    json!({"MEMORY":"event.amount"})
}

/// Puts `with` in the place of every X.
fn replace_x(v: &mut Value, with: &Value) -> usize {
    match v {
        Value::String(s) if s == "X" => {
            *v = with.clone();
            1
        }
        Value::Array(items) => items.iter_mut().map(|v| replace_x(v, with)).sum(),
        Value::Object(map) => map.values_mut().map(|v| replace_x(v, with)).sum(),
        _ => 0,
    }
}

/// Puts `with` in the place of the target `slot`.
fn replace_target(v: &mut Value, slot: usize, with: &Value) -> usize {
    match v {
        Value::Array(items) => items
            .iter_mut()
            .map(|v| replace_target(v, slot, with))
            .sum(),
        Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == "TARGET")
                && map.get("slot").is_some_and(|n| *n == json!(slot))
            {
                map.remove("slot");
                for (key, value) in with.as_object().into_iter().flatten() {
                    map.insert(key.clone(), value.clone());
                }
                return 1;
            }
            map.values_mut()
                .map(|v| replace_target(v, slot, with))
                .sum()
        }
        _ => 0,
    }
}

/// The target slots that `v` names.
fn targets_in(v: &Value, slots: &mut std::collections::BTreeSet<usize>) {
    match v {
        Value::Array(items) => items.iter().for_each(|v| targets_in(v, slots)),
        Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == "TARGET") {
                slots.extend(
                    map.get("slot")
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok()),
                );
            }
            map.values().for_each(|v| targets_in(v, slots));
        }
        _ => {}
    }
}

/// `text` without its article.
fn noun(text: &str) -> &str {
    ["a ", "an ", "any "]
        .iter()
        .find_map(|a| text.strip_prefix(a))
        .unwrap_or(text)
}

/// "Red", "black and/or white" or "noncreature" of a source.
fn quality_of(text: &str) -> Option<Value> {
    for cut in [" and/or ", " or "] {
        if let Some((a, b)) = text.split_once(cut) {
            return Some(json!({"op":"OR","conditions":[quality_of(a)?,quality_of(b)?]}));
        }
    }
    match text {
        "noncreature" => Some(json!({"op":"NOT","condition":quality_of_sources("creature")?})),
        "land" | "enchantment" | "luminary" => selection::typed_card(text),
        _ => quality_of_sources(text),
    }
}

/// Whether `text` names particular objects or players of the ability.
fn particular(text: &str) -> bool {
    text.contains("target")
        || ["that ", "those ", "the ", "this "]
            .iter()
            .any(|w| text.starts_with(w))
        || matches!(text, "it" | "them")
}

impl Targets {
    /// The instructions of one marked passage.
    pub(super) fn damage_rule(
        &mut self,
        vocab: &RulesVocabulary,
        text: &str,
    ) -> Option<Vec<Value>> {
        let mut sentences = text.trim_matches([START, END]).split(". ");
        let first = sentences.next()?;
        let (first, duration) = if let Some((rest, duration)) = DURATIONS
            .iter()
            .find_map(|(lead, d)| Some((first.strip_prefix(lead)?, *d)))
        {
            (rest.to_owned(), duration)
        } else if first.matches(" this turn").count() == 1 {
            (first.replacen(" this turn", "", 1), "UNTIL_END_OF_TURN")
        } else if first.matches(" this combat").count() == 1 {
            (first.replacen(" this combat", "", 1), "UNTIL_END_OF_COMBAT")
        } else {
            return None;
        };
        if [" this turn", " this combat", " next turn"]
            .iter()
            .any(|w| first.contains(w))
        {
            return None;
        }
        // "Where X is ..." belongs to the number.
        let (first, stated) = match first.split_once(", where x is ") {
            Some((first, value)) => (first.to_owned(), Some(self.stated_value(vocab, value)?)),
            None => (first, None),
        };
        let (first, mut limit) = Self::limit(&first)?;
        if let Some(value) = stated {
            (limit["pool"] == "X").then_some(())?;
            limit["pool"] = value;
        }
        // Each of several objects would have a limit of its own.
        if limit != Value::Null && first.contains(" each ") {
            return None;
        }
        // "To and dealt by" is about two kinds of damage.
        let both = first.contains(" to and dealt by ");
        if both && limit != Value::Null {
            return None;
        }
        let (mut scope, mut change) = self.passage(vocab, &first)?;
        for sentence in sentences {
            let Change::Prevent { then, .. } = &mut change else {
                return None;
            };
            then.extend(self.sequel(vocab, sentence)?);
        }
        let mut effects = Vec::new();
        if both {
            let to = scope.to.clone()?;
            let mut by = Scope::default();
            by.filters.clone_from(&scope.filters);
            by.filters.insert(
                "source".into(),
                Party::Named(to.clone()).predicate().or_else(|| {
                    let mut group = to.clone();
                    group.as_object_mut()?.remove("zones");
                    Some(group)
                })?,
            );
            if to.get("ref").is_none() {
                by.filters.insert("sourceZone".into(), json!("BATTLEFIELD"));
            }
            effects.push(rule_effect(&by, &change, &limit)?);
        }
        let picked = scope.picked.take();
        effects.insert(0, rule_effect(&scope, &change, &limit)?);
        let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":effects,
            "duration":{"kind":duration}});
        Some(vec![match picked {
            // CR 609.7a. The source is picked as the ability resolves.
            Some(candidates) => json!({"op":"CHOOSE_FROM","bind":PICKED,"body":[step],
                "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
                    "candidates":{"SELECTOR":candidates},"min":{"LITERAL":1},"max":{"LITERAL":1}}}),
            None => step,
        }])
    }

    /// Reads "the next N damage" and "the next time". The rest speaks of all of the damage.
    fn limit(text: &str) -> Option<(String, Value)> {
        if let Some(rest) = text.strip_prefix("the next time ") {
            return Some((format!("if {rest}"), json!({"uses":1})));
        }
        for (lead, all) in [("prevent the next ", "prevent all "), ("the next ", "all ")] {
            if let Some(rest) = text.strip_prefix(lead) {
                let (n, rest) = rest.split_once(' ')?;
                let n = if n == "x" {
                    json!("X")
                } else {
                    json!({"LITERAL":super::semantic::quantity(n).filter(|n| *n > 0)?})
                };
                return Some((format!("{all}{rest}"), json!({"pool":n})));
            }
        }
        Some((text.to_owned(), Value::Null))
    }

    /// One sentence without its duration and its limit.
    fn passage(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<(Scope, Change)> {
        let prevent = Change::Prevent {
            amount: None,
            half: None,
            then: vec![],
        };
        if let Some(rest) = text.strip_prefix("prevent all ") {
            let scope = self.passive(rest).or_else(|| self.active(rest))?;
            self.note(&scope);
            return Some((scope, prevent));
        }
        if let Some(rest) = text.strip_prefix("all ") {
            let rest = rest.strip_suffix(" instead")?;
            let (damage, to) = rest.rsplit_once(" is dealt to ")?;
            let scope = self.passive(damage)?;
            let change = self.redirect(to, &scope)?;
            self.note(&scope);
            return Some((scope, Change::Ops(vec![change])));
        }
        let rest = text
            .strip_prefix("if ")
            .or_else(|| text.strip_prefix("each time "))?;
        let cuts: Vec<_> = rest.match_indices(", ").map(|(at, _)| at).collect();
        cuts.into_iter().find_map(|at| {
            let slots = self.slots.len();
            let mut both = || {
                let scope = self.would(&rest[..at])?;
                self.note(&scope);
                let change = self.change(vocab, &rest[at + 2..], &scope)?;
                Some((scope, change))
            };
            let read = both();
            if read.is_none() {
                self.slots.truncate(slots);
            }
            read
        })
    }

    /// The one target that the sentence names is what the next one calls "it".
    fn note(&mut self, scope: &Scope) {
        let mut named = std::collections::BTreeSet::new();
        targets_in(&json!(scope.filters), &mut named);
        targets_in(&json!(scope.to), &mut named);
        self.recent_object = named.iter().next().copied().filter(|&slot| {
            named.len() == 1 && self.slots.get(slot).is_some_and(|s| s["max"] == 1)
        });
        self.recent_permanent = None;
        self.recent_group = None;
        self.recent_player = None;
        self.recent_moved = false;
    }

    /// "Damage that would be dealt to R by S".
    fn passive(&mut self, text: &str) -> Option<Scope> {
        let mut scope = Scope::default();
        let rest = kind_of_damage(text, &mut scope)?.strip_prefix(" that would be dealt")?;
        self.ends(&mut scope, rest)?;
        Some(scope)
    }

    /// "Damage that S would deal to R".
    fn active(&mut self, text: &str) -> Option<Scope> {
        let mut scope = Scope::default();
        let rest = kind_of_damage(text, &mut scope)?.strip_prefix(' ')?;
        let rest = rest.strip_prefix("that ").unwrap_or(rest);
        let (by, to) = rest.split_once(" would deal")?;
        self.source(&mut scope, by)?;
        self.ends(&mut scope, to)?;
        Some(scope)
    }

    /// "S would deal damage to R", "damage would be dealt to R", "R would be dealt damage".
    fn would(&mut self, text: &str) -> Option<Scope> {
        let mut scope = Scope::default();
        if let Some((by, rest)) = text.split_once(" would deal ") {
            let to = kind_of_damage(rest, &mut scope)?;
            self.source(&mut scope, by)?;
            self.ends(&mut scope, to)?;
        } else if let Some((damage, rest)) = text.split_once(" would be dealt") {
            if let Some(rest) = rest.strip_prefix(' ')
                && let Some(by) = kind_of_damage(rest, &mut scope)
            {
                scope.to = Some(self.struck(damage)?.subject());
                self.ends(&mut scope, by)?;
            } else {
                kind_of_damage(damage, &mut scope)?
                    .is_empty()
                    .then_some(())?;
                self.ends(&mut scope, rest)?;
            }
        } else {
            return None;
        }
        Some(scope)
    }

    /// " to R by S", in either order; each part can be absent.
    fn ends(&mut self, scope: &mut Scope, text: &str) -> Option<()> {
        if text.is_empty() {
            return Some(());
        }
        if let Some(who) = text.strip_prefix(" to and dealt by ") {
            scope.to = Some(self.struck(who)?.subject());
            return Some(());
        }
        let (first, rest) = if let Some(rest) = text.strip_prefix(" to ") {
            (" to ", rest)
        } else {
            (" by ", text.strip_prefix(" by ")?)
        };
        let other = if first == " to " { " by " } else { " to " };
        let mut cuts: Vec<_> = rest.match_indices(other).map(|(at, _)| at).collect();
        cuts.push(rest.len());
        cuts.into_iter().find_map(|at| {
            let slots = self.slots.len();
            let tail = rest[at..].strip_prefix(other);
            let (to, by) = if first == " to " {
                (Some(&rest[..at]), tail)
            } else {
                (tail, Some(&rest[..at]))
            };
            let mut read = || {
                if to.is_some() && scope.to.is_some() {
                    return None;
                }
                let party = match to {
                    Some(to) => Some(self.struck(to)?.subject()),
                    None => None,
                };
                if let Some(by) = by {
                    self.source(scope, by)?;
                }
                scope.to = scope.to.take().or(party);
                Some(())
            };
            let done = read();
            if done.is_none() {
                self.slots.truncate(slots);
            }
            done
        })
    }

    /// Whom or what the damage would be dealt to.
    fn struck(&mut self, text: &str) -> Option<Party> {
        let named = |name: &str| Some(Party::Named(json!({"ref":name})));
        match text {
            "you" => return named("CONTROLLER"),
            "~" | "him" | "her" => return named("SELF"),
            "enchanted creature" | "enchanted player" | "enchanted permanent" => {
                return named("ENCHANTED");
            }
            "equipped creature" => return named("EQUIPPED"),
            "an opponent" | "opponent" | "your opponents" | "each opponent" => {
                return named("EACH_OPPONENT");
            }
            "a player" | "players" | "player" | "any player" => {
                return Some(Party::Named(json!({"players":"ALL_PLAYERS"})));
            }
            _ => {}
        }
        if let Some(player) = text.strip_suffix(" or a permanent that player controls") {
            let v = self.struck(player)?.subject();
            v.get("ref")?;
            let mut same = v.clone();
            same["pred"] = json!("SAME_AS");
            let same = json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},same]});
            return Some(Party::Group(json!({"op":"OR","conditions":[same,
                {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
                    {"pred":"CONTROLLED_BY","player":v}]}]})));
        }
        if particular(text) {
            let v = self.reference(text)?;
            v.get("ref")?;
            return Some(Party::Named(v));
        }
        if text.ends_with(" it") || text.contains(" them") {
            return None;
        }
        let group = match text.strip_prefix("another ") {
            Some(rest) => selection::live_filter(rest, true),
            None => selection::live_filter(noun(text), false),
        };
        if let Some(group) = group {
            return Some(Party::Group(group));
        }
        let mut list = text.to_owned();
        for cut in [", or ", ", and ", " and/or ", " and ", " or ", ", "] {
            list = list.replace(cut, "|");
        }
        let parts: Vec<_> = list.split('|').collect();
        if parts.len() < 2 {
            return None;
        }
        let whose = |part: &str| part.ends_with(" control") || part.ends_with(" controls");
        let mut all = Vec::new();
        for part in &parts {
            let party = self.struck(part)?;
            // "Creatures and lands you control": the last words can belong to both.
            if whose(parts.last()?) && !whose(part) && matches!(party, Party::Group(_)) {
                return None;
            }
            all.push(party.predicate()?);
        }
        Some(Party::Group(json!({"op":"OR","conditions":all})))
    }

    /// Reads the source `text` of the damage into the filters.
    fn source(&mut self, scope: &mut Scope, text: &str) -> Option<()> {
        let add = |scope: &mut Scope, filter: Value| {
            let both = match scope.filters.remove("source") {
                Some(old) => json!({"op":"AND","conditions":[old,filter]}),
                None => filter,
            };
            scope.filters.insert("source".into(), both);
        };
        let same = |v: &Value| {
            let mut v = v.clone();
            v["pred"] = json!("SAME_AS");
            v
        };
        if let Some((head, tail)) = text.split_once(" of your choice") {
            let kind = noun(head);
            let mut all = Vec::new();
            let zones = if let Some(quality) = kind.strip_suffix("source") {
                if !quality.is_empty() {
                    all.push(quality_of(quality.trim())?);
                }
                json!(["BATTLEFIELD", "STACK", "COMMAND"])
            } else {
                let mut group = selection::live_filter(&format!("{kind}{tail}"), false)?;
                let zones = group.as_object_mut()?.remove("zones")?;
                scope.picked = Some(with_zones(group, &zones)?);
                add(scope, json!({"pred":"SAME_AS","ref":"BOUND","var":PICKED}));
                return Some(());
            };
            match tail {
                "" => {}
                " of the chosen color" => {
                    all.push(json!({"pred":"HAS_COLOR","value":{"textToken":"chosenColor"}}));
                }
                _ => return None,
            }
            let pred = match all.len() {
                0 => json!({"pred":"IS_CARD_OR_TOKEN"}),
                1 => all.remove(0),
                _ => json!({"op":"AND","conditions":all}),
            };
            scope.picked = Some(with_zones(pred, &zones)?);
            add(scope, json!({"pred":"SAME_AS","ref":"BOUND","var":PICKED}));
            return Some(());
        }
        if matches!(text, "a source" | "sources" | "any source") {
            return Some(());
        }
        if text == "him" || text == "her" {
            add(scope, json!({"pred":"SAME_AS","ref":"SELF"}));
            return Some(());
        }
        if particular(text) {
            // A player is no source of damage.
            if ["player", "opponent"].iter().any(|w| text.ends_with(w)) {
                return None;
            }
            let v = self.reference(text)?;
            v.get("ref")?;
            add(scope, same(&v));
            return Some(());
        }
        // One kind of source: the reading of a printed ability.
        let one = text
            .strip_prefix("any ")
            .map_or_else(|| text.to_owned(), |rest| format!("a {rest}"));
        if let Some(pair) = Core::parse(Rule::damage_dealer, &one)
            .ok()
            .and_then(|mut p| p.next())
            && pair.as_str() == one
        {
            for (key, value) in dealer(pair)?.as_object()? {
                if key == "source" {
                    add(scope, value.clone());
                } else {
                    scope.filters.insert(key.clone(), value.clone());
                }
            }
            return Some(());
        }
        let (kind, whose) = [
            (" you control", Some(selection::controlled("CONTROLLER"))),
            (
                " you don't control",
                Some(json!({"op":"NOT","condition":selection::controlled("CONTROLLER")})),
            ),
            (
                " your opponents control",
                Some(selection::controlled("EACH_OPPONENT")),
            ),
            (
                " an opponent controls",
                Some(selection::controlled("EACH_OPPONENT")),
            ),
        ]
        .into_iter()
        .find_map(|(words, who)| Some((text.strip_suffix(words)?, who)))
        .unwrap_or((text, None));
        let singular = noun(kind);
        if singular == "source" || singular == "sources" {
            add(scope, whose?);
            return Some(());
        }
        if let Some(quality) = singular
            .strip_suffix(" source")
            .or_else(|| singular.strip_suffix(" sources"))
        {
            add(scope, quality_of(quality)?);
            if let Some(whose) = whose {
                add(scope, whose);
            }
            return Some(());
        }
        if text.ends_with(" it") || text.contains("spell") || text.contains("source") {
            return None;
        }
        let group = |text: &str| {
            let mut group = selection::live_filter(noun(text), false)?;
            group.as_object_mut()?.remove("zones");
            Some(group)
        };
        let group = match (group(text), text.split_once(" and ")) {
            (Some(one), _) => one,
            (None, Some((a, b))) if !text.contains("control") => {
                json!({"op":"OR","conditions":[group(a)?,group(b)?]})
            }
            _ => return None,
        };
        scope
            .filters
            .insert("sourceZone".into(), json!("BATTLEFIELD"));
        add(scope, group);
        Some(())
    }

    /// CR 614.9. "[That damage] is dealt to Z instead."
    fn redirect(&mut self, to: &str, scope: &Scope) -> Option<Value> {
        // The one object that the damage comes from, or else the one that it would be dealt to.
        let source = scope
            .filters
            .get("source")
            .filter(|s| s["pred"] == "SAME_AS")
            .map(|s| {
                let mut one = s.clone();
                if let Some(map) = one.as_object_mut() {
                    map.remove("pred");
                }
                one
            });
        let struck = scope.to.clone().filter(|t| {
            t["ref"]
                .as_str()
                .is_some_and(|r| !matches!(r, "CONTROLLER" | "EACH_OPPONENT"))
        });
        let of = |who: &str, of: Option<Value>| Some(json!({"ref":who,"of":of?}));
        let to = match to {
            "its controller" => of("CONTROLLER_OF", source.or(struck))?,
            "its owner" => of("OWNER_OF", source.or(struck))?,
            "that source's controller" | "that spell's controller" => of("CONTROLLER_OF", source)?,
            _ => match self.struck(to)? {
                Party::Named(v) if v.get("ref").is_some() => v,
                _ => return None,
            },
        };
        let recipient = match to["ref"].as_str()? {
            // It is dealt there anyway.
            name if scope
                .to
                .as_ref()
                .is_some_and(|t| t["ref"] == name && *t == to) =>
            {
                return None;
            }
            name @ ("SELF" | "CONTROLLER" | "EQUIPPED" | "ENCHANTED") => json!(name),
            "EACH_OPPONENT" => return None,
            _ => {
                let mut v = to;
                v["pred"] = json!("SAME_AS");
                v
            }
        };
        Some(json!({"op":"MODIFY_EVENT","set":{"recipient":recipient}}))
    }

    /// What happens to the damage.
    fn change(&mut self, vocab: &RulesVocabulary, text: &str, scope: &Scope) -> Option<Change> {
        let to = scope.to.as_ref();
        let plain = |amount, half| Change::Prevent {
            amount,
            half,
            then: vec![],
        };
        // "Prevented, rounded up" leaves the other half.
        match text {
            "prevent that damage" => return Some(plain(None, None)),
            "prevent half that damage, rounded up" => return Some(plain(None, Some("DOWN"))),
            "prevent half that damage, rounded down" => return Some(plain(None, Some("UP"))),
            _ => {}
        }
        if let Some(n) = text
            .strip_prefix("prevent all but ")
            .and_then(|t| t.strip_suffix(" of that damage"))
        {
            let n = super::semantic::quantity(n).filter(|n| *n > 0)?;
            return Some(Change::Leave(n));
        }
        if let Some(n) = text
            .strip_prefix("prevent ")
            .and_then(|t| t.strip_suffix(" of that damage"))
        {
            let n = super::semantic::quantity(n).filter(|n| *n > 0)?;
            return Some(plain(Some(json!({"LITERAL":n})), None));
        }
        if let Some(rest) = text.strip_prefix("prevent that damage") {
            let (rest, reflexive) = if let Some(rest) = rest.strip_prefix(" and ") {
                (rest, false)
            } else if let Some(rest) = rest.strip_prefix(". when damage is prevented this way, ") {
                (rest, true)
            } else {
                (rest.strip_prefix(". ").or(rest.strip_prefix(", "))?, false)
            };
            if rest.contains(" for each 1 damage prevented this way") {
                return Some(Change::Prevent {
                    amount: None,
                    half: None,
                    then: self.sequel(vocab, rest)?,
                });
            }
            let then = if reflexive {
                self.reflexive_with_amount(vocab, rest)?
            } else {
                self.with_amount(vocab, rest, to)?
            };
            return Some(Change::Prevent {
                amount: None,
                half: None,
                then,
            });
        }
        let healed = text.replace(" instead", "");
        let healed = healed.strip_prefix("instead ").unwrap_or(&healed);
        if let Some(who) = healed
            .strip_prefix("that damage is dealt, but all other damage already dealt to ")
            .and_then(|t| t.strip_suffix(" is healed"))
        {
            return (text.contains("instead") && matches!(who, "it" | "him" | "her" | "~")).then(
                || {
                    Change::Ops(vec![
                        json!({"op":"MODIFY_EVENT","set":{"healEarlier":true}}),
                    ])
                },
            );
        }
        // Everything else happens "instead".
        let body = text
            .strip_prefix("instead ")
            .or_else(|| text.strip_suffix(" instead"))
            .map(str::to_owned)
            .or_else(|| {
                let (a, b) = text.split_once(" instead to that ")?;
                Some(format!("{a} to that {b}"))
            })?;
        if let Some(to) = [
            "that damage is dealt to ",
            "that source deals that damage to ",
            "it deals that damage to ",
        ]
        .iter()
        .find_map(|lead| body.strip_prefix(lead))
        {
            return Some(Change::Ops(vec![self.redirect(to, scope)?]));
        }
        if let Some(amount) = ["it deals ", "that source deals ", "that creature deals "]
            .iter()
            .find_map(|lead| body.strip_prefix(lead))
        {
            return Some(Change::Ops(vec![self.amount(vocab, amount, scope)?]));
        }
        let steps = self.with_amount(vocab, &body, to)?;
        Some(Change::Ops(vec![
            json!({"op":"INSTEAD","instructions":steps}),
        ]))
    }

    /// CR 614.1a. "Double that damage", "that much damage plus 2".
    fn amount(&mut self, vocab: &RulesVocabulary, text: &str, scope: &Scope) -> Option<Value> {
        // It can name what the damage is dealt to again.
        let text = match scope.to.as_ref().and_then(|t| t["ref"].as_str()) {
            Some("CONTROLLER") => text.strip_suffix(" to you").unwrap_or(text),
            Some("SELF") => text.strip_suffix(" to ~").unwrap_or(text),
            _ => text,
        };
        let text = match text.split_once(" to that ") {
            Some((amount, who))
                if who.split(' ').all(|w| {
                    matches!(
                        w,
                        "permanent" | "player" | "creature" | "luminary" | "opponent" | "or"
                    )
                }) =>
            {
                // A player isn't "that creature", and an object isn't "that player".
                let player = who.contains("player") || who.contains("opponent");
                let object = who
                    .split(' ')
                    .any(|w| matches!(w, "permanent" | "creature" | "luminary"));
                let to = scope.to.as_ref().unwrap_or(&Value::Null);
                if to.get("players").is_some() && object
                    || to.get("zones").is_some() && player && !to.to_string().contains("IS_PLAYER")
                {
                    return None;
                }
                amount
            }
            Some(_) => return None,
            None => text,
        };
        for (words, n) in [
            ("double ", 2),
            ("twice ", 2),
            ("triple ", 3),
            ("three times ", 3),
        ] {
            if text.strip_prefix(words).is_some_and(|rest| {
                matches!(rest, "that damage" | "that much damage" | "that much")
            }) {
                return Some(json!({"op":"MODIFY_EVENT","set":{"multiply":n}}));
            }
        }
        let more = text
            .strip_prefix("that much damage plus ")
            .or_else(|| text.strip_prefix("that much plus "))?;
        if let Some(n) = super::semantic::quantity(more) {
            return (n > 0).then(|| json!({"op":"MODIFY_EVENT","set":{"add":n}}));
        }
        let value = more
            .strip_prefix("an amount of damage equal to ")
            .or_else(|| more.strip_prefix("x, where x is "))?;
        let add = self.stated_value(vocab, value)?;
        Some(json!({"op":"CHANGE_AMOUNT","add":add}))
    }

    /// Instructions that speak of the damage as "that much", and of what it would have been dealt
    /// to, `to`, as "it", "that player" or "that creature".
    fn with_amount(
        &mut self,
        vocab: &RulesVocabulary,
        text: &str,
        to: Option<&Value>,
    ) -> Option<Vec<Value>> {
        let mut line = text.to_owned();
        if line.contains(" x ") || line.contains("this turn") {
            return None;
        }
        for (words, x) in [
            (
                "equal to the damage prevented this way",
                "equal to that much",
            ),
            (
                "exile that many cards from the top of your library",
                "exile the top x cards of your library",
            ),
            (
                "exile cards from the top of your library equal to that much",
                "exile the top x cards of your library",
            ),
            ("cards equal to that much", "x cards"),
            ("that much", "x"),
            ("that many", "x"),
        ] {
            line = line.replace(words, x);
        }
        if let Some(name) = to
            .and_then(|t| t.get("ref")?.as_str())
            .and_then(|r| match r {
                "SELF" => Some("~"),
                "EQUIPPED" => Some("equipped creature"),
                "ENCHANTED" => Some("enchanted creature"),
                _ => None,
            })
        {
            for lead in [" on ", " from ", "sacrifice ", "exile ", "destroy "] {
                line = line.replace(&format!("{lead}it "), &format!("{lead}{name} "));
                if let Some(head) = line.strip_suffix(&format!("{lead}it")) {
                    line = format!("{head}{lead}{name}");
                }
            }
        }
        for what in ["life", "damage"] {
            line = line
                .replace(
                    &format!("gain {what} equal to x"),
                    &format!("gain x {what}"),
                )
                .replace(&format!("{what} equal to x"), &format!("x {what}"));
        }
        // Things that only the event knows stand in for a target of their own.
        let slot = self.slots.len();
        let open = to.is_some_and(|t| t.get("ref").is_none());
        let mut stand_in = None;
        for (words, target, reference) in [
            (
                "that source's controller",
                "target player",
                json!({"ref":"CONTROLLER_OF","of":{"ref":"BOUND","var":"$damageSource"}}),
            ),
            (
                "the source's controller",
                "target player",
                json!({"ref":"CONTROLLER_OF","of":{"ref":"BOUND","var":"$damageSource"}}),
            ),
            (
                "that player",
                "target player",
                json!({"ref":"BOUND","var":"$damageRecipient"}),
            ),
            (
                "that creature",
                "target creature",
                json!({"ref":"BOUND","var":"$damageRecipient"}),
            ),
        ] {
            let of_event = words.contains("source") || (open && slot == 0);
            if of_event && line.contains(words) {
                if stand_in.is_some() || line.matches(words).count() != 1 {
                    return None;
                }
                line = line.replace(words, target);
                stand_in = Some(reference);
            }
        }
        let steps = self.piece(vocab, &line);
        let mut steps = steps?;
        if let Some(reference) = stand_in {
            if self.slots.len() != slot + 1 {
                return None;
            }
            self.slots.pop();
            let named: usize = steps
                .iter_mut()
                .map(|s| replace_target(s, slot, &reference))
                .sum();
            (named > 0).then_some(())?;
        }
        let amount = event_amount();
        let read: usize = steps.iter_mut().map(|s| replace_x(s, &amount)).sum();
        // An amount that the text names has to arrive in the instructions.
        let asks = ["that much", "that many", "prevented this way"]
            .iter()
            .any(|w| text.contains(w));
        (read > 0 || !asks).then_some(steps)
    }

    /// CR 603.12. "When damage is prevented this way, ..."
    fn reflexive_with_amount(&self, vocab: &RulesVocabulary, text: &str) -> Option<Vec<Value>> {
        let mut inner = Targets {
            spell: self.spell,
            ..Targets::default()
        };
        let steps = inner.with_amount(vocab, text, None)?;
        let mut trigger = json!({"op":"REFLEXIVE_TRIGGER","effect":steps,"ifActionTaken":[
            {"op":"REMEMBER","key":"clause.happened","into":"MEMORY","value":{"LITERAL":1}}]});
        if !inner.slots.is_empty() {
            trigger["targets"] = json!(inner.slots);
        }
        Some(vec![trigger])
    }

    /// A sentence about the damage that the passage prevented.
    fn sequel(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<Vec<Value>> {
        if let Some(rest) = text.strip_prefix("when damage is prevented this way, ") {
            return self.reflexive_with_amount(vocab, rest);
        }
        // "If damage from a red source is prevented this way" asks about the source.
        if let Some(rest) = text.strip_prefix("if damage from ")
            && let Some((source, body)) = rest.split_once(" is prevented this way, ")
        {
            let quality = noun(source).strip_suffix(" source")?;
            let steps = self.with_amount(vocab, body, None)?;
            let of_kind = json!({"zones":["BATTLEFIELD","STACK","COMMAND"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"BOUND","var":"$damageSource"},quality_of(quality)?]});
            return Some(vec![json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                "lhs":{"COUNT":of_kind},"rhs":{"LITERAL":1}},"then":steps})]);
        }
        let each = text
            .strip_prefix("for each 1 damage prevented this way, ")
            .or_else(|| text.strip_suffix(" for each 1 damage prevented this way"));
        if let Some(one) = each {
            let before = self.slots.len();
            let mut step = self.single(vocab, one)?;
            if self.slots.len() != before {
                return None;
            }
            // One event for all of it, where the instruction has a number.
            if matches!(
                step["op"].as_str()?,
                "PUT_COUNTERS" | "CREATE_TOKEN" | "DRAW" | "MILL"
            ) && step["count"] == json!({"LITERAL":1})
            {
                step["count"] = event_amount();
                return Some(vec![step]);
            }
            return Some(vec![
                json!({"op":"REPEAT","times":event_amount(),"body":[step]}),
            ]);
        }
        let line = text
            .strip_prefix("if damage is prevented this way, ")
            .unwrap_or(text);
        let steps = self.with_amount(vocab, line, None)?;
        // Every sequel reads the amount, so that it depends on what was prevented.
        json!(steps)
            .to_string()
            .contains("event.amount")
            .then_some(steps)
    }
}

/// `pred` as a selector over `zones`.
fn with_zones(mut pred: Value, zones: &Value) -> Option<Value> {
    pred.as_object_mut()?.insert("zones".into(), zones.clone());
    Some(pred)
}

/// Reads "combat damage", "noncombat damage" or "damage" and gives the rest.
fn kind_of_damage<'t>(text: &'t str, scope: &mut Scope) -> Option<&'t str> {
    let rest = if let Some(rest) = text.strip_prefix("combat ") {
        scope.filters.insert("combat".into(), json!(true));
        rest
    } else if let Some(rest) = text.strip_prefix("noncombat ") {
        scope.filters.insert("combat".into(), json!(false));
        rest
    } else {
        text
    };
    rest.strip_prefix("damage")
}

/// The `match` and the `replaceWith` of the ability.
fn parts(scope: &Scope, change: &Change) -> Option<(Value, Value)> {
    let mut filters = scope.filters.clone();
    let ops = match change {
        Change::Ops(ops) => ops.clone(),
        Change::Leave(n) => {
            filters.insert("leaveDamage".into(), json!(n));
            vec![json!({"op":"PREVENT"})]
        }
        Change::Prevent { amount, half, then } => {
            let mut prevent = json!({"op":"PREVENT"});
            if let Some(n) = amount {
                prevent["amount"] = n.clone();
            }
            if let Some(rounded) = half {
                filters.insert("leaveHalf".into(), json!(rounded));
            }
            let mut ops = vec![prevent];
            if !then.is_empty() {
                ops.push(json!({"op":"INSTEAD","instructions":then}));
            }
            ops
        }
    };
    let to = scope.to.clone().unwrap_or_else(
        || json!({"op":"OR","conditions":[{"pred":"IS_PLAYER"},{"pred":"IS_PERMANENT"}]}),
    );
    let mut matcher = json!({"event":"DAMAGE_DEALT","affected":to});
    if !filters.is_empty() {
        matcher["filters"] = Value::Object(filters);
    }
    Some((matcher, json!(ops)))
}

/// Whether `v` is the ability of a rule about damage. Its amount is that of the damage; everything
/// else in it is what the surrounding ability names.
pub(super) fn is_rule(v: &Value) -> bool {
    v["abilityId"] == RULE && v["kind"] == "REPLACEMENT"
}

/// The rule effect of a resolved ability.
fn rule_effect(scope: &Scope, change: &Change, limit: &Value) -> Option<Value> {
    let (matcher, ops) = parts(scope, change)?;
    let mut effect = json!({"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
        "abilityId":RULE,"textSpan":[0,0],"match":matcher,"replaceWith":ops}});
    for (key, value) in limit.as_object().into_iter().flatten() {
        effect[key] = value.clone();
    }
    Some(effect)
}

/// A printed ability that changes damage as long as its source has it.
pub(super) fn printed(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    anchor: Option<&str>,
    text: &str,
) -> Option<AbilityAST> {
    let text = text.strip_suffix('.').unwrap_or(text);
    if !text.contains("damage") || !text.contains(" would ") {
        return None;
    }
    let mut ability = json!({"kind":"REPLACEMENT","abilityId":id,"textSpan":[span.0,span.1]});
    if let Some(word) = anchor {
        ability["abilityWord"] = json!(word);
    }
    let text = if let Some(rest) = text.strip_prefix("as long as ") {
        let (test, rest) = rest.split_once(", ")?;
        let test = Core::parse(Rule::condition, test)
            .ok()?
            .next()
            .filter(|p| p.as_str() == test)?;
        ability["condition"] = super::trigger::condition(test)?;
        rest
    } else {
        text
    };
    let timeless = text.replace(" that entered this turn", "");
    if [
        " this turn",
        " this combat",
        "next turn",
        "until ",
        "target",
        " chosen ",
    ]
    .iter()
    .any(|w| timeless.contains(w))
        && !text.contains(". when damage is prevented this way, ")
    {
        return None;
    }
    let mut targets = Targets::default();
    // "While you're the monarch" is a condition of the ability.
    let gated;
    let text = if let Some((head, tail)) = text.split_once(" while ")
        && let Some((test, rest)) = tail.split_once(", ")
        && head.starts_with("if ")
        && !head.contains(", ")
    {
        let test = Core::parse(Rule::condition, test)
            .ok()?
            .next()
            .filter(|p| p.as_str() == test)?;
        if ability.get("condition").is_some() || test.as_str().starts_with("it ") {
            return None;
        }
        ability["condition"] = super::trigger::condition(test)?;
        gated = format!("{head}, {rest}");
        gated.as_str()
    } else {
        text
    };
    let (scope, change) = targets.passage(vocab, text)?;
    if !targets.slots.is_empty() || scope.picked.is_some() || text.contains(" to and dealt by ") {
        return None;
    }
    let (matcher, ops) = parts(&scope, &change)?;
    ability["match"] = matcher;
    ability["replaceWith"] = ops;
    serde_json::from_value(ability).ok()
}
