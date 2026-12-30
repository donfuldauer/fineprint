// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Distinguish choosing an effect from successfully paying an optional cost,
//! and targets chosen on announcement from those chosen for a later trigger.
use super::{
    activated,
    semantic::{Rule, Targets, possible},
    trigger,
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// CR 601.2c, 608.2d. A word chosen on resolution cannot select an
/// announced target or be read outside its lexical scope. Entry choices
/// use the separate persistent store. Never conflate the two.
pub(super) fn scoped_words(ast: &[fineprint_dsl::ability::AbilityAST], original: &str) -> bool {
    fn visit(node: &Value, active: Option<&str>) -> bool {
        match node {
            Value::Object(fields) => {
                if let Some(word) = node["chosen"].as_str().filter(|x| x.starts_with("$chosen")) {
                    return Some(word) == active;
                }
                let nested = if node["op"] == "CHOOSE_FROM"
                    && node["bind"]
                        .as_str()
                        .is_some_and(|x| x.starts_with("$chosen"))
                {
                    node["bind"].as_str()
                } else {
                    active
                };
                fields
                    .iter()
                    .all(|(key, v)| visit(v, if key == "body" { nested } else { active }))
            }
            Value::Array(children) => children.iter().all(|v| visit(v, active)),
            _ => true,
        }
    }
    let lower = original.to_ascii_lowercase();
    !(lower.contains("chosen")
        || lower.contains(" of that type")
        || lower.contains(" of that color"))
        || serde_json::to_value(ast).is_ok_and(|node| visit(&node, None))
}

/// CR 115.10, 608.2d. The chosen player is bound only while the
/// nested instructions resolve, never as a target of the ability.
pub(super) fn choose_player(bind: &str, opponent: bool, random: bool, body: Vec<Value>) -> Value {
    let candidates = if opponent {
        json!({"ref":"EACH_OPPONENT"})
    } else {
        json!({"players":"ALL_PLAYERS"})
    };
    let mut choice = json!({"kind":"PLAYER","chooser":{"ref":"CONTROLLER"},"candidates":{"PLAYERS":candidates},
        "min":{"LITERAL":1},"max":{"LITERAL":1}});
    if random {
        choice["random"] = json!(true);
    }
    json!({"op":"CHOOSE_FROM","choice":choice,"bind":bind,"body":body})
}

// CR 601.2c, 702.33. A reference to an already announced target in
// the replacement keeps that target active in both cost branches.
fn uses_target(value: &Value, slot: &Value) -> bool {
    match value {
        Value::Array(a) => a.iter().any(|item| uses_target(item, slot)),
        Value::Object(m) => {
            (value["ref"] == "TARGET" && value["slot"] == *slot)
                || m.values().any(|child| uses_target(child, slot))
        }
        _ => false,
    }
}

fn valid_entry_noun(source: &str, text: &str) -> bool {
    for noun in ["creature", "artifact"] {
        if (text.starts_with(&format!("that {noun}")) || text.starts_with(&format!("the {noun}")))
            && !source.split_whitespace().any(|w| w == noun)
        {
            return false;
        }
    }
    true
}

/// CR 608.2c. Group the two instructions so the amount is local to
/// this resolution and cannot be supplied by a preceding unrelated event.
fn measured_pair(
    targets: &mut Targets,
    vocab: &RulesVocabulary,
    primary: Vec<Value>,
    follow: Pair<'_, Rule>,
) -> Option<Value> {
    let [action] = primary.as_slice() else {
        return None;
    };
    let step = if action["op"] == "CHOOSE_FROM" {
        let [only] = action["body"].as_array()?.as_slice() else {
            return None;
        };
        only
    } else {
        action
    };
    let op = step["op"].as_str()?;
    let text = follow.as_str();
    let mut parts = follow.into_inner().peekable();
    let factor = parts.next_if(|p| matches!(p.as_rule(), Rule::quantity | Rule::number));
    let before = parts.next_if(|p| p.as_rule() == Rule::measured_count);
    let result = parts.next()?;
    let effect = before.or_else(|| parts.next());
    let mut extra = None;
    let key = match result.as_rule() {
        Rule::measured_redraw if op == "DISCARD" && step["player"]["ref"] == "CONTROLLER" => {
            if let Some(amount) = result.into_inner().next() {
                extra = Some(super::semantic::literal(amount)?);
            }
            "resolution.action.discarded.card".to_owned()
        }
        Rule::lost_amount if op == "LOSE_LIFE" => "resolution.lifeLostThisWay".to_owned(),
        Rule::dealt_amount
            if matches!(op, "DEAL_DAMAGE" | "DEAL_DAMAGE_GROUP" | "FIGHT" | "BITE") =>
        {
            "resolution.action.damage".to_owned()
        }
        Rule::measured_item => {
            let mut fields = result.into_inner();
            let noun = fields.next()?.as_str();
            let verb = fields.next()?.as_str();
            let card = noun.ends_with("card");
            let permanent = matches!(noun, "creature" | "land" | "artifact" | "permanent");
            let supported = match verb {
                "destroyed" => op == "DESTROY" && permanent,
                "sacrificed" => op == "SACRIFICE" && permanent,
                "discarded" => op == "DISCARD" && card,
                "milled" => op == "MILL" && card,
                "exiled" => op == "MOVE" && step["toZone"] == "EXILE" && (card || permanent),
                "tapped" | "untapped" => {
                    op == "TAP_OR_UNTAP"
                        && step["action"] == if verb == "tapped" { "TAP" } else { "UNTAP" }
                        && permanent
                }
                "removed" => op == "REMOVE_COUNTERS" && noun == "counter",
                "created" => {
                    matches!(
                        op,
                        "CREATE_TOKEN" | "CREATE_COPY_TOKEN" | "CREATE_PREDEFINED_TOKEN"
                    ) && noun == "token"
                }
                _ => false,
            };
            if !supported {
                return None;
            }
            format!("resolution.action.{verb}.{}", noun.replace(' ', "_"))
        }
        _ => return None,
    };
    let mut amount = json!({"MEMORY":key});
    if let Some(factor) = factor {
        let scale = super::semantic::literal(factor)?;
        if scale != json!({"LITERAL":1}) {
            amount = json!({"MATH":{"op":"MUL","lhs":scale,"rhs":amount}});
        }
    }
    if let Some(n) = extra {
        amount = json!({"MATH":{"op":"ADD","lhs":n,"rhs":amount}});
    }
    let consequence = if let Some(body) = effect {
        let mut step = targets.instruction(vocab, body.into_inner().next()?)?;
        let field = match step["op"].as_str()? {
            "CREATE_TOKEN" | "CREATE_PREDEFINED_TOKEN" | "PUT_COUNTERS" | "DRAW" => "count",
            "DEAL_DAMAGE" | "GAIN_LIFE" | "LOSE_LIFE" => "amount",
            _ => return None,
        };
        let scale = step[field].take();
        scale["LITERAL"].as_i64()?;
        if scale["LITERAL"] != 1 {
            amount = json!({"MATH":{"op":"MUL","lhs":scale,"rhs":amount}});
        }
        step[field] = amount;
        step
    } else if text.starts_with("draw ") {
        json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":amount})
    } else {
        let action = if text.starts_with("you gain ") {
            "GAIN_LIFE"
        } else {
            "LOSE_LIFE"
        };
        json!({"op":action,"player":{"ref":"CONTROLLER"},"amount":amount})
    };
    Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[action,consequence]}))
}

// CR 601.2b–c, 702.174m. Only additional payments already
// announced can make a spell target conditional. Resolution-time
// checks retain all normal target requirements.
fn announced_branch(condition: &str) -> Option<(&'static str, &'static str)> {
    match condition {
        "~ was kicked" => Some(("KICKED", "NOT_KICKED")),
        "~ was bargained" => Some(("BARGAINED", "NOT_BARGAINED")),
        "~ was cast using teamwork" => Some(("TEAMWORK", "NOT_TEAMWORK")),
        "the gift was promised" => Some(("GIFT", "NOT_GIFT")),
        "the gift wasn't promised" => Some(("NOT_GIFT", "GIFT")),
        _ => None,
    }
}

impl Targets {
    // CR 700.4. A particular target is marked even if the damage
    // was prevented. "Dealt damage this way" is a different condition.
    fn exile_on_death(
        &mut self,
        vocab: &RulesVocabulary,
        first: Pair<'_, Rule>,
        guard: &str,
    ) -> Option<Value> {
        if let Some(subject) = guard
            .strip_prefix("if a ")
            .and_then(|text| text.split_once(" dealt damage this way"))
        {
            let action = match subject.0 {
                "creature" => "EXILE_IF_CREATURE_DIES",
                "permanent" => "EXILE_IF_DIES",
                _ => return None,
            };
            let mut body = self.sequence(vocab, first)?;
            if body.len() != 1
                || !matches!(
                    body[0]["op"].as_str(),
                    Some("DEAL_DAMAGE" | "DEAL_DAMAGE_GROUP" | "FIGHT" | "BITE")
                )
            {
                return None;
            }
            body.push(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"ZONE_RULE","action":action,"objects":{"ref":"BOUND","var":"$damaged"}}]}));
            return Some(json!({"op":"FOLLOW_DAMAGE","bind":"$damaged","body":body}));
        }
        let subject = guard.strip_prefix("if that ")?.split_once(" would die")?.0;
        let action = first.clone().into_inner().next()?;
        if !matches!(action.as_rule(), Rule::damage | Rule::pump) {
            return None;
        }
        let target = if action.as_rule() == Rule::damage {
            first.as_str().split_once(" to target ")?.1
        } else {
            first
                .as_str()
                .strip_prefix("target ")?
                .split_once(" gets ")?
                .0
        };
        if target != subject && !(subject == "creature" && target.ends_with(" creature")) {
            return None;
        }
        let index = self.slots.len();
        let mut body = self.sequence(vocab, first)?;
        if self.slots.len() != index + 1 || self.slots[index]["max"] != 1 {
            return None;
        }
        body.push(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_DIES","objects":{"ref":"TARGET","slot":index}}]}));
        Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}))
    }

    /// CR 400.7h, 111.2. A targeted card gets a new identity as it enters.
    /// A creation instruction can produce extra tokens under replacement.
    /// Keep the actual set until it is captured by a grant or delayed action.
    fn remember_entry(
        &mut self,
        vocab: &RulesVocabulary,
        first: Pair<'_, Rule>,
        out: &mut Vec<Value>,
    ) -> Option<(Value, bool)> {
        let offset = first.as_span().start();
        let token = first.as_rule() == Rule::token;
        let plural = token
            && (first.as_str().starts_with("for each ")
                || first
                    .clone()
                    .into_inner()
                    .any(|p| p.as_rule() == Rule::multiplier)
                || first
                    .as_str()
                    .split_once(" token")
                    .is_some_and(|(_, tail)| tail.starts_with('s')));
        if first.as_rule() == Rule::blink {
            let mut steps = self.blink(vocab, first)?;
            let mut back = steps.pop()?;
            let original = &steps.first()?["objects"];
            if back["op"] != "MOVE"
                || back["toZone"] != "BATTLEFIELD"
                || !matches!(original["ref"].as_str()?, "SELF" | "TARGET" | "BOUND")
            {
                return None;
            }
            if original["ref"] == "TARGET"
                && self
                    .slots
                    .get(usize::try_from(original["slot"].as_u64()?).ok()?)?["max"]
                    != 1
            {
                return None;
            }
            // CR 400.7j. The return creates a second new incarnation.
            // Track the actual battlefield entrant, including replacement.
            let key = format!("action.entered.{offset}");
            let from_exile = back["objects"].take();
            let entered = json!({"ref":"REMEMBERED","key":key});
            back["objects"] = entered.clone();
            out.append(&mut steps);
            out.push(json!({"op":"REMEMBER","into":"MEMORY","key":key,"objects":from_exile}));
            out.push(back);
            return Some((entered, false));
        }
        let mut op = if first.as_rule() == Rule::hand_action {
            let mut ops = self.hand_action(vocab, first)?;
            if ops.len() != 1 {
                return None;
            }
            ops.pop()?
        } else {
            self.instruction(vocab, first)?
        };
        if op["op"] == "MOVE" && op["toZone"] == "BATTLEFIELD" && op.get("choice").is_some() {
            // Preserve the visibility of the original choice, then remember
            // only the chosen card through its change of zone.
            let mut choice = op.as_object_mut()?.remove("choice")?;
            if choice["max"]["LITERAL"] != 1 {
                return None;
            }
            choice["candidates"] = json!({"SELECTOR":op["objects"]});
            let key = format!("action.entered.{offset}");
            let objects = json!({"ref":"REMEMBERED","key":key});
            op["objects"] = objects.clone();
            out.push(json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$incoming",
                "body":[{"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"ref":"BOUND","var":"$incoming"}},op]}));
            return Some((objects, false));
        }
        let key = if token {
            let key = format!("action.created.{offset}");
            if op["op"] == "CREATE_PREDEFINED_TOKEN" {
                op = super::tokens::predefined(vocab, op["kind"].as_str()?, false, &op["count"])?;
            }
            let map = match op["op"].as_str()? {
                "CREATE_COPY_TOKEN" => "except",
                "CREATE_TOKEN" if op.get("controller").is_none() => "modifiers",
                _ => return None,
            };
            op[map]["rememberAs"] = json!(key);
            key
        } else {
            if op["op"] != "MOVE" || op["toZone"] != "BATTLEFIELD" || op.get("choice").is_some() {
                return None;
            }
            let key = format!("action.entered.{offset}");
            let objects = op["objects"].take();
            if objects["ref"] == "TARGET" {
                let index = usize::try_from(objects["slot"].as_u64()?).ok()?;
                if self.slots.get(index)?["max"] != 1 {
                    return None;
                }
            } else if !matches!(objects["ref"].as_str()?, "SELF" | "BOUND") {
                return None;
            }
            out.push(json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":objects}));
            op["objects"] = json!({"ref":"REMEMBERED","key":key});
            key
        };
        out.push(op);
        Some((json!({"ref":"REMEMBERED","key":key}), plural))
    }

    // CR 706.3. Roll tables resolve the one interval containing the
    // modified total. Earlier rows cannot provide later antecedents.
    pub(super) fn trial(&mut self, vocab: &RulesVocabulary, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner().peekable();
        let selected = if let Some(choice) = parts.next_if(|p| p.as_rule() == Rule::trial_setup) {
            let noun = choice.into_inner().next()?.as_str();
            if !noun.split_whitespace().any(|s| s == "creature") || noun.contains(" or ") {
                return None;
            }
            let slot = self.slots.len();
            self.reference(noun)?;
            Some(slot)
        } else {
            None
        };
        let procedure = parts.next()?;
        let coin = procedure.as_rule() == Rule::trial_coin;
        let mut trial = json!({"op":"RANDOM_TRIAL","player":{"ref":"CONTROLLER"},"action":if coin{"FLIP_COIN"}else{"ROLL_DIE"}});
        if !coin {
            let n = super::semantic::quantity(procedure.into_inner().next()?.as_str())?;
            if n == 0 {
                return None;
            }
            trial["sides"] = json!(n);
        }
        if let Some(modifier) = parts.next_if(|p| p.as_rule() == Rule::trial_modifier) {
            trial["modifier"] = self.expression(modifier.into_inner().next()?, None)?;
        }
        let Some(branch) = parts.next() else {
            return selected.is_none().then_some(trial);
        };
        let immediate = self.immediate_subject;
        let mut lower = |body: Pair<'_, Rule>| {
            self.recent_object = selected;
            self.recent_permanent = None;
            self.recent_group = None;
            self.recent_player = None;
            self.recent_moved = false;
            self.immediate_subject = immediate && selected.is_none();
            // CR 706.3. The result is private to this roll's effects.
            // A subsequent instruction or delayed ability cannot read it.
            let direct = body.as_rule() == Rule::trial_follow
                || (body.as_rule() == Rule::consequence
                    && !coin
                    && body.clone().into_inner().all(|part| {
                        matches!(
                            part.as_rule(),
                            Rule::life
                                | Rule::damage
                                | Rule::draw
                                | Rule::put
                                | Rule::token
                                | Rule::computed
                        )
                    }));
            let prior = std::mem::replace(&mut self.trial_value, direct);
            let steps = self.sequence(vocab, body);
            self.trial_value = prior;
            steps
        };
        let result = json!({"MEMORY":"trial.result"});
        if branch.as_rule() == Rule::trial_follow {
            trial["body"] = json!(lower(branch)?);
        } else if branch.as_rule() == Rule::trial_table {
            let mut expected = 1u64;
            let mut steps = vec![];
            for row in branch.into_inner() {
                let mut cells = row.into_inner();
                let interval = cells.next()?.as_str().replace(['—', '–'], "-");
                let (start, end) = if let Some((lo, hi)) = interval.split_once('-') {
                    (lo.parse().ok()?, hi.parse().ok()?)
                } else if let Some(lo) = interval
                    .strip_suffix('+')
                    .or_else(|| interval.strip_suffix(" or more"))
                    .or_else(|| interval.strip_suffix(" or higher"))
                {
                    (lo.parse().ok()?, u64::MAX)
                } else if let Some(hi) = interval.strip_suffix(" or less") {
                    (1, hi.parse().ok()?)
                } else {
                    let n = interval.parse().ok()?;
                    (n, n)
                };
                if start != expected || start > end || expected == u64::MAX {
                    return None;
                }
                let condition = if start == end {
                    trigger::compare(result.clone(), &start.to_string())?
                } else if end == u64::MAX {
                    trigger::compare(result.clone(), &format!("{start} or more"))?
                } else if interval.ends_with(" or less") {
                    trigger::compare(result.clone(), &interval)?
                } else {
                    let lo = trigger::compare(result.clone(), &format!("{start} or more"))?;
                    let hi = trigger::compare(result.clone(), &format!("{end} or less"))?;
                    json!({"op":"AND","conditions":[lo,hi]})
                };
                expected = end.saturating_add(1);
                let body = lower(cells.next()?)?;
                steps.push(json!({"op":"IF","cond":condition,"then":body}));
            }
            if expected <= trial["sides"].as_u64()?
                || trial.get("modifier").is_some() && expected != u64::MAX
            {
                return None;
            }
            trial["body"] = json!(steps);
        } else {
            let mut paths = branch.into_inner().peekable();
            let first = paths.next()?.as_str();
            let expected = if coin {
                if first == "win the flip" { "1" } else { "0" }
            } else {
                first
            };
            let cond = trigger::compare(result, expected)?;
            let yes = lower(paths.next()?)?;
            let mut gate = json!({"op":"IF","cond":cond,"then":yes});
            if let Some(second) = paths.next_if(|p| p.as_rule() == Rule::trial_outcome)
                && second.as_str() == first
            {
                return None;
            }
            if let Some(no) = paths.next() {
                gate["else"] = json!(lower(no)?);
            }
            trial["body"] = json!([gate]);
        }
        if let Some(slot) = selected {
            fn used(value: &Value, slot: usize) -> bool {
                match value {
                    Value::Object(map) => {
                        value["ref"] == "TARGET" && value["slot"] == slot
                            || map.values().any(|v| used(v, slot))
                    }
                    Value::Array(items) => items.iter().any(|v| used(v, slot)),
                    _ => false,
                }
            }
            if !used(&trial, slot) {
                return None;
            }
        }
        Some(trial)
    }

    /// CR 115.3, 601.2c. Keep the ordinary group operation and require
    /// the announcement to partition its targets by opponent.
    pub(super) fn opponent_action(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        use pest::Parser;
        let text = pair.as_str().strip_prefix("for each opponent, ")?;
        let optional = text.contains("up to one target ");
        let prefix = if optional {
            "up to one target "
        } else {
            "target "
        };
        let body = text
            .replacen(prefix, "any number of target ", 1)
            .replacen(" that player controls", " an opponent controls", 1)
            .replace(" to its owner's hand", " to their owners' hands");
        let action = super::semantic::Core::parse(Rule::instructions, &body)
            .ok()?
            .next()?;
        if action.as_str() != body {
            return None;
        }
        let start = self.slots.len();
        let result = self.sequence(vocab, action)?;
        if self.slots.len() != start + 1 || self.slots[start]["max"] != u32::MAX {
            return None;
        }
        self.slots[start]["perOpponent"] = json!(true);
        self.slots[start]["min"] = json!(u32::from(!optional));
        Some(result)
    }

    // CR 603.7b. "Next" is a single occurrence. "Whenever" with
    // an explicit duration repeats until that duration expires.
    pub(super) fn turn_schedule(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        use pest::Parser;
        let text = pair
            .as_str()
            .strip_prefix("choose target creature. ")
            .unwrap_or(pair.as_str());
        let boundary = match text.split_once(", ")?.0 {
            "until end of combat" => Some("UNTIL_END_OF_COMBAT"),
            "until your next turn" => Some("UNTIL_YOUR_NEXT_TURN"),
            "until the end of your next turn" => Some("UNTIL_END_OF_YOUR_NEXT_TURN"),
            _ => None,
        };
        let mut parts = pair.into_inner().peekable();
        let choose = parts
            .next_if(|p| p.as_rule() == Rule::scheduled_choice)
            .is_some();
        let head = parts.next()?.as_str();
        let body = parts.next()?;
        let (timing, clause) = head.split_once(' ')?;
        let subject = ["target creature", "that creature", "it"]
            .into_iter()
            .find(|s| {
                clause.strip_prefix(*s).is_some_and(|tail| {
                    [" deals ", " attacks", " blocks", " becomes ", " dies"]
                        .iter()
                        .any(|w| tail.starts_with(w))
                })
            });
        if choose && !matches!(subject, Some("it" | "that creature")) {
            return None;
        }
        let header = if let Some(noun) = subject {
            format!("{timing} a creature{}, ", clause.strip_prefix(noun)?)
        } else if let Some(tail) = head.strip_prefix("when you next ") {
            format!("when you {tail}, ")
        } else {
            format!("{head}, ")
        };
        let parsed = super::semantic::Core::parse(Rule::trigger, &header)
            .ok()?
            .next()?;
        if parsed.as_str() != header
            || head.contains('~')
                && !head.starts_with("whenever ~ deals ")
                && !head.ends_with(" damage to ~")
            || head.contains("enchanted ")
            || head.contains("equipped ")
        {
            return None;
        }
        let mut nested = Targets {
            event: true,
            immediate_subject: trigger::immediate_subject(&parsed),
            ..Default::default()
        };
        let mut envelope = json!({});
        trigger::apply(parsed, &mut envelope)?;
        if envelope["functionsIn"] != json!(["BATTLEFIELD"])
            || envelope.get("interveningIf").is_some()
            || envelope["trigger"]["mode"] != "EVENT"
        {
            return None;
        }
        let event = &envelope["trigger"]["event"];
        if !matches!(
            event["kind"].as_str()?,
            "CAST"
                | "ENTERS"
                | "TAPPED"
                | "UNTAPPED"
                | "ATTACKS"
                | "BLOCKS"
                | "BECOMES_BLOCKED"
                | "DIES"
                | "DRAWN"
                | "LIFE_GAINED"
                | "LIFE_LOST"
                | "DAMAGE_DEALT"
                | "SPECIAL_ACTION_TAKEN"
                | "ACTIVATED"
                | "DISCARDED"
                | "COUNTERS_PUT"
                | "COUNTERS_REMOVED"
        ) || event["filters"].get("ofChoice").is_some()
        {
            return None;
        }
        nested.event_dies = event["kind"] == "DIES";
        let text = format!("{header}{}", body.as_str());
        envelope["effect"] = if body.as_rule() == Rule::cast_entry {
            json!([trigger::cast_entry(body, &mut envelope)?])
        } else {
            json!(nested.sequence(vocab, body)?)
        };
        trigger::finish(&mut envelope, &text)?;
        // Confine references to the future event to this scope. Never
        // resolve them against the event which created this instruction.
        fn local(v: &mut Value) {
            match v {
                Value::Array(a) => a.iter_mut().for_each(local),
                Value::Object(m) => m.values_mut().for_each(local),
                Value::String(s) if s == "$triggerSubject" => *s = "$scheduledObject".into(),
                Value::String(s) if s == "$eventPlayer" => *s = "$scheduledPlayer".into(),
                _ => {}
            }
        }
        local(&mut envelope);
        let mut instruction = json!({"op":"CREATE_DELAYED_TRIGGER","thisTurn":true,
            "oneShot":head.starts_with("when "),"trigger":envelope["trigger"],"effect":envelope["effect"]});
        if let Some(kind) = boundary {
            instruction.as_object_mut()?.remove("thisTurn");
            instruction["duration"] = json!({"kind":kind});
        }
        if let Some(noun) = subject {
            // CR 603.7c. A target or named object is fixed by the creating
            // spell. Subsequent changes of type or control do not unbind it.
            let captured = self.reference(if choose { "target creature" } else { noun })?;
            instruction["captures"] = json!({"$dealer":captured});
            instruction["trigger"]["event"]["subject"] = json!({"ref":"BOUND","var":"$dealer"});
        }
        if !nested.slots.is_empty() {
            instruction["targets"] = json!(nested.slots);
        }
        Some(instruction)
    }

    pub(super) fn death_schedule(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        fn creature_filter(value: &Value) -> bool {
            value["pred"] == "IS_CREATURE"
                || value["op"] == "AND"
                    && value["conditions"]
                        .as_array()
                        .is_some_and(|xs| xs.iter().any(creature_filter))
        }
        let mut fields = pair.into_inner();
        let first = fields.next()?;
        let (choice, scope) = if first.as_rule() == Rule::death_choice {
            (
                Some(first.into_inner().next()?.as_str()),
                fields.next()?.as_str(),
            )
        } else {
            (None, first.as_str())
        };
        let mut delayed = json!({"op":"CREATE_DELAYED_TRIGGER","thisTurn":true,"oneShot":!scope.starts_with("whenever "),
            "trigger":{"mode":"EVENT","event":{"kind":"DIES"}}});
        let subject = if scope.starts_with("whenever ") {
            if choice.is_some() {
                return None;
            }
            let creature = json!({"pred":"IS_CREATURE"});
            if scope.ends_with("control") || scope.ends_with("controls") {
                let actor = if scope.ends_with("controls") {
                    "EACH_OPPONENT"
                } else {
                    "CONTROLLER"
                };
                json!({"op":"AND","conditions":[creature,{"pred":"CONTROLLED_BY","player":{"ref":actor}}]})
            } else {
                creature
            }
        } else {
            let object = if let Some(target) = choice {
                if !matches!(scope, "when that creature" | "when it") {
                    return None;
                }
                self.reference(target)?
            } else {
                match scope {
                    "when target creature other than ~" => {
                        self.reference("another target creature")?
                    }
                    "when target creature" => self.reference("target creature")?,
                    "when ~" => json!({"ref":"SELF"}),
                    "when that creature" | "when it"
                        if self.recent_object.is_some() && !self.recent_moved =>
                    {
                        self.reference("it")?
                    }
                    _ => return None,
                }
            };
            if object["ref"] == "TARGET" {
                let slot = self
                    .slots
                    .get(usize::try_from(object["slot"].as_u64()?).ok()?)?;
                if slot["max"] != 1 || !creature_filter(&slot["selector"]) {
                    return None;
                }
            }
            delayed["captures"] = json!({"$victim":object});
            json!({"ref":"BOUND","var":"$victim"})
        };
        delayed["trigger"]["event"]["subject"] = subject;
        let body = fields.next()?;
        let text = format!("whenever a creature dies, {}", body.as_str());
        let mut nested = Targets {
            event: true,
            immediate_subject: true,
            event_dies: true,
            ..Default::default()
        };
        let effects = nested.sequence(vocab, body)?;
        let mut envelope =
            json!({"kind":"TRIGGERED","trigger":delayed["trigger"],"effect":effects});
        trigger::finish(&mut envelope, &text)?;
        // Rebind local event variables so the outer trigger cannot
        // capture the inner object's identity, even in another mode.
        fn local(value: &mut Value, old: &mut bool) {
            match value {
                Value::Array(xs) => {
                    for x in xs {
                        local(x, old)
                    }
                }
                Value::Object(_)
                    if value["ref"] == "CONTROLLER_OF"
                        && value["of"]["var"] == "$triggerSubject" =>
                {
                    value["of"]["var"] = json!("$dying");
                    *old = true;
                }
                Value::Object(map) => {
                    for child in map.values_mut() {
                        local(child, old)
                    }
                }
                Value::String(s) if s == "$triggerSubject" => *s = "$deadCard".into(),
                _ => {}
            }
        }
        let mut old = false;
        local(&mut envelope, &mut old);
        if old {
            envelope["trigger"]["event"]["bind"]["object"] = json!("$dying");
        }
        delayed["trigger"] = envelope["trigger"].take();
        delayed["effect"] = envelope["effect"].take();
        if !nested.slots.is_empty() {
            delayed["targets"] = json!(nested.slots);
        }
        Some(delayed)
    }

    /// CR 603.7b-c, 701.21. Each resolution owns a distinct capture
    /// even for a repeated activation.
    pub(super) fn scheduled(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner().peekable();
        let mut result = vec![];
        if let Some(deferred) = parts.next_if(|p| p.as_rule() == Rule::postponed_return) {
            let mut pieces = deferred.into_inner();
            let mut action = self.instruction(vocab, pieces.next()?)?;
            let when = super::trigger::delay(pieces.next()?.as_str())?;
            let origin = action["objects"].take();
            if !self.event || origin["var"] != "$triggerSubject" {
                return None;
            }
            action["objects"] = json!({"ref":"BOUND","var":"$scheduledReturning"});
            return Some(vec![
                json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"trigger":when,
                "captures":{"$scheduledReturning":origin},"effect":[action]}),
            ]);
        }
        let mut source_noun = None;
        let entry = if let Some(first) = parts.next_if(|p| {
            matches!(
                p.as_rule(),
                Rule::token | Rule::yard_move | Rule::reentry | Rule::blink | Rule::hand_action
            )
        }) {
            let token = first.as_rule() == Rule::token;
            source_noun = Some(first.as_str());
            let (objects, plural) = self.remember_entry(vocab, first, &mut result)?;
            if let Some(next) = parts.next_if(|p| p.as_rule() == Rule::entry_followup) {
                if plural || token || parts.peek().is_some() {
                    return None;
                }
                let mut rest = next.into_inner().peekable();
                let mut same = objects.clone();
                same["pred"] = json!("SAME_AS");
                let mut conditions = vec![same];
                if let Some(guard) = rest.next_if(|p| p.as_rule() == Rule::entry_guard) {
                    let mut filter =
                        super::selection::live_filter(guard.into_inner().next()?.as_str(), false)?;
                    filter.as_object_mut()?.remove("zones");
                    conditions.push(filter);
                }
                let step = rest.next()?;
                if !valid_entry_noun(source_noun?, step.as_str()) {
                    return None;
                }
                let then = if step.as_rule() == Rule::entry_repeat {
                    let action = json!({"op":"EXPLORE","objects":objects});
                    vec![action.clone(), action]
                } else {
                    let old = self.declared_object.replace(objects);
                    let op = self.instruction(vocab, step)?;
                    self.declared_object = old;
                    vec![op]
                };
                // The referenced card might have been exiled instead.
                // Only its new battlefield incarnation can satisfy the test.
                let selector = if conditions.len() == 1 {
                    let mut selector = conditions.pop()?;
                    selector["zones"] = json!(["BATTLEFIELD"]);
                    selector
                } else {
                    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions})
                };
                result.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT",
                    "lhs":{"COUNT":selector},"rhs":{"LITERAL":0}},"then":then}));
                return Some(result);
            }
            if let Some(counters) = parts.next_if(|p| p.as_rule() == Rule::entry_counters) {
                let each = counters.as_str().contains(" on each of ");
                let mut pieces = counters.into_inner();
                let amount = super::semantic::literal(pieces.next()?)?;
                let kind = pieces.next()?.as_str();
                let reference = pieces.next()?.as_str();
                if (!token && reference != "it")
                    || each && !plural
                    || plural != matches!(reference, "them" | "those tokens" | "the tokens")
                {
                    return None;
                }
                let count = super::amounts::per(amount, pieces.next())?;
                result
                    .push(json!({"op":"PUT_COUNTERS","objects":objects,"kind":kind,"count":count}));
                if parts.peek().is_none() {
                    return Some(result);
                }
            }
            if let Some(grant) = parts.next_if(|p| p.as_rule() == Rule::entry_grant) {
                let text = grant.as_str();
                if !token && text.contains("token")
                    || !valid_entry_noun(source_noun?, text)
                    || plural != (text.starts_with("they ") || text.starts_with("those "))
                {
                    return None;
                }
                let duration = if text.ends_with(" until your next turn") {
                    "UNTIL_YOUR_NEXT_TURN"
                } else if text.ends_with(" until end of turn") {
                    "UNTIL_END_OF_TURN"
                } else {
                    "PERMANENT"
                };
                let id = format!("grant.entry.{}", grant.as_span().start());
                let effects=grant.into_inner().enumerate().map(|(index,keyword)|{
                    let word=keyword.as_str().replace(' ',"_").to_ascii_uppercase();
                    let key=if index==0{id.clone()}else{format!("{id}.{index}")};
                    json!({"type":"CHAR","layer":"6","affected":objects,"modification":{"op":"ADD_ABILITY",
                        "ability":{"kind":"KEYWORD","keyword":word,"abilityId":key}}})
                }).collect::<Vec<_>>();
                result.push(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":duration},"effects":effects}));
                if parts.peek().is_none() {
                    return Some(result);
                }
            }
            Some((objects, token, plural))
        } else {
            None
        };
        let pump = parts.next_if(|p| p.as_rule() == Rule::pump);
        let early = parts.next_if(|p| p.as_rule() == Rule::scheduled_time);
        let verb = parts
            .next_if(|p| p.as_rule() == Rule::scheduled_verb)
            .map_or("return", |p| p.as_str().trim());
        let subject = parts.next()?.as_str();
        let when = super::trigger::delay(early.or_else(|| parts.next())?.as_str())?;
        let capture = if let Some(pump) = pump {
            if subject != "it" {
                return None;
            }
            result.push(self.instruction(vocab, pump)?);
            json!({"ref":"SELF"})
        } else if let Some((objects, token, plural)) = entry {
            if !token && subject.contains("token")
                || !valid_entry_noun(source_noun?, subject)
                || plural != matches!(subject, "them" | "those tokens" | "the tokens")
            {
                return None;
            }
            objects
        } else {
            self.reference(subject)?
        };
        if let Some(extra) = parts.next() {
            if extra.as_rule() != Rule::departure_exile
                || verb != "exile"
                || parts.next().is_some()
                || matches!(subject, "them" | "the tokens" | "those tokens")
                || (extra.as_str().contains("that creature")
                    && !valid_entry_noun(source_noun?, "that creature"))
            {
                return None;
            }
            result.push(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
                "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_LEAVES","objects":capture}]}));
        }
        let objects = json!({"ref":"BOUND","var":"$scheduledObjects"});
        let action = match verb {
            "sacrifice" => {
                json!({"op":"SACRIFICE","player":{"ref":"CONTROLLER"},"selector":objects,"count":{"COUNT":objects}})
            }
            "exile" => json!({"op":"MOVE","objects":objects,"toZone":"EXILE"}),
            "return" => json!({"op":"MOVE","objects":objects,"toZone":"HAND"}),
            "destroy" => json!({"op":"DESTROY","objects":objects}),
            _ => return None,
        };
        let schedule = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"trigger":when,
            "captures":{"$scheduledObjects":capture},"effect":[action]});
        // A creation instruction that produced nothing has no subject
        // for the delayed action. Never evaluate an unbound variable.
        result.push(if result.is_empty() {schedule} else {
            json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":capture},"rhs":{"LITERAL":0}},"then":[schedule]})
        });
        Some(result)
    }

    pub(super) fn declared_action(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        fn uses(value: &Value, subject: &Value) -> bool {
            match value {
                Value::Object(fields) => {
                    (value["ref"] == subject["ref"]
                        && value["slot"] == subject["slot"]
                        && value["var"] == subject["var"]
                        && value["chosen"] == subject["chosen"])
                        || fields.values().any(|v| uses(v, subject))
                }
                Value::Array(items) => items.iter().any(|v| uses(v, subject)),
                _ => false,
            }
        }
        let mut parts = pair.into_inner();
        let declared = parts.next()?;
        let noun = declared.as_str();
        let body = parts.next()?;
        if declared.as_rule() == Rule::choose_word {
            let selected = super::replacement::choice(noun)?;
            let bind = format!("${}", selected["store"].as_str()?);
            let old = std::mem::replace(&mut self.declared_card_name, bind == "$chosenName");
            let mut action = self.sequence(vocab, body)?;
            self.declared_card_name = old;
            super::chosen::card_types(&selected["choice"], &mut action);
            let word = json!({"chosen":bind});
            if !action.iter().any(|node| uses(node, &word)) {
                return None;
            }
            return Some(vec![
                json!({"op":"CHOOSE_FROM","choice":selected["choice"],"bind":bind,"body":action}),
            ]);
        }
        let text = body.as_str();
        let random = noun.ends_with(" at random");
        let noun = noun.strip_suffix(" at random").unwrap_or(noun);
        let person = matches!(
            noun,
            "target player" | "target opponent" | "a player" | "an opponent"
        );
        let target = noun.starts_with("target ");
        if (text.contains("that opponent") && !noun.ends_with(" opponent"))
            || (text.contains("that creature")
                && (!noun.split_whitespace().any(|word| word == "creature")
                    || noun.contains(" or ")))
            || (person && (text.contains("that permanent") || text.contains("that creature")))
            || (!person && (text.contains("that player") || text.contains("that opponent")))
        {
            return None;
        }
        let reference = if target {
            self.reference(noun)?
        } else {
            json!({"ref":"BOUND","var":"$selection"})
        };
        let after = self.slots.len();
        self.recent_group = None;
        self.recent_object = None;
        self.recent_permanent = None;
        self.recent_player = if person && target {
            Some(after.checked_sub(1)?)
        } else {
            None
        };
        self.immediate_subject = false;
        if person {
            self.declared_player = Some(reference.clone());
        } else {
            self.declared_object = Some(reference.clone());
        }
        let steps = self.sequence(vocab, body)?;
        self.declared_object = None;
        self.declared_player = None;
        if after != self.slots.len()
            || !steps.iter().all(|op| uses(op, &reference))
            || steps
                .iter()
                .take(steps.len().saturating_sub(1))
                .any(|op| matches!(op["op"].as_str(), Some("MOVE" | "DESTROY" | "SACRIFICE")))
        {
            return None;
        }
        if target {
            return Some(steps);
        }
        if person {
            return Some(vec![choose_player(
                "$selection",
                noun == "an opponent",
                random,
                steps,
            )]);
        }
        let (article, quality) = noun.split_once(' ')?;
        let selector = super::selection::live_filter(quality, article == "another")?;
        Some(vec![
            json!({"op":"CHOOSE_FROM","bind":"$selection","body":steps,
            "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
            "candidates":{"SELECTOR":selector},"min":{"LITERAL":1},"max":{"LITERAL":1}}}),
        ])
    }

    /// CR 115.10, 608.2d. Evaluate once on resolution. A chosen group is
    /// one selector, so changing the state of one member cannot change the rest.
    pub(super) fn select_action(&self, pair: Pair<'_, Rule>) -> Option<Value> {
        let text = pair.as_str();
        let mut parts = pair.into_inner();
        let any = text.contains(" any number of ");
        let n = if any {
            None
        } else {
            Some(super::semantic::literal(parts.next()?)?)
        };
        let selector = super::selection::live_filter(parts.next()?.as_str(), false)?;
        let count = n.unwrap_or_else(|| json!({"COUNT":selector}));
        let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
            "candidates":{"SELECTOR":selector},"max":count});
        if any || text.contains(" up to ") {
            choice["upTo"] = json!(true);
        } else {
            choice["min"] = count;
        }
        let selected = json!({"ref":"BOUND","var":"$selection"});
        let op = match text.split_once(' ')?.0 {
            "destroy" => json!({"op":"DESTROY","objects":selected}),
            "exile" => json!({"op":"MOVE","toZone":"EXILE","objects":selected}),
            action @ ("untap" | "tap") => {
                json!({"op":"TAP_OR_UNTAP","action":action.to_ascii_uppercase(),"objects":selected})
            }
            _ => return None,
        };
        Some(json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$selection","body":[op]}))
    }

    pub(super) fn first_offer(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let opponents = parts.next()?.as_str() == "any opponent";
        let payer = if opponents {
            json!({"ref":"EACH_OPPONENT"})
        } else {
            json!({"players":"ALL_PLAYERS"})
        };
        let price = parts.next()?;
        if price.as_str().contains("you") || price.as_str().contains("~") {
            return None;
        }
        let negative = if price.as_rule() == Rule::first_tax {
            true
        } else {
            let outcome = parts.next()?.as_str();
            if outcome == "if no opponent does, " && !opponents {
                return None;
            }
            outcome.starts_with("if no ")
        };
        let cost = self.resolution_costs(price)?;
        let action = parts.next()?;
        let effects = if action.as_rule() == Rule::counter_self {
            if !self.event_self {
                return None;
            }
            vec![json!({"op":"COUNTER_SPELL","objects":{"ref":"SELF"}})]
        } else {
            // An outcome about the payer must not capture an earlier event's actor.
            if ["that player", "they ", "their ", "them "]
                .iter()
                .any(|term| action.as_str().contains(term))
            {
                return None;
            }
            self.sequence(vocab, action)?
        };
        let mut op =
            json!({"op":"UNLESS","payer":payer,"cost":cost,"firstPayer":"$firstPayer","body":[]});
        op[if negative { "body" } else { "ifPaid" }] = Value::Array(effects);
        Some(op)
    }

    pub(super) fn resolution_costs(&self, payment: Pair<'_, Rule>) -> Option<Vec<Value>> {
        payment
            .into_inner()
            .map(|p| {
                if p.as_rule() == Rule::resolution_self_cost {
                    // Optional payment has the resolving source, but it cannot
                    // inherit targets or arbitrary event objects as selectors.
                    if !self.immediate_subject || !self.event_self || self.departure || !self.slots.is_empty(){
                        return None;
                    }
                    let source=json!({"ref":"BOUND","var":"$paymentSource"});
                    return Some(match p.as_str(){
                        "tap it"=>json!({"cost":"TAP_OBJECTS","selector":source,"count":{"LITERAL":1}}),
                        "sacrifice it"=>json!({"cost":"SACRIFICE","selector":source,"count":{"LITERAL":1}}),
                        "exile it"=>json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":source,"count":{"LITERAL":1}}),
                        "return it to its owner's hand"=>json!({"cost":"RETURN_TO_HAND","selector":source}),
                        _=>return None,
                    });
                }
                if p.as_rule() == Rule::extra_life {
                    let amount = super::semantic::literal(p.into_inner().next()?)?;
                    return Some(json!({"cost":"PAY_LIFE","amount":amount}));
                }
                // CR 701.21a. A source that left the battlefield can't be sacrificed any more.
                activated::cost(p).filter(|cost| {
                    !(self.departure
                        && cost["cost"] == "SACRIFICE"
                        && cost["selector"]["ref"] == "SELF")
                })
            })
            .collect()
    }

    // CR 707.10. A resolving spell remains on the stack. The copier
    // can decline to copy even after paying, and may retain the target.
    pub(super) fn chain_copy(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        if !self.spell || !self.slots.is_empty() {
            return None;
        }
        let mut parts = pair.into_inner();
        let action = parts.next()?;
        let text = action.as_str();
        let mut steps = self.sequence(vocab, action)?;
        let [slot] = self.slots.as_slice() else {
            return None;
        };
        if slot["max"] != 1 || slot["min"] != 1 {
            return None;
        }
        let recipient = parts.next()?.as_str();
        let fee = self.resolution_costs(parts.next()?)?;
        let object = json!({"ref":"TARGET","slot":0});
        let controller = json!({"ref":"CONTROLLER_OF","of":object});
        let offer = |payer: &Value| {
            json!({"op":"UNLESS","payer":payer,"cost":fee,"body":[],
            "ifPaid":[{"op":"MAY","player":payer,"body":[{"op":"COPY_SPELL_OR_ABILITY",
            "objects":{"ref":"SELF"},"newTargets":true,"copier":payer}]}]})
        };
        if recipient == "that player or that permanent's controller" {
            if !text.starts_with("~ deals ") || !text.ends_with(" to any target") {
                return None;
            }
            // An any-target selector may be a player or a permanent.
            // COUNT projects objects only. Exactly one payer is asked.
            steps.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
                "lhs":{"COUNT":object},"rhs":{"LITERAL":1}},
                "then":[offer(&controller)],"else":[offer(&object)]}));
        } else {
            if slot["selector"]["zones"] != json!(["BATTLEFIELD"])
                || !matches!(
                    (recipient, text.contains("target creature")),
                    ("that creature's controller", true) | ("that permanent's controller", _)
                )
                || text.contains(" or ") && !text.starts_with("you may tap or untap ")
            {
                return None;
            }
            steps.push(offer(&controller));
        }
        Some(steps)
    }

    // CR 118.12a. A player named by a trigger pays their own costs.
    // Consequences still resolve under the ability's controller.
    pub(super) fn player_offer(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        if !self.event || !self.slots.is_empty() {
            return None;
        }
        let mut parts = pair.into_inner();
        let cost = self.resolution_costs(parts.next()?)?;
        let paid = matches!(
            parts.next()?.as_str(),
            "if the player does, " | "if they do, "
        );
        let action = parts.next()?;
        let body = if action.as_rule() == Rule::step_untap {
            vec![
                json!({"op":"TAP_OR_UNTAP","objects":{"ref":"BOUND","var":"$stepEnchanted"},"action":"UNTAP"}),
            ]
        } else {
            self.sequence(vocab, action)?
        };
        let mut step = json!({"op":"UNLESS","payer":{"ref":"THAT_PLAYER"},"cost":cost,"body":[]});
        step[if paid { "ifPaid" } else { "body" }] = Value::Array(body);
        Some(step)
    }

    // CR 118.12a. A pronoun names the recipient of the pending action.
    // Keep a reference to the selected object so the payer is its actual
    // controller on resolution. Never read the controller of a whole set.
    fn external_unless(
        &mut self,
        vocab: &RulesVocabulary,
        action: Pair<'_, Rule>,
        payment: Pair<'_, Rule>,
    ) -> Option<Value> {
        let text = payment.as_str();
        let initial = self.slots.len();
        let mut actions = self.sequence(vocab, action)?;
        if actions.len() != 1 {
            return None;
        }
        let mut step = actions.pop()?;
        let op = step["op"].as_str()?;
        let cost = self.resolution_costs(payment)?;
        let mut bind = false;
        let payer = if text.contains("controller pays ") {
            if !matches!(
                op,
                "DESTROY" | "MOVE" | "TAP_OR_UNTAP" | "DEAL_DAMAGE" | "GAIN_CONTROL"
            ) {
                return None;
            }
            let object = &step[if op == "DEAL_DAMAGE" {
                "recipients"
            } else {
                "objects"
            }];
            match object["ref"].as_str()? {
                "TARGET"
                    if self.slots.len() == initial + 1
                        && object["slot"].as_u64()? == initial as u64
                        && self.slots[initial]["max"] == 1
                        && self.slots[initial]["selector"]["zones"] == json!(["BATTLEFIELD"]) => {}
                "EQUIPPED" | "ENCHANTED" | "SELF" => {}
                "BOUND" if object["var"] == "$triggerSubject" && self.immediate_subject => {}
                _ => return None,
            }
            json!({"ref":"CONTROLLER_OF","of":object})
        } else {
            if !matches!(
                op,
                "SACRIFICE"
                    | "DISCARD"
                    | "MILL"
                    | "LOSE_LIFE"
                    | "DRAW"
                    | "GAIN_LIFE"
                    | "DEAL_DAMAGE"
            ) {
                return None;
            }
            let key = if op == "DEAL_DAMAGE" {
                "recipients"
            } else {
                "player"
            };
            let player = step[key].clone();
            if player["ref"] == "EACH_OPPONENT" || player.get("players").is_some() {
                if op == "DEAL_DAMAGE"
                    || step.get("choice").is_some()
                    || text.starts_with("that player ")
                {
                    return None;
                }
                bind = true;
                step[key] = json!({"ref":"BOUND","var":"$unpaid"});
            } else {
                match player["ref"].as_str()? {
                    "TARGET"
                        if self.slots.len() == initial + 1
                            && self.slots[initial]["max"] == 1
                            && op != "DEAL_DAMAGE" => {}
                    "THAT_PLAYER" | "DEFENDING_PLAYER" | "CONTROLLER_OF" | "OWNER_OF" => {}
                    _ => return None,
                }
            }
            player
        };
        let mut result = json!({"op":"UNLESS","payer":payer,"cost":cost,"body":[step]});
        if bind {
            result["unpaidBind"] = json!("$unpaid");
        }
        Some(result)
    }

    pub(super) fn branch(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let ctrl = json!({"ref":"CONTROLLER"});
        if pair.as_rule() == Rule::optional {
            let action = pair.clone().into_inner().next()?;
            let kind = match action.as_rule() {
                Rule::optional_draw => Some(Rule::draw),
                Rule::optional_discard => Some(Rule::discard_cards),
                Rule::optional_mill => Some(Rule::mill),
                _ => None,
            };
            if let Some(operation) = kind {
                let change = self.change_total(operation, action.into_inner().peekable())?;
                return Some(json!({"op":"MAY","player":ctrl,"body":[change]}));
            }
            if action.as_rule() == Rule::optional_damage {
                let damage = self.damage(action.into_inner().peekable())?;
                return Some(json!({"op":"MAY","player":ctrl,"body":[damage]}));
            }
            return Some(json!({"op":"MAY","player":ctrl,"body":self.sequence(vocab,pair)?}));
        }
        let rule = pair.as_rule();
        let mut parts = pair.into_inner();
        let first = parts.next()?;
        Some(match rule {
            Rule::optional_redraw => {
                let action = self.hand_action(vocab, first)?;
                let steps = measured_pair(self, vocab, action, parts.next()?)?;
                json!({"op":"MAY","player":ctrl,"body":[steps]})
            }
            Rule::event_life_payment if self.event => {
                let effect = self.sequence(vocab, first)?;
                json!({"op":"UNLESS","payer":ctrl,"cost":[{"cost":"PAY_LIFE","amount":{"MEMORY":"event.amount"}}],"body":[],"ifPaid":effect})
            }
            Rule::alternative_resolution => {
                // Both options belong to the resolving player. A refusal
                // or unsuccessful first attempt offers the other cost.
                // The payoff's targets are announced exactly once.
                let a = self.resolution_costs(first)?;
                let b = self.resolution_costs(parts.next()?)?;
                if a == b || a.len() != 1 || b.len() != 1 {
                    return None;
                }
                let payoff = self.sequence(vocab, parts.next()?)?;
                json!({"op":"UNLESS","payer":ctrl,"cost":a,"ifPaid":payoff,"body":[
                    {"op":"UNLESS","payer":ctrl,"cost":b,"ifPaid":payoff,"body":[]}]})
            }
            Rule::guarded => {
                let initial = self.slots.len();
                if matches!(
                    first.as_rule(),
                    Rule::condition
                        | Rule::named_condition
                        | Rule::resolution_ordinal
                        | Rule::x_threshold
                        | Rule::spent_runtime
                        | Rule::past_condition
                        | Rule::scaled_condition
                        | Rule::former_test
                        | Rule::seat_test
                ) {
                    let price = announced_branch(first.as_str()).filter(|_| self.spell);
                    let spell_antecedent = self.spell && first.as_str().starts_with("~ was ");
                    let at = first.as_span().start();
                    let cond = if first.as_rule() == Rule::former_test {
                        let written = first.as_str();
                        match self.former_condition(first) {
                            Some(cond) => cond,
                            // CR 608.2h. What a spell was is noted before it leaves the stack.
                            None => {
                                use pest::Parser;
                                // The rule looks ahead for the comma.
                                let with_comma = format!("{written}, ");
                                let mut past =
                                    super::semantic::Core::parse(Rule::past_condition, &with_comma)
                                        .ok()?;
                                let past = past.next().filter(|p| p.as_str() == written)?;
                                self.past_condition(&past, at)?
                            }
                        }
                    } else if first.as_rule() == Rule::past_condition {
                        self.past_condition(&first, at)?
                    } else if first.as_rule() == Rule::scaled_condition {
                        self.scaled_condition(first)?
                    } else {
                        trigger::resolution_condition(
                            first,
                            self.departed_as_cost && self.slots.is_empty(),
                            |name| {
                                if name == "that spell" && self.recent_object.is_some() {
                                    self.prior_relation("spell")
                                } else {
                                    self.reference(name)
                                }
                            },
                        )?
                    };
                    let consequence = parts.next()?;
                    // The named spell is the antecedent of "it deals" here.
                    // "That player" still refers to the previously named player.
                    if spell_antecedent
                        && (consequence.as_str().starts_with("it deals ")
                            || consequence.as_str().starts_with("it also deals "))
                    {
                        self.recent_permanent = Some("SELF");
                        self.recent_moved = false;
                    }
                    let then = self.sequence(vocab, consequence)?;
                    let split = self.slots.len();
                    let mut branch = json!({"op":"IF","cond":cond,"then":then});
                    if let Some(alternative) = parts.next() {
                        // Alternative branches cannot read one another's local
                        // subjects. Only announced costs affect target slots.
                        self.track_subject(initial, Rule::guarded, "");
                        branch["else"] = json!(self.sequence(vocab, alternative)?);
                    }
                    if let Some((selected, declined)) = price {
                        for (i, slot) in self.slots.iter_mut().enumerate().skip(initial) {
                            slot["ifCost"] = json!(if i < split { selected } else { declined });
                        }
                    }
                    branch
                } else {
                    let guard = parts.next()?;
                    if guard.as_rule() == Rule::post_damage {
                        let primary = self.sequence(vocab, first)?;
                        let [damage] = primary.as_slice() else {
                            return None;
                        };
                        if damage["op"] != "DEAL_DAMAGE"
                            || damage["source"]["ref"] != "SELF"
                            || damage.get("divided").is_some()
                        {
                            return None;
                        }
                        let mut fields = guard.into_inner();
                        let replacement = fields.next()?;
                        let original = self.slots.len();
                        let cond = trigger::resolution_condition(
                            fields.next()?,
                            self.departed_as_cost && self.slots.is_empty(),
                            |name| self.reference(name),
                        )?;
                        if self.slots.len() != original {
                            return None;
                        }
                        let mut changed = damage.clone();
                        changed["amount"] = self.expression(
                            replacement.into_inner().next()?,
                            Some(&damage["source"]),
                        )?;
                        return Some(
                            json!({"op":"IF","cond":cond,"then":[changed],"else":primary}),
                        );
                    }
                    if guard.as_rule() == Rule::measured_follow {
                        let primary = self.sequence(vocab, first)?;
                        return measured_pair(self, vocab, primary, guard);
                    }
                    if guard.as_rule() == Rule::death_redirect {
                        return self.exile_on_death(vocab, first, guard.as_str());
                    }
                    if guard.as_rule() == Rule::spent_test {
                        if !self.event_self
                            || self.departure
                            || !matches!(first.as_str(), "sacrifice it" | "sacrifice ~")
                        {
                            return None;
                        }
                        let paid = trigger::spent_condition(guard)?;
                        return Some(
                            json!({"op":"IF","cond":{"op":"NOT","condition":paid},"then":self.sequence(vocab,first)?}),
                        );
                    }
                    // Both word orders test the same condition before the
                    // original action and reuse the same announced targets.
                    let (guard, alternative) = if guard.as_rule() == Rule::post_alternative {
                        let mut fields = guard.into_inner();
                        let action = fields.next()?;
                        (fields.next()?, Some(action))
                    } else {
                        (guard, parts.next())
                    };
                    // Only the targets are announced. The old action has
                    // not happened when an "instead" condition tests them.
                    // CR 608.2c. A guard is evaluated before its own action.
                    // Without a newly announced target, its references
                    // still belong to the preceding instruction.
                    let prior = (self.recent_object, self.recent_player, self.recent_moved);
                    let primary = self.sequence(vocab, first)?;
                    if self.slots.len() == initial {
                        (self.recent_object, self.recent_player, self.recent_moved) = prior;
                    }
                    let target = self
                        .recent_object
                        .filter(|&slot| slot >= initial)
                        .and_then(|slot| self.slots.get(slot))
                        .filter(|slot| slot["max"] == 1)
                        .cloned();
                    let moved = self.recent_moved;
                    if target.is_some() {
                        self.recent_moved = false;
                    }
                    // "It" in a condition on the target cannot also
                    // stand for the spell as the new damage source.
                    let spell_source = guard.as_str().starts_with("~ was ")
                        || (self.spell
                            && guard.as_rule() == Rule::condition
                            && !guard.as_str().starts_with("it ")
                            && !guard.as_str().starts_with("that "));
                    let former =
                        guard.as_str().starts_with("that ") && guard.as_str().contains(" was a");
                    let price =
                        announced_branch(guard.as_str())
                            .filter(|_| self.spell)
                            .map(|(yes, no)| {
                                if guard.as_rule() == Rule::inverted_condition {
                                    (no, yes)
                                } else {
                                    (yes, no)
                                }
                            });
                    let cond = if guard.as_rule() == Rule::inverted_condition {
                        let check = trigger::resolution_condition_at(
                            guard.into_inner().next()?,
                            self.departed_as_cost && self.slots.is_empty(),
                            target.as_ref(),
                            |name| self.reference(name),
                        )?;
                        json!({"op":"NOT","condition":check})
                    } else if guard.as_rule() == Rule::scaled_condition {
                        self.scaled_condition(guard)?
                    } else if guard.as_rule() == Rule::former_test {
                        self.former_condition(guard)?
                    } else {
                        trigger::resolution_condition_at(
                            guard,
                            self.departed_as_cost && self.slots.is_empty(),
                            target.as_ref(),
                            |name| self.reference(name),
                        )?
                    };
                    // A subsequent sentence must not follow a prior target
                    // across a move. The guard alone sees the pre-move object.
                    if alternative.is_none() {
                        self.recent_moved = moved;
                    }
                    if let Some(alternative) = alternative {
                        if alternative.as_rule() == Rule::otherwise_action {
                            // CR 608.2c. Only one of the two is carried out, and neither names a
                            // target that the other one would have to announce.
                            let slots = self.slots.len();
                            let other = self.sequence(vocab, alternative.into_inner().next()?)?;
                            return (price.is_none() && self.slots.len() == slots).then(
                                || json!({"op":"IF","cond":cond,"then":primary,"else":other}),
                            );
                        }
                        if alternative.as_rule() == Rule::replacement_damage {
                            let [damage] = primary.as_slice() else {
                                return None;
                            };
                            if damage["op"] != "DEAL_DAMAGE"
                                || damage["source"]["ref"] != "SELF"
                                || damage.get("divided").is_some()
                                || (alternative.as_str().starts_with("it ") && !spell_source)
                            {
                                return None;
                            }
                            let mut then = damage.clone();
                            then["amount"] = self.expression(
                                alternative.into_inner().next()?,
                                Some(&damage["source"]),
                            )?;
                            return Some(
                                json!({"op":"IF","cond":cond,"then":[then],"else":primary}),
                            );
                        }
                        // CR 608.2c. Select exactly one action before executing
                        // either. A singular "that creature" can still refer
                        // to the target named in the original action.
                        let original_slots = self.slots.len();
                        let replacement = if alternative.as_rule() == Rule::replacement_reference {
                            let [base] = primary.as_slice() else {
                                return None;
                            };
                            let mut alternate = base.clone();
                            let target = || {
                                let [slot] = &self.slots[initial..] else {
                                    return None;
                                };
                                (slot["max"] == 1
                                    && base["objects"]["ref"] == "TARGET"
                                    && base["objects"]["slot"] == slot["slot"])
                                    .then_some(slot)
                            };
                            match alternative.as_str() {
                                "counter that spell" if base["op"] == "COUNTER_SPELL"
                                    && target()?["selector"]["zones"] == json!(["STACK"]) => {
                                    alternate.as_object_mut()?.remove("unless")?;
                                }
                                s if s.starts_with("return that card ")
                                    && base["op"]=="MOVE" && base["toZone"]=="HAND"
                                    && target()?["selector"]["zones"] == json!(["GRAVEYARD"])
                                    && target()?["selector"]["conditions"].as_array()?.contains(
                                      &json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}})) => {
                                    alternate["toZone"]=json!("BATTLEFIELD");
                                    if s.ends_with(" tapped") {alternate["tapped"]=json!(true);}
                                }
                                s if s.starts_with("create ") && matches!(base["op"].as_str(),
                                    Some("CREATE_TOKEN"|"CREATE_PREDEFINED_TOKEN"|"CREATE_COPY_TOKEN")) => {
                                    alternate["count"]=super::semantic::literal(alternative.into_inner().next()?)?;
                                }
                                _=>return None,
                            }
                            vec![alternate]
                        } else {
                            // An "instead" action replaces the primary. The
                            // group is evaluated just once, in the chosen branch.
                            let prior = self.prior_set.take();
                            if let [step] = primary.as_slice()
                                && let Some(set) = Self::battlefield_set(step)
                            {
                                self.prior_set = Some((set.clone(), set.clone()));
                            }
                            let alternate = self.sequence(vocab, alternative)?;
                            self.prior_set = prior;
                            // "If that creature was a Bird" looks back at an object that the
                            // original action removed. An action of another kind can't be known to
                            // stand for that one.
                            if former
                                && primary.iter().any(|step| {
                                    matches!(
                                        step["op"].as_str(),
                                        Some("DESTROY" | "SACRIFICE" | "MOVE")
                                    ) && !alternate.iter().any(|other| other["op"] == step["op"])
                                })
                            {
                                return None;
                            }
                            alternate
                        };
                        if let Some((selected, declined)) = price {
                            for (i, slot) in self.slots.iter_mut().enumerate().skip(initial) {
                                if i >= original_slots {
                                    slot["ifCost"] = json!(selected);
                                } else if !replacement.iter().any(|v| uses_target(v, &slot["slot"]))
                                {
                                    slot["ifCost"] = json!(declined);
                                }
                            }
                        } else if self.slots.len() != original_slots {
                            return None;
                        }
                        json!({"op":"IF","cond":cond,"then":replacement,"else":primary})
                    } else {
                        if let Some((selected, _)) = price {
                            for slot in &mut self.slots[initial..] {
                                slot["ifCost"] = json!(selected);
                            }
                        }
                        json!({"op":"IF","cond":cond,"then":primary})
                    }
                }
            }
            Rule::optional_payment if first.as_rule() == Rule::exile_to_owner => {
                // CR 118.3, 118.11, 400.3. Announce targets with the
                // ability, but only offer a payable set at resolution.
                // The chosen cards move together to their owners' yards.
                let n = match first.into_inner().next() {
                    Some(count) => super::semantic::literal(count)?,
                    None => json!({"LITERAL":1}),
                };
                let candidates =
                    json!({"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}});
                let mut body = vec![
                    json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$paymentCards"},"toZone":"GRAVEYARD"}),
                ];
                body.extend(self.sequence(vocab, parts.next()?)?);
                let choose = json!({"op":"CHOOSE_FROM","choice":{"kind":"OBJECTS","chooser":ctrl,
                    "min":n,"max":n,"candidates":{"SELECTOR":candidates}},"bind":"$paymentCards","body":body});
                return Some(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                    "lhs":{"COUNT":candidates},"rhs":n},"then":[{"op":"MAY","player":ctrl,"body":[choose]}]}));
            }
            Rule::mandatory_payment | Rule::optional_payment | Rule::unless_payment => {
                let (payment, positive, action) = if rule != Rule::unless_payment {
                    let outcome = parts.next()?;
                    if outcome.as_rule() == Rule::inability {
                        // CR 609.3. A plural action may partially succeed.
                        // Reserve this all-or-nothing payment path for a
                        // single object.
                        let cost = self.resolution_costs(first.clone())?;
                        let [item] = cost.as_slice() else { return None };
                        if item["count"]["LITERAL"] != 1 {
                            return None;
                        }
                    }
                    if outcome.as_rule() == Rule::reflexive_outcome {
                        let cost = self.resolution_costs(first)?;
                        // A new trigger chooses its own targets. A singular
                        // antecedent from the event survives a mana payment.
                        let mut nested = Targets {
                            event: self.event,
                            event_self: self.event_self,
                            immediate_subject: self.immediate_subject && self.slots.is_empty(),
                            ..Targets::default()
                        };
                        let effects = nested.sequence(vocab, parts.next()?)?;
                        let mut trigger =
                            json!({"op":"REFLEXIVE_TRIGGER","payment":cost,"effect":effects});
                        if !nested.slots.is_empty() {
                            trigger["targets"] = Value::Array(nested.slots);
                        }
                        return Some(trigger);
                    }
                    (first, outcome.as_str() == "if you do, ", parts.next()?)
                } else {
                    let price = parts.next()?;
                    if price.as_rule() == Rule::external_payment {
                        return self.external_unless(vocab, first, price);
                    }
                    (price, false, first)
                };
                // A dies trigger refers to the card in its owner's
                // graveyard, which may differ from the payer's. Only
                // offer the cost for that exact, still-present object.
                if self.event_dies
                    && self.immediate_subject
                    && self.slots.is_empty()
                    && payment.as_str() == "exile it"
                    && positive
                    && rule == Rule::optional_payment
                    && parts.next().is_none()
                {
                    let mut body = vec![
                        json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$triggerSubject"},"toZone":"EXILE"}),
                    ];
                    body.extend(self.sequence(vocab, action)?);
                    return Some(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                        "lhs":{"COUNT":{"zones":["GRAVEYARD"],"pred":"SAME_AS","ref":"BOUND","var":"$triggerSubject"}},
                        "rhs":{"LITERAL":1}},"then":[{"op":"MAY","player":ctrl,"body":body}]}));
                }
                let mut local = None;
                let cost = if payment.as_rule() == Rule::defined_price {
                    let mana = payment.as_str().starts_with("pay {");
                    let bounded = payment
                        .as_str()
                        .contains("where x is less than or equal to ");
                    local = Some((
                        bounded,
                        self.expression(payment.into_inner().next()?, None)?,
                    ));
                    vec![if mana {
                        json!({"cost":"PAY_MANA","mana":"{X}"})
                    } else {
                        json!({"cost":"PAY_LIFE","amount":"X"})
                    }]
                } else {
                    self.resolution_costs(payment)?
                };
                let initial = self.slots.len();
                let saved = self.sacrificed.take();
                if positive && action.as_str().contains("that ") {
                    self.sacrificed = super::amounts::single_sacrifice(&cost);
                }
                let body = self.sequence(vocab, action);
                self.sacrificed = saved;
                let body = body?;
                let mut result = if positive {
                    json!({"op":"UNLESS","payer":ctrl,"cost":cost,"body":[],"ifPaid":body})
                } else {
                    json!({"op":"UNLESS","payer":ctrl,"cost":cost,"body":body})
                };
                if rule == Rule::mandatory_payment {
                    result["mandatory"] = json!(true);
                }
                if let Some(fallback) = parts.next() {
                    if fallback.as_str() != "otherwise, "
                        && (fallback.as_str() == "if you do, ") == positive
                    {
                        return None;
                    }
                    self.track_subject(initial, Rule::optional_payment, "");
                    let other = self.sequence(vocab, parts.next()?)?;
                    result[if positive { "body" } else { "ifPaid" }] = json!(other);
                }
                if let Some((bounded, amount)) = local {
                    // Targets are announced before we know this X.
                    if self.slots[initial..].iter().any(|slot| {
                        slot.get("xBound").is_some() || slot.to_string().contains("\"X\"")
                    }) {
                        return None;
                    }
                    if bounded {
                        result["costX"] = json!({"MEMORY":"resolution.number.$quantity"});
                        return Some(super::amounts::up_to(&ctrl, amount, result));
                    }
                    result["costX"] = amount;
                }
                result
            }
            Rule::mandatory_reflexive | Rule::optional_pair => {
                let mut initial = if first.as_rule() == Rule::optional_damage {
                    vec![self.damage(first.into_inner().peekable())?]
                } else {
                    self.sequence(vocab, first)?
                };
                let [one] = initial.as_slice() else {
                    return None;
                };
                let reflexive = parts.next()?.as_str() == "when you do, ";
                let body = parts.next()?;
                if reflexive {
                    // A reflexive trigger observes actual occurrences, so a
                    // failed sacrifice or discard cannot produce the payoff.
                    if matches!(
                        one["op"].as_str()?,
                        "DISCARD" | "SACRIFICE" | "PUT_COUNTERS" | "REMOVE_COUNTERS"
                    ) && one["count"] != json!({"LITERAL":1})
                    {
                        return None;
                    }
                    let mut nested = Targets::default();
                    let effects = nested.sequence(vocab, body)?;
                    let attempt = if rule == Rule::mandatory_reflexive {
                        if !matches!(
                            one["op"].as_str()?,
                            "SACRIFICE" | "DISCARD" | "REMOVE_COUNTERS" | "MOVE"
                        ) || one["op"] == "MOVE" && one["objects"].get("ref").is_none()
                        {
                            return None;
                        }
                        initial
                    } else {
                        vec![json!({"op":"MAY","player":ctrl,"body":initial})]
                    };
                    let mut trigger =
                        json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":attempt,"effect":effects});
                    if !nested.slots.is_empty() {
                        trigger["targets"] = Value::Array(nested.slots);
                    }
                    trigger
                } else {
                    let guard = possible(one)?;
                    initial.extend(self.sequence(vocab, body)?);
                    let op = json!({"op":"MAY","player":ctrl,"body":initial});
                    if let Some(guard) = guard {
                        json!({"op":"IF","cond":guard,"then":[op]})
                    } else {
                        op
                    }
                }
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(text: &str) -> Option<Value> {
        let vocab = RulesVocabulary::bundled().unwrap();
        let end = u32::try_from(text.len()).unwrap();
        let ability =
            super::super::semantic::compile(vocab, "sample", (0, end), None, text, (None, None))?;
        serde_json::to_value(ability).ok()
    }

    #[test]
    fn req_ing_009_player_offer_binds_recipient_and_original_object() {
        let line = "at the beginning of the upkeep of enchanted creature's controller, that player may pay {3}. if the player does, untap that creature.";
        let trigger = compile(line).unwrap();
        let op = &trigger["effect"][0];
        assert_eq!(op["payer"]["ref"], "THAT_PLAYER");
        assert_eq!(op["ifPaid"][0]["objects"]["var"], "$stepEnchanted");
        assert_eq!(op["ifPaid"][0]["action"], "UNTAP");
        assert!(compile("at the beginning of each player's upkeep, that player may pay {3}. if the player does, untap that creature.").is_none());
        assert!(compile("that player may pay {2}. if they do, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_chain_payments_retain_the_original_slot() {
        let suffix =
            ". if the player does, they may copy ~ and may choose a new target for that copy.";
        for text in [
            "return target creature to its owner's hand. then that creature's controller may pay {3}",
            "tap target creature. then that creature's controller may sacrifice a land of their choice",
            "you may tap or untap target creature. then that creature's controller may pay {3}",
        ] {
            let spell = compile(&format!("{text}{suffix}")).unwrap_or_else(|| panic!("{text}"));
            let step = &spell["effect"][1];
            assert_eq!(
                step["payer"],
                json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
            );
            let choice = &step["ifPaid"][0];
            assert_eq!(choice["op"], "MAY");
            assert_eq!(choice["body"][0]["copier"], step["payer"]);
            assert_eq!(choice["body"][0]["newTargets"], true);
        }
        let damage=compile(&format!("~ deals 2 damage to any target. then that player or that permanent's controller may discard a card{suffix}")).unwrap();
        let test = &damage["effect"][1];
        assert_eq!(test["then"][0]["payer"]["ref"], "CONTROLLER_OF");
        assert_eq!(test["else"][0]["payer"]["ref"], "TARGET");
        assert!(
            compile(&format!(
                "tap target land. then that creature's controller may pay {{3}}{suffix}"
            ))
            .is_none()
        );
        assert!(compile(&format!("when ~ enters, tap target creature. then that creature's controller may pay {{3}}{suffix}")).is_none());
    }

    /// REQ-ING-009. CR 118.12a. An optional payment is made by the
    /// affected player or the controller of the affected permanent.
    #[test]
    fn req_ing_009_external_unless_recipient() {
        for (text, kind) in [
            (
                "tap target creature unless its controller pays {2}.",
                "PAY_MANA",
            ),
            (
                "destroy target artifact unless its controller pays 4 life.",
                "PAY_LIFE",
            ),
        ] {
            let card = compile(text).unwrap_or_else(|| panic!("{text}"));
            let step = &card["effect"][0];
            assert_eq!(step["op"], "UNLESS");
            assert_eq!(step["cost"][0]["cost"], kind);
            assert_eq!(
                step["payer"],
                json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
            );
        }
        for (text, kind) in [
            (
                "target player loses 4 life unless they discard a card.",
                "DISCARD",
            ),
            (
                "target opponent sacrifices a creature of their choice unless that player pays {3}.",
                "PAY_MANA",
            ),
        ] {
            let card = compile(text).unwrap_or_else(|| panic!("{text}"));
            let step = &card["effect"][0];
            assert_eq!(step["payer"], json!({"ref":"TARGET","slot":0}));
            assert_eq!(step["cost"][0]["cost"], kind);
        }
        for text in [
            "tap two target creatures unless its controller pays {2}.",
            "destroy all creatures unless they pay {1}.",
            "you lose 2 life unless they pay {1}.",
        ] {
            assert!(compile(text).is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_009_unpaid_set_is_one_simultaneous_instruction() {
        let card =
            compile("each opponent sacrifices a permanent of their choice unless they pay {1}.")
                .unwrap();
        let step = &card["effect"][0];
        assert_eq!(step["payer"]["ref"], "EACH_OPPONENT");
        assert_eq!(step["unpaidBind"], "$unpaid");
        assert_eq!(
            step["body"][0]["player"],
            json!({"ref":"BOUND","var":"$unpaid"})
        );
    }

    #[test]
    fn req_ing_009_exile_payment_checks_ownership_and_count() {
        for (term, count) in [
            (
                "a card an opponent owns from exile into that player's graveyard",
                1,
            ),
            (
                "three cards your opponents own from exile into their owners' graveyards",
                3,
            ),
        ] {
            let a = compile(&format!(
                "you may put {term}. if you do, tap target artifact."
            ))
            .unwrap();
            assert_eq!(a["targets"][0]["min"], 1);
            let op = &a["effect"][0];
            let choose = &op["then"][0]["body"][0];
            let filter = &op["cond"]["lhs"]["COUNT"];
            assert_eq!(filter["player"]["ref"], "EACH_OPPONENT");
            assert_eq!(choose["choice"]["candidates"]["SELECTOR"], *filter);
            assert_eq!(choose["choice"]["min"]["LITERAL"], count);
            assert_eq!(choose["choice"]["max"], op["cond"]["rhs"]);
            assert_eq!(choose["body"][0]["toZone"], "GRAVEYARD");
            assert_eq!(choose["body"][1]["op"], "TAP_OR_UNTAP");
        }
        assert!(compile("you may put a card an opponent owns from exile into your graveyard. if you do, tap target artifact.").is_none());
    }

    #[test]
    fn req_ing_009_turn_schedule_expires_and_binds_locally() {
        for (line, kind, one) in [
            (
                "when you next cast a creature spell this turn, draw two cards.",
                "CAST",
                true,
            ),
            (
                "whenever you play a land this turn, you gain 4 life.",
                "SPECIAL_ACTION_TAKEN",
                false,
            ),
            (
                "whenever a creature attacks this turn, destroy target artifact.",
                "ATTACKS",
                false,
            ),
            (
                "whenever you cast a noncreature spell this turn, scry 2.",
                "CAST",
                false,
            ),
        ] {
            let a = compile(line).unwrap_or_else(|| panic!("{line}"));
            let delayed = &a["effect"][0];
            assert_eq!(delayed["thisTurn"], true);
            assert_eq!(delayed["oneShot"], one);
            assert_eq!(delayed["trigger"]["event"]["kind"], kind);
            if kind == "ATTACKS" {
                assert!(a.get("targets").is_none());
                assert_eq!(delayed["targets"][0]["slot"], 0);
            }
        }
        let a = compile("whenever a creature enters this turn, tap it.").unwrap();
        assert_eq!(
            a["effect"][0]["trigger"]["event"]["bind"]["object"],
            "$scheduledObject"
        );
        assert_eq!(
            a["effect"][0]["effect"][0]["objects"]["var"],
            "$scheduledObject"
        );
        let entry = compile("when you next cast a creature spell this turn, it enters tapped with a charge counter on it.").unwrap();
        let trigger = &entry["effect"][0];
        assert_eq!(trigger["oneShot"], true);
        assert_eq!(trigger["thisTurn"], true);
        assert_eq!(
            trigger["trigger"]["event"]["bind"]["object"],
            "$enteringSpell"
        );
        assert_eq!(
            trigger["effect"][0]["effects"][0]["affected"]["var"],
            "$enteringSpell"
        );
        assert!(
            compile("when you next cast an instant spell this turn, it enters tapped.").is_none()
        );
        assert!(compile("when you next cast a surprising spell this turn, draw a card.").is_none());
        assert!(compile("whenever you gain life this turn, tap it.").is_none());
    }

    #[test]
    fn req_ing_009_delayed_duration_and_prior_announcement() {
        for (duration, kind) in [
            ("until end of combat", "UNTIL_END_OF_COMBAT"),
            ("until your next turn", "UNTIL_YOUR_NEXT_TURN"),
            (
                "until the end of your next turn",
                "UNTIL_END_OF_YOUR_NEXT_TURN",
            ),
        ] {
            let a = compile(&format!(
                "{duration}, whenever a creature becomes tapped, destroy it."
            ))
            .unwrap();
            let delayed = &a["effect"][0];
            assert_eq!(delayed["duration"]["kind"], kind);
            assert!(delayed.get("thisTurn").is_none());
            assert_eq!(delayed["oneShot"], false);
            assert_eq!(delayed["trigger"]["event"]["kind"], "TAPPED");
        }
        let a=compile("choose target creature. whenever it deals combat damage to a player this turn, draw a card.").unwrap();
        let d = &a["effect"][0];
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(d["captures"]["$dealer"]["slot"], 0);
        assert_eq!(d["trigger"]["event"]["subject"]["var"], "$dealer");
        assert!(
            compile(
                "choose target creature. whenever a player draws a card this turn, gain 1 life."
            )
            .is_none()
        );
        assert!(compile("whenever that creature attacks this turn, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_leading_duration_binds_a_future_amount() {
        let op = compile(
            "until end of turn, whenever target creature deals damage, you gain that much life.",
        )
        .unwrap();
        let delayed = &op["effect"][0];
        assert_eq!(op["targets"][0]["slot"], 0);
        assert_eq!(delayed["captures"]["$dealer"]["slot"], 0);
        assert_eq!(delayed["trigger"]["event"]["subject"]["var"], "$dealer");
        assert_eq!(
            delayed["trigger"]["event"]["bind"]["amount"],
            "$eventAmount"
        );
        assert_eq!(delayed["oneShot"], false);
        assert_eq!(delayed["thisTurn"], true);
        assert!(
            compile("until end of turn, whenever a creature enters, you gain that much life.")
                .is_none()
        );
        let a = compile("until end of turn, whenever a creature you control deals combat damage to a player, draw two cards.").unwrap();
        assert_eq!(
            a["effect"][0]["trigger"]["event"]["filters"]["combat"],
            true
        );
        assert!(
            compile("until end of turn, whenever you cast a blue spell, draw two cards.").is_some()
        );
    }

    #[test]
    fn req_ing_009_per_opponent_target_counts() {
        for (text, required) in [
            (
                "for each opponent, destroy up to one target artifact or enchantment that player controls.",
                false,
            ),
            (
                "for each opponent, tap up to one target permanent that player controls.",
                false,
            ),
            (
                "for each opponent, gain control of target creature that player controls.",
                true,
            ),
            (
                "for each opponent, return up to one target creature that player controls to its owner's hand.",
                false,
            ),
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(a["targets"][0]["perOpponent"], true);
            assert_eq!(a["targets"][0]["max"], u32::MAX);
            assert_eq!(a["targets"][0]["min"], u32::from(required));
            assert_eq!(a["effect"][0]["objects"]["slot"], 0);
        }
        assert!(
            compile("for each opponent, destroy up to two target creatures that player controls.")
                .is_none()
        );
        assert!(compile("for each opponent, destroy target artifact you control.").is_none());
    }

    #[test]
    fn req_ing_009_death_schedule_scopes_targets() {
        for text in [
            "when target creature dies this turn, return that card to the battlefield under your control.",
            "choose target creature. when that creature dies this turn, return it to the battlefield under your control.",
        ] {
            let value = compile(text).unwrap_or_else(|| panic!("{text}"));
            let op = &value["effect"][0];
            assert_eq!(op["thisTurn"], true);
            assert_eq!(op["oneShot"], true);
            assert_eq!(op["captures"]["$victim"]["slot"], 0);
            assert_eq!(op["trigger"]["event"]["bind"]["objectAfter"], "$deadCard");
            assert_eq!(op["effect"][0]["objects"]["var"], "$deadCard");
        }
        let targeted=compile("target creature gets +1/+0 until end of turn. when it dies this turn, destroy target artifact.").unwrap();
        assert_eq!(targeted["targets"].as_array().unwrap().len(), 1);
        assert_eq!(targeted["effect"][1]["targets"][0]["slot"], 0);
        let all = compile("whenever a creature you control dies this turn, draw a card.").unwrap();
        assert_eq!(all["effect"][0]["oneShot"], false);
        assert!(compile("when it dies this turn, draw a card.").is_none());
        assert!(
            compile("tap target land. when that creature dies this turn, draw a card.").is_none()
        );
        assert!(compile("when target creature dies this turn, do something else.").is_none());
    }

    #[test]
    fn req_ing_009_intervening_graveyard_checks_the_source() {
        for subject in ["it", "~"] {
            let text = format!(
                "at the beginning of your upkeep, if ~ is in your graveyard, you may pay 2 life. if you do, return {subject} to your hand."
            );
            let v = compile(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(v["functionsIn"], json!(["GRAVEYARD"]));
            assert_eq!(v["effect"][0]["ifPaid"][0]["objects"]["ref"], "SELF");
        }
        let both=compile("at the beginning of your upkeep, if ~ is in your graveyard or on the battlefield, you gain 2 life.").unwrap();
        assert_eq!(both["interveningIf"]["op"], "OR");
        let check=compile("whenever a land you control enters, if ~ is in your graveyard and it's your turn, put ~ on top of your library.").unwrap();
        assert_eq!(check["interveningIf"]["op"], "AND");
        assert!(compile("when ~ enters, return ~ to your hand.").is_none());
        assert!(compile("when ~ enters, put ~ on top of your library.").is_none());
    }

    #[test]
    fn req_ing_009_declared_optional_permanent_sets() {
        let sacrifice = compile("sacrifice any number of other artifacts.").unwrap();
        assert_eq!(sacrifice["effect"][0]["op"], "SACRIFICE");
        let choice = &sacrifice["effect"][0]["choice"];
        assert_eq!(choice["upTo"], true);
        assert!(choice["max"]["COUNT"].to_string().contains("SELF"));
        let limited = compile("sacrifice up to five lands.").unwrap();
        assert_eq!(limited["effect"][0]["choice"]["max"]["LITERAL"], 5);
        let tapped = compile("tap any number of creatures you control.").unwrap();
        assert_eq!(tapped["effect"][0]["op"], "CHOOSE_FROM");
        assert_eq!(tapped["effect"][0]["choice"]["upTo"], true);
        assert!(
            compile("target opponent sacrifices any number of creatures of your choice.").is_none()
        );
    }

    #[test]
    fn req_ing_009_declared_words_are_local_to_resolution() {
        use super::super::tests::{reject, snapshot};
        for (text, kind, pred) in [
            (
                "Choose a creature type. Destroy all creatures that aren't of the chosen type.",
                "CREATURE_TYPE",
                "HAS_SUBTYPE",
            ),
            (
                "Choose a creature type. All creatures of that type get +4/-3 until end of turn.",
                "CREATURE_TYPE",
                "HAS_SUBTYPE",
            ),
            (
                "Choose a color. Tap all permanents of the chosen color.",
                "COLOR",
                "HAS_COLOR",
            ),
            (
                "Name a card. Exile all creatures with the chosen name.",
                "CARD_NAME",
                "HAS_NAME",
            ),
            (
                "Choose a creature type. Look at the top nine cards of your library. You may reveal any number of creature cards of the chosen type from among them and put them into your hand. Put the rest into your graveyard.",
                "CREATURE_TYPE",
                "HAS_SUBTYPE",
            ),
        ] {
            let value = snapshot(text);
            assert_eq!(value["effect"][0]["choice"]["kind"], kind);
            assert!(value["effect"][0]["body"].to_string().contains(pred));
        }
        reject(&[
            "Choose a color. Destroy all creatures of the chosen type.",
            "Destroy all creatures of the chosen type.",
            "Choose a creature type. Destroy target creature of the chosen type.",
            "Choose a creature type. Draw two cards.",
        ]);
    }

    #[test]
    fn req_ing_009_declared_subject_changes_choice_time() {
        let targeted =
            compile("choose target creature you control. put two +1/+1 counters on it.").unwrap();
        assert_eq!(targeted["targets"][0]["slot"], 0);
        assert_eq!(targeted["effect"][0]["objects"]["slot"], 0);
        let untargeted =
            compile("choose a creature you control, then untap that creature.").unwrap();
        assert!(untargeted.get("targets").is_none());
        assert_eq!(untargeted["effect"][0]["op"], "CHOOSE_FROM");
        assert_eq!(
            untargeted["effect"][0]["body"][0]["objects"]["var"],
            "$selection"
        );
        let opponent = compile("choose target opponent. that player loses 2 life.").unwrap();
        assert_eq!(opponent["effect"][0]["player"]["slot"], 0);
        let chosen = compile("choose an opponent at random. that opponent loses 3 life.").unwrap();
        assert!(chosen.get("targets").is_none());
        let chooser = &chosen["effect"][0];
        assert_eq!(chooser["choice"]["kind"], "PLAYER");
        assert_eq!(chooser["choice"]["random"], true);
        assert_eq!(
            chooser["choice"]["candidates"]["PLAYERS"]["ref"],
            "EACH_OPPONENT"
        );
        assert_eq!(chooser["body"][0]["player"]["var"], chooser["bind"]);
        let all = compile("choose a player. that player draws two cards.").unwrap();
        assert_eq!(
            all["effect"][0]["choice"]["candidates"]["PLAYERS"]["players"],
            "ALL_PLAYERS"
        );
        assert!(compile("choose a player. that opponent loses 2 life.").is_none());
        assert!(compile("choose target opponent. draw a card.").is_none());
        assert!(compile("choose target artifact. destroy that creature.").is_none());
        assert!(compile("choose target player. that opponent loses 2 life.").is_none());
    }

    #[test]
    fn req_ing_009_declared_choice_inside_payment_uses_only_paid_branch() {
        use super::super::tests::{reject, snapshot};
        let a = snapshot(
            "When Synthetic Probe enters, you may pay {3}. If you do, choose a color, then tap all creatures of that color.",
        );
        let payment = &a["effect"][0];
        assert_eq!(payment["op"], "UNLESS");
        assert_eq!(payment["body"], json!([]));
        assert_eq!(payment["ifPaid"][0]["bind"], "$chosenColor");
        let b = snapshot(
            "Whenever Synthetic Probe deals combat damage to a player, you may pay {2}. If you do, choose a color, then that player reveals their hand and discards all cards of that color.",
        );
        let branch = &b["effect"][0]["ifPaid"][0];
        assert_eq!(branch["choice"]["kind"], "COLOR");
        assert_eq!(branch["body"][0]["op"], "REVEAL");
        assert_eq!(branch["body"][1]["op"], "DISCARD");
        assert!(
            branch["body"][1]["count"]
                .to_string()
                .contains("$chosenColor")
        );
        reject(&[
            "You may pay {2}. If you do, choose a color, then tap all creatures of that type.",
            "You may pay {2}. If you do, choose a color, then draw a card.",
        ]);
    }

    #[test]
    fn req_ing_009_conditional_payments_lock_one_payoff() {
        let a =
            compile("you may discard a card or sacrifice a creature. if you do, tap target land.")
                .unwrap();
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let first = &a["effect"][0];
        assert_eq!(first["cost"][0]["cost"], "DISCARD");
        assert_eq!(first["body"][0]["cost"][0]["cost"], "SACRIFICE");
        assert_eq!(first["body"][0]["ifPaid"], first["ifPaid"]);
        let b = compile(
            "whenever you gain life, you may pay that much life. if you do, draw that many cards.",
        )
        .unwrap();
        assert_eq!(b["trigger"]["event"]["bind"]["amount"], "$eventAmount");
        assert_eq!(
            b["effect"][0]["cost"][0]["amount"],
            b["effect"][0]["ifPaid"][0]["count"]
        );
        let c =
            compile("you may discard up to four cards. if you do, draw that many cards.").unwrap();
        assert_eq!(c["effect"][0]["op"], "MAY");
        assert!(
            compile("whenever ~ attacks, you may pay that much life. if you do, draw a card.")
                .is_none()
        );
    }

    #[test]
    fn req_ing_009_roll_value_is_bound_only_inside_the_matching_trial() {
        for line in [
            "roll a d8. create a number of treasure tokens equal to the result.",
            "roll a d6. if the result is 2 or less, you lose that much life.",
            "roll a d4. scry x, where x is the result.",
            "roll a d12. draw cards equal to the result minus 2.",
        ] {
            let value = compile(line).unwrap_or_else(|| panic!("{line}"));
            let trial = &value["effect"][0];
            assert_eq!(trial["op"], "RANDOM_TRIAL");
            assert!(trial["body"].to_string().contains("trial.result"));
        }
        for text in [
            "draw cards equal to the result.",
            "roll a d4. draw a card. draw cards equal to the result.",
            "flip a coin. draw cards equal to the result.",
        ] {
            assert!(compile(text).is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_009_random_trial_branches() {
        let coin = compile(
            "flip a coin. if you win the flip, you gain 3 life. if you lose the flip, draw a card.",
        )
        .unwrap();
        let trial = &coin["effect"][0];
        assert_eq!(trial["action"], "FLIP_COIN");
        assert_eq!(trial["body"][0]["else"][0]["op"], "DRAW");
        let die =
            compile("roll a six-sided die. if the result is 4 or more, draw two cards.").unwrap();
        assert_eq!(die["effect"][0]["sides"], 6);
        for (event, kind) in [
            ("a player wins a coin flip", "FLIPPED_COIN"),
            ("you roll one or more dice", "ROLLED_DIE"),
        ] {
            let v = compile(&format!("whenever {event}, draw a card.")).unwrap();
            assert_eq!(v["trigger"]["event"]["kind"], kind);
        }
        assert!(compile("flip a coin. if you win the flip, you gain 1 life. if you win the flip, draw a card.").is_none());
        assert!(compile("roll a d0.").is_none());
    }

    #[test]
    fn req_ing_009_departure_cost_references() {
        for header in ["when ~ dies", "whenever another creature you control dies"] {
            let value=compile(&format!("{header}, you may exile it. if you do, return target artifact card from your graveyard to your hand.")).unwrap_or_else(||panic!("{header}"));
            assert_eq!(
                value["trigger"]["event"]["bind"]["objectAfter"],
                "$triggerSubject"
            );
            let gate = &value["effect"][0];
            assert_eq!(gate["cond"]["lhs"]["COUNT"]["zones"], json!(["GRAVEYARD"]));
            assert_eq!(
                gate["then"][0]["body"][0]["objects"]["var"],
                "$triggerSubject"
            );
            assert_eq!(gate["then"][0]["body"][1]["toZone"], "HAND");
        }
        assert!(
            compile("when one or more creatures die, you may exile it. if you do, draw a card.")
                .is_none()
        );
        let branch = "draw a card for each charge counter on ~. if it had four or more charge counters on it, you gain 3 life.";
        let activation = compile(&format!("{{3}}, exile ~: {branch}")).unwrap();
        assert_eq!(
            activation["effect"][1]["cond"]["lhs"]["ATTR"]["ref"],
            "SELF"
        );
        assert!(compile(&format!("{{3}}: {branch}")).is_none());
    }

    #[test]
    fn req_ing_009_hand_choices_are_private_before_the_action() {
        for (text, op) in [
            (
                "put two cards from your hand on top of your library in any order.",
                "MOVE",
            ),
            (
                "put a card from your hand on the bottom of your library.",
                "MOVE",
            ),
            ("reveal any number of green cards in your hand.", "REVEAL"),
            (
                "put any number of artifact cards from your hand onto the battlefield.",
                "MOVE",
            ),
            ("exile an artifact card from your hand face down.", "MOVE"),
        ] {
            let envelope = compile(text).unwrap_or_else(|| panic!("{text}"));
            let step = &envelope["effect"][0];
            assert_eq!(step["op"], op);
            assert_eq!(step["objects"]["zones"][0], "HAND");
            assert_eq!(step["choice"]["hidden"], true);
            assert_eq!(step["choice"]["upTo"] == true, text.contains("any number"));
            assert_eq!(step["faceDown"] == true, text.contains("face down"));
            if text.contains("library") {
                assert_eq!(
                    step["position"],
                    if text.contains("on top") {
                        "TOP"
                    } else {
                        "BOTTOM"
                    }
                );
            }
        }
        let all = compile("exile all the cards from your hand.").unwrap();
        assert!(all["effect"][0].get("choice").is_none());
        let discarded = compile("discard all the cards in your hand.").unwrap();
        assert_eq!(discarded["effect"][0]["op"], "DISCARD");
        assert!(
            compile("put two cards from your hand on top of your library in random order.")
                .is_none()
        );
        assert!(compile("put an unknown card from your hand onto the battlefield.").is_none());
    }

    #[test]
    fn req_ing_009_graveyard_choices_and_sets() {
        let selected =
            compile("return up to two creature cards from your graveyard to your hand.").unwrap();
        assert!(selected.get("targets").is_none());
        let step = &selected["effect"][0];
        assert_eq!(step["choice"]["upTo"], true);
        assert_eq!(step["choice"]["max"]["LITERAL"], 2);
        assert_eq!(step["objects"]["zones"][0], "GRAVEYARD");
        assert_eq!(
            step["objects"]["conditions"][0]["player"]["ref"],
            "CONTROLLER"
        );

        let all =
            compile("return all artifact cards from all graveyards to the battlefield tapped.")
                .unwrap();
        assert!(all.get("targets").is_none());
        let step = &all["effect"][0];
        assert_eq!(step["op"], "MOVE");
        assert_eq!(step["tapped"], true);
        assert!(step.get("choice").is_none());
        assert!(step.get("underControlOf").is_none());
        let moved = compile("return a creature card from a graveyard to the battlefield under your control. it gains haste.").unwrap();
        assert_eq!(moved["effect"][0]["op"], "CHOOSE_FROM");
        assert!(
            compile("return two creature cards from a graveyard to the battlefield.").is_none()
        );
        assert!(compile("return a card from a graveyard to your hand.").is_none());
        assert!(
            compile("return all sorcery cards from your graveyard to the battlefield.").is_none()
        );
        assert!(compile("return a card at random from your graveyard to your hand.").is_none());
    }

    #[test]
    fn req_ing_009_choose_from_does_not_target() {
        for text in [
            "when ~ enters, untap up to three lands.",
            "tap two untapped creatures you control.",
            "destroy a creature of your choice.",
            "exile an artifact you control.",
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert!(a.get("targets").is_none());
            let step = &a["effect"][0];
            assert_eq!(step["op"], "CHOOSE_FROM");
            assert_eq!(step["choice"]["upTo"] == true, text.contains("up to "));
            assert_eq!(
                step["choice"]["candidates"]["SELECTOR"]["zones"][0],
                "BATTLEFIELD"
            );
            assert_eq!(step["body"][0]["objects"]["var"], step["bind"]);
        }
        let a = compile("untap up to three target lands.").unwrap();
        assert_eq!(a["targets"][0]["max"], 3);
        assert_eq!(a["effect"][0]["op"], "TAP_OR_UNTAP");
        assert!(compile("destroy a creature of an opponent's choice.").is_none());
    }

    #[test]
    fn req_ing_009_source_mana_guards_have_distinct_scopes() {
        for (line, key) in [
            (
                "if mana from a treasure was spent to cast ~, draw a card.",
                "costPaid.manaFrom.treasure",
            ),
            (
                "when ~ enters, if mana from a treasure was spent to cast it, draw two cards.",
                "costPaid.manaFrom.treasure",
            ),
            (
                "whenever you cast a creature spell, if three or more mana from creatures was spent to cast it, draw three cards.",
                "costPaid.manaFrom.creature",
            ),
            (
                "{2}: if mana from a treasure was spent to activate this ability, draw a card.",
                "activation.manaFrom.treasure",
            ),
        ] {
            let a = compile(line).unwrap_or_else(|| panic!("{line}"));
            assert!(a.to_string().contains(key), "{line}: {a}");
        }
        assert!(compile("if mana from a relic was spent to cast ~, draw a card.").is_none());
        assert!(
            compile("if mana from a treasure was spent to activate this ability, draw a card.")
                .is_none()
        );
    }

    #[test]
    fn req_ing_009_mana_thresholds_follow_the_spell() {
        let line = "whenever you cast a creature spell, draw a card. if five or more mana was spent to cast that spell, draw two cards instead.";
        let trigger = compile(line).unwrap();
        let cond = &trigger["effect"][0]["cond"];
        assert_eq!(
            cond["lhs"]["HISTORY"]["MANA_SPENT_TO_CAST"]["var"],
            "$triggerSubject"
        );
        assert_eq!(cond["rhs"]["LITERAL"], 5);
        assert_eq!(
            trigger["trigger"]["event"]["bind"]["object"],
            "$triggerSubject"
        );
        let a = compile("if at least three red mana was spent to cast ~, draw two cards.").unwrap();
        let guard = &a["effect"][0]["cond"];
        assert_eq!(
            guard["lhs"]["HISTORY"]["MANA_SPENT_TO_CAST"]["color"]["name"],
            "red"
        );
        assert_eq!(guard["rhs"]["LITERAL"], 3);
        let entry = compile("if at least two mana of the same color was spent to cast ~, ~ enters with a charge counter on it.").unwrap();
        assert_eq!(entry["condition"]["op"], "OR");
        assert_eq!(
            entry["condition"]["conditions"].as_array().unwrap().len(),
            5
        );
        let colorless =
            compile("if no colored mana was spent to cast ~, you gain 4 life.").unwrap();
        assert_eq!(colorless["effect"][0]["cond"]["op"], "AND");
        for invalid in [
            "if four or more mana was spent to cast that spell, draw a card.",
            "when a creature dies, if five or more mana was spent to cast that spell, draw a card.",
            "if at least three orange mana was spent to cast ~, draw a card.",
        ] {
            assert!(compile(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn req_ing_009_attachment_and_spent_guards() {
        let text = "when ~ enters, attach it to target creature you control. that creature gains flying until end of turn.";
        let a = compile(text).unwrap();
        assert_eq!(a["effect"][0]["objects"]["ref"], "SELF");
        assert_eq!(a["effect"][0]["to"]["slot"], 0);
        assert_eq!(a["effect"][1]["effects"][0]["affected"]["slot"], 0);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let a = compile("when ~ enters, tap enchanted permanent.").unwrap();
        assert_eq!(a["effect"][0]["objects"]["ref"], "ENCHANTED");
        let a = compile("when ~ enters, sacrifice it unless {g}{g} was spent to cast it.").unwrap();
        assert_eq!(a["effect"][0]["cond"]["op"], "NOT");
        let payment = &a["effect"][0]["cond"]["condition"];
        assert_eq!(
            payment["lhs"]["HISTORY"]["MANA_SPENT_TO_CAST"]["color"]["name"],
            "green"
        );
        assert_eq!(payment["rhs"]["LITERAL"], 2);
        assert_eq!(a["effect"][0]["then"][0]["op"], "SACRIFICE");
        assert!(
            compile(
                "whenever another creature enters, sacrifice it unless {g} was spent to cast it."
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_same_object_survives_untap_and_restriction() {
        for kind in ["creature", "permanent"] {
            let text = format!(
                "gain control of target {kind} until end of turn. untap that {kind}. it gains haste until end of turn."
            );
            let value = compile(&text).unwrap_or_else(|| panic!("{text}"));
            let effects = &value["effect"];
            assert_eq!(value["targets"].as_array().unwrap().len(), 1);
            assert_eq!(effects[1]["objects"]["slot"], 0);
            assert_eq!(effects[2]["effects"][0]["affected"]["slot"], 0);
        }
        let text = "target creature gets +2/+3 until end of turn and can't be blocked this turn.";
        let value = compile(text).unwrap();
        let effects = &value["effect"][0]["effects"];
        assert_eq!(effects[0]["affected"], effects[1]["attackers"]);
        assert_eq!(effects[1]["kind"], "BLOCK_RESTRICTION");
        assert_eq!(value["targets"].as_array().unwrap().len(), 1);
        assert!(
            compile(
                "target creature gets +2/+1 until your next turn and can't be blocked this turn."
            )
            .is_none()
        );
        assert!(compile("tap target creature. exile that creature. untap it.").is_none());
    }

    #[test]
    fn req_ing_009_followup_uses_entered_object() {
        let pre = "return target creature card from your graveyard to the battlefield.";
        let a = compile(&format!(
            "{pre} if it's a wolf, put two +1/+1 counters on it."
        ))
        .unwrap();
        let moved = &a["effect"][1]["objects"];
        assert_eq!(moved["ref"], "REMEMBERED");
        let follow = &a["effect"][2];
        assert_eq!(follow["op"], "IF");
        assert_eq!(
            follow["cond"]["lhs"]["COUNT"]["conditions"][0]["key"],
            moved["key"]
        );
        assert_eq!(follow["then"][0]["objects"], *moved);
        assert!(compile(&format!("{pre} if it's a nonvocabularyterm, draw a card.")).is_none());
        let a = compile(&format!(
            "{pre} that creature explores, then it explores again."
        ))
        .unwrap();
        assert_eq!(a["effect"][2]["then"].as_array().unwrap().len(), 2);
        let a = compile(&format!(
            "{pre} put a charge counter on it. it gains flying until your next turn."
        ))
        .unwrap();
        assert_eq!(a["effect"][3]["duration"]["kind"], "UNTIL_YOUR_NEXT_TURN");
    }

    #[test]
    fn req_ing_009_grant_after_move_uses_new_identity() {
        let text = "return target creature card from your graveyard to the battlefield. it gains haste until end of turn. exile it at the beginning of the next end step.";
        let value = compile(text).unwrap();
        let body = &value["effect"];
        assert_eq!(body[0]["objects"]["slot"], 0);
        assert_eq!(body[1]["objects"]["ref"], "REMEMBERED");
        assert_eq!(body[2]["effects"][0]["affected"], body[1]["objects"]);
        assert_eq!(
            body[3]["then"][0]["captures"]["$scheduledObjects"],
            body[1]["objects"]
        );
        let copy=compile("create a token that's a copy of target creature. it gains haste. sacrifice it at end of combat.").unwrap();
        assert_eq!(copy["effect"][1]["duration"]["kind"], "PERMANENT");
        assert!(
            compile(
                "return target creature card from your graveyard to your hand. it gains haste."
            )
            .is_none()
        );
        assert!(compile("return target creature card from your graveyard to the battlefield. exile that token at end of combat.").is_none());
    }

    #[test]
    fn req_ing_009_delayed_exile_tracks_the_same_arrival() {
        let tail = "exile it at the beginning of the next end step. if it would leave the battlefield, exile it instead of putting it anywhere else.";
        let line = format!(
            "you may put a creature card from your hand onto the battlefield. it gains vigilance, flying, and haste. {tail}"
        );
        let placed = compile(&line).unwrap();
        let steps = &placed["effect"][0]["body"];
        let arriving = &steps[0]["body"][1]["objects"];
        assert_eq!(steps[1]["effects"].as_array().unwrap().len(), 3);
        assert_eq!(steps[2]["effects"][0]["action"], "EXILE_IF_LEAVES");
        assert_eq!(&steps[2]["effects"][0]["objects"], arriving);
        assert_eq!(
            &steps[3]["then"][0]["captures"]["$scheduledObjects"],
            arriving
        );
        assert!(compile(&line.replace("exile it at", "destroy it at")).is_none());
        assert!(
            compile(&line.replace("would leave the battlefield", "would enter a graveyard"))
                .is_none()
        );
    }

    #[test]
    fn req_ing_009_delayed_return_and_hand_entry() {
        let back=compile("when ~ dies, return it to the battlefield tapped at the beginning of the next end step.").unwrap();
        assert_eq!(
            back["trigger"]["event"]["bind"]["objectAfter"],
            "$triggerSubject"
        );
        let delay = &back["effect"][0];
        assert_eq!(
            delay["captures"]["$scheduledReturning"]["var"],
            "$triggerSubject"
        );
        assert_eq!(delay["effect"][0]["objects"]["var"], "$scheduledReturning");
        assert_eq!(delay["effect"][0]["tapped"], true);
        let placed=compile("you may put a creature card from your hand onto the battlefield. that creature gains flying and haste. sacrifice that creature at the beginning of the next end step.").unwrap();
        let steps = &placed["effect"][0]["body"];
        assert_eq!(steps[0]["choice"]["hidden"], true);
        assert_eq!(steps[1]["effects"].as_array().unwrap().len(), 2);
        assert_eq!(
            steps[2]["then"][0]["captures"]["$scheduledObjects"],
            steps[0]["body"][1]["objects"]
        );
        let activated=compile("{2}: ~ gets +1/+1 until end of turn. sacrifice it at the beginning of the next end step.").unwrap();
        assert_eq!(
            activated["effect"][1]["then"][0]["captures"]["$scheduledObjects"]["ref"],
            "SELF"
        );
        assert!(
            compile("when ~ attacks, return it to the battlefield at end of combat.").is_none()
        );
        assert!(compile("return target artifact card from your graveyard to the battlefield. that creature gains haste.").is_none());
    }

    #[test]
    fn req_ing_009_delayed_subjects_are_captured_now() {
        for (text, subject, step) in [
            (
                "when ~ attacks, sacrifice it at end of combat.",
                "BOUND",
                "END_OF_COMBAT",
            ),
            (
                "whenever ~ blocks a creature, destroy that creature at end of combat.",
                "BOUND",
                "END_OF_COMBAT",
            ),
            (
                "when ~ dies, return it to its owner's hand at the beginning of your next end step.",
                "BOUND",
                "END",
            ),
            (
                "target creature gets +1/+1 until end of turn. exile it at the beginning of the next upkeep.",
                "TARGET",
                "UPKEEP",
            ),
        ] {
            let value = compile(text).unwrap_or_else(|| panic!("{text}"));
            let delay = value["effect"].as_array().unwrap().last().unwrap();
            assert_eq!(delay["op"], "CREATE_DELAYED_TRIGGER");
            assert_eq!(delay["captures"]["$scheduledObjects"]["ref"], subject);
            assert_eq!(delay["trigger"]["step"], step);
            assert_eq!(delay["oneShot"], true);
        }
        for (text, map) in [
            (
                "create two 1/1 green creature tokens. sacrifice them at the beginning of the next end step.",
                "modifiers",
            ),
            (
                "create a token that's a copy of target creature. exile that token at end of combat.",
                "except",
            ),
        ] {
            let value = compile(text).unwrap_or_else(|| panic!("{text}"));
            let effect = &value["effect"];
            let delay = &effect[1]["then"][0];
            assert_eq!(delay["op"], "CREATE_DELAYED_TRIGGER");
            assert_eq!(
                delay["captures"]["$scheduledObjects"]["key"],
                effect[0][map]["rememberAs"]
            );
        }
        for text in [
            "sacrifice it at end of combat.",
            "create two 1/1 green creature tokens. sacrifice it at end of combat.",
            "when ~ attacks, exile those tokens at end of combat.",
            "when ~ attacks, sacrifice it at end of combat if you control a test object.",
        ] {
            assert!(compile(text).is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_009_redraw_uses_actual_discards() {
        for text in [
            "discard your hand, then draw that many cards.",
            "discard all the cards in your hand, then draw that many cards.",
            "discard any number of cards, then draw that many cards plus one.",
            "discard up to three cards. draw that many cards.",
        ] {
            let envelope = compile(text).unwrap_or_else(|| panic!("{text}"));
            let pair = &envelope["effect"][0]["body"];
            assert_eq!(pair[0]["op"], "DISCARD");
            assert_eq!(
                pair[0]["choice"]["upTo"] == true,
                text.contains("any number") || text.contains("up to")
            );
            assert_eq!(pair[1]["op"], "DRAW");
            assert!(
                pair[1]["count"]
                    .to_string()
                    .contains("resolution.action.discarded.card")
            );
            assert_eq!(
                pair[1]["count"]["MATH"]["op"] == "ADD",
                text.contains("plus")
            );
        }
        assert!(compile("draw that many cards plus one.").is_none());
        assert!(compile("discard any number of cards at random.").is_none());
    }

    #[test]
    fn req_ing_009_measured_followup_requires_its_action() {
        for (text, key) in [
            (
                "each opponent loses 2 life. you gain life equal to the life lost this way.",
                "resolution.lifeLostThisWay",
            ),
            (
                "~ deals 2 damage to target creature. you gain life equal to the damage dealt this way.",
                "resolution.action.damage",
            ),
            (
                "discard two cards. draw a card for each card discarded this way.",
                "resolution.action.discarded.card",
            ),
            (
                "destroy all creatures. you gain 3 life for each creature destroyed this way.",
                "resolution.action.destroyed.creature",
            ),
            (
                "mill four cards. draw a card for each creature card milled this way.",
                "resolution.action.milled.creature_card",
            ),
        ] {
            let envelope = compile(text).unwrap_or_else(|| panic!("{text}"));
            let step = &envelope["effect"][0];
            assert_eq!(step["op"], "REPEAT");
            assert!(step["body"][1].to_string().contains(key));
        }
        for text in [
            "mill two cards. put a charge counter on ~ for each card milled this way.",
            "destroy all creatures. for each creature destroyed this way, create a treasure token.",
            "tap two creatures you control. for each creature tapped this way, draw a card.",
        ] {
            let envelope = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert!(
                envelope["effect"][0]["body"][1]["count"]
                    .to_string()
                    .contains("resolution.action."),
                "{text}: {envelope}"
            );
        }
        assert!(compile("you gain life equal to the life lost this way.").is_none());
        assert!(compile("discard two cards. draw a card for each card milled this way.").is_none());
        assert!(compile("mill two cards. draw a card for each card destroyed this way.").is_none());
    }

    #[test]
    fn req_ing_009_optional_form_keeps_targets_on_announcement() {
        let spell=compile("you may have target land you control become a 2/4 artifact creature until end of turn.").unwrap();
        assert_eq!(spell["targets"][0]["min"], 1);
        assert_eq!(spell["effect"][0]["op"], "MAY");
        assert_eq!(
            spell["effect"][0]["body"][0]["op"],
            "CREATE_CONTINUOUS_EFFECT"
        );
        assert!(
            compile("you may have target creature become a copy of something unknown.").is_none()
        );
    }

    #[test]
    fn req_ing_009_copy_activation_requires_a_stack_object() {
        for line in [
            "whenever you activate an exhaust ability that isn't a mana ability, copy it. you may choose new targets for the copy.",
            "whenever you activate a loyalty ability, copy that ability.",
            "whenever you activate a loyalty ability of enchanted luminary, copy that ability.",
            "whenever an ability of equipped creature is activated, if it isn't a mana ability, copy that ability.",
            "whenever you activate an ability that targets a creature or player, copy that ability.",
        ] {
            let ast = compile(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(
                ast["trigger"]["event"]["bind"]["stackAbility"],
                "$triggerSubject"
            );
            assert_eq!(ast["effect"][0]["objects"]["var"], "$triggerSubject");
        }
        assert!(compile("whenever you activate a mana ability, copy it.").is_none());
        assert!(compile("whenever you cast a spell, copy that ability.").is_none());
    }

    #[test]
    fn req_ing_009_activation_paid_cost_binds_amount_to_its_own_activation() {
        let life=compile("whenever you activate an ability that isn't a mana ability, if life was paid to activate it, you may pay that much life again. if you do, copy that ability.").unwrap();
        assert_eq!(life["trigger"]["event"]["filters"]["lifePaid"], true);
        assert_eq!(life["trigger"]["event"]["bind"]["amount"], "$eventAmount");
        assert_eq!(
            life["effect"][0]["cost"][0]["amount"]["MEMORY"],
            "event.amount"
        );
        let sacrifice=compile("whenever you activate an ability of an artifact that isn't a mana ability, if one or more permanents were sacrificed to activate it, you may copy that ability.").unwrap();
        assert_eq!(sacrifice["trigger"]["event"]["filters"]["sacrificed"], true);
        assert!(
            compile("when ~ enters, if life was paid to activate it, copy that ability.").is_none()
        );
    }

    #[test]
    fn req_ing_009_library_resolution_cost_preserves_zone() {
        let spell=compile("tap target land. you may put a card from your hand on the bottom of your library. if you do, draw a card.").unwrap();
        let step = &spell["effect"][1];
        assert_eq!(step["cost"][0]["cost"], "PUT_IN_LIBRARY");
        assert_eq!(step["cost"][0]["zone"], "HAND");
        assert_eq!(step["cost"][0]["bottom"], true);
        assert_eq!(step["ifPaid"][0]["op"], "DRAW");
    }

    #[test]
    fn req_ing_009_inability_is_not_an_optional_choice() {
        for line in [
            "at the beginning of your upkeep, sacrifice another creature. if you can't, sacrifice ~.",
            "at the beginning of your upkeep, discard a card. if you can't, you lose 2 life.",
        ] {
            let a = compile(line).unwrap_or_else(|| panic!("{line}"));
            let step = &a["effect"][0];
            assert_eq!(step["mandatory"], true);
            assert_eq!(step["body"].as_array().unwrap().len(), 1);
            assert!(step.get("ifPaid").is_none());
        }
        assert!(compile("sacrifice two creatures. if you can't, draw a card.").is_none());
        assert!(compile("you may discard a card. if you can't, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_delayed_resolution_payments_keep_cost_and_result() {
        let line =
            "at the beginning of your next upkeep, pay {2}{U}. if you don't, you lose 3 life.";
        let delayed = compile(line).unwrap();
        let trigger = &delayed["effect"][0];
        assert_eq!(trigger["op"], "CREATE_DELAYED_TRIGGER");
        assert_eq!(trigger["oneShot"], true);
        assert_eq!(trigger["trigger"]["step"], "UPKEEP");
        assert_eq!(trigger["trigger"]["whose"]["ref"], "CONTROLLER");
        let step = &trigger["effect"][0];
        assert_eq!(step["mandatory"], true);
        assert_eq!(step["cost"][0]["mana"], "{2}{U}");
        assert_eq!(step["body"][0]["op"], "LOSE_LIFE");
        let optional = compile(
            "at the beginning of the next end step, you may pay {1}. if you do, tap target land.",
        )
        .unwrap();
        assert!(optional.get("targets").is_none());
        let trigger = &optional["effect"][0];
        assert_eq!(trigger["targets"].as_array().unwrap().len(), 1);
        assert!(trigger["effect"][0].get("mandatory").is_none());
        assert_eq!(trigger["effect"][0]["ifPaid"][0]["op"], "TAP_OR_UNTAP");
        assert!(compile("pay {X}. if you don't, you lose 1 life.").is_none());
        assert!(compile("pay {1}{R}. if you don't, invent a payment.").is_none());
    }

    #[test]
    fn req_ing_009_battlefield_set_preserves_prior_membership() {
        let a =
            compile("creatures you control get +1/+1 until end of turn. untap those creatures.")
                .unwrap();
        let ops = &a["effect"];
        assert_eq!(ops[0]["op"], "REMEMBER");
        assert_eq!(ops[0]["objects"], ops[1]["effects"][0]["affected"]);
        assert_eq!(ops[0]["key"], ops[2]["objects"]["key"]);
        assert!(a.get("targets").is_none());
        let b = compile("untap all creatures you control. they gain flying until end of turn.")
            .unwrap();
        assert_eq!(
            b["effect"][2]["effects"][0]["affected"]["ref"],
            "REMEMBERED"
        );
        let c=compile("creatures you control get +1/+1 until end of turn. if you control a land, those creatures get +2/+2 until end of turn instead.").unwrap();
        let cond = &c["effect"][0];
        assert_eq!(cond["op"], "IF");
        assert_eq!(
            cond["then"][0]["effects"][0]["affected"],
            cond["else"][0]["effects"][0]["affected"]
        );
        assert!(
            compile("untap all lands you control. those creatures gain flying until end of turn.")
                .is_none()
        );
        assert!(
            compile("untap all creatures you control. draw a card. tap those creatures.").is_none()
        );
    }

    #[test]
    fn req_ing_009_first_payer_keeps_one_outcome() {
        let line =
            "when you cast ~, any player may discard two cards. if a player does, counter ~.";
        let step = &compile(line).unwrap()["effect"][0];
        assert_eq!(step["payer"]["players"], "ALL_PLAYERS");
        assert_eq!(step["firstPayer"], "$firstPayer");
        assert_eq!(step["cost"][0]["count"]["LITERAL"], 2);
        assert_eq!(step["ifPaid"][0]["objects"]["ref"], "SELF");
        let line = "when ~ enters, any opponent may sacrifice two artifacts of their choice. if they do, tap ~.";
        let step = &compile(line).unwrap()["effect"][0];
        assert_eq!(step["payer"]["ref"], "EACH_OPPONENT");
        assert_eq!(step["cost"][0]["count"]["LITERAL"], 2);
        assert_eq!(step["ifPaid"][0]["op"], "TAP_OR_UNTAP");
        for line in [
            "unless any player pays {3}, you gain 1 life.",
            "any opponent may pay 4 life. if no one does, you gain 1 life.",
        ] {
            let step = &compile(line).unwrap()["effect"][0];
            assert_eq!(step["body"][0]["op"], "GAIN_LIFE");
            assert!(step.get("ifPaid").is_none());
        }
        assert!(
            compile("when ~ enters, any player may pay 1 life. if a player does, counter ~.")
                .is_none()
        );
        assert!(compile("any player may pay 3 life. if no opponent does, tap ~.").is_none());
    }

    #[test]
    fn req_ing_009_local_payment_x() {
        let line = "you may pay {x}, where x is the number of creatures you control. if you do, you gain x life.";
        let step = &compile(line).unwrap()["effect"][0];
        assert_eq!(step["cost"][0]["mana"], "{X}");
        assert!(step["costX"].get("COUNT").is_some());
        assert_eq!(step["ifPaid"][0]["amount"], "X");
        let line = "whenever you cast a spell, you may pay x life, where x is that spell's mana value. if you do, draw a card.";
        let step = &compile(line).unwrap()["effect"][0];
        assert_eq!(step["cost"][0]["amount"], "X");
        assert!(step["costX"].to_string().contains("$triggerSubject"));
        let line = "whenever you gain life, you may pay {x}, where x is less than or equal to the amount of life you gained. if you do, you gain x life.";
        let choice = &compile(line).unwrap()["effect"][0];
        assert_eq!(choice["choice"]["max"]["MEMORY"], "event.amount");
        assert_eq!(
            choice["body"][0]["costX"]["MEMORY"],
            "resolution.number.$quantity"
        );
        assert!(
            compile("you may pay {x}, where x is some number. if you do, draw a card.").is_none()
        );
        assert!(
            compile(
                "you may pay {x}, where x is ~'s power. if you do, tap up to x target creatures."
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_required_resolution_payment() {
        for (text, cost) in [
            ("sacrifice ~. if you do, draw a card.", "SACRIFICE"),
            (
                "when ~ enters, exile it. if you do, you gain 1 life.",
                "EXILE_FROM_ZONE",
            ),
            (
                "return ~ to its owner's hand. if you do, draw a card.",
                "RETURN_TO_HAND",
            ),
            ("discard a card. if you do, draw two cards.", "DISCARD"),
            (
                "remove a charge counter from ~. if you do, you gain 1 life.",
                "REMOVE_COUNTERS",
            ),
        ] {
            let envelope = compile(text).unwrap_or_else(|| panic!("{text}"));
            let step = &envelope["effect"][0];
            assert_eq!(step["op"], "UNLESS");
            assert_eq!(step["mandatory"], true);
            assert_eq!(step["cost"][0]["cost"], cost);
            assert_eq!(step["ifPaid"].as_array().unwrap().len(), 1);
        }
        let trigger = compile("sacrifice ~. when you do, destroy target artifact.").unwrap();
        assert!(trigger.get("targets").is_none());
        let step = &trigger["effect"][0];
        assert_eq!(step["op"], "REFLEXIVE_TRIGGER");
        assert_eq!(step["ifActionTaken"][0]["op"], "SACRIFICE");
        assert_eq!(step["targets"].as_array().unwrap().len(), 1);
        assert!(compile("discard two cards. if you do, draw a card.").is_none());
        assert!(compile("sacrifice it. if you do, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_optional_actor_and_conditional_cost() {
        for (action, op) in [
            ("target player draw two cards", "DRAW"),
            ("target opponent discard a card", "DISCARD"),
            ("each opponent mill three cards", "MILL"),
            ("target player lose 2 life", "LOSE_LIFE"),
            ("~ fight target creature", "FIGHT"),
        ] {
            let text = format!("you may have {action}.");
            let envelope = compile(&text).unwrap_or_else(|| panic!("{text}"));
            let effect = &envelope["effect"][0];
            assert_eq!(effect["op"], "MAY");
            assert_eq!(effect["player"]["ref"], "CONTROLLER");
            assert_eq!(effect["body"][0]["op"], op);
        }
        let price =
            compile("you may remove two charge counters from ~. if you do, draw a card.").unwrap();
        let effect = &price["effect"][0];
        assert_eq!(effect["op"], "UNLESS");
        assert_eq!(effect["cost"][0]["cost"], "REMOVE_COUNTERS");
        assert_eq!(effect["ifPaid"][0]["op"], "DRAW");
        let condition = compile("discard a card unless you control an artifact.").unwrap();
        assert_eq!(condition["effect"][0]["op"], "IF");
        assert_eq!(condition["effect"][0]["cond"]["op"], "NOT");
        assert!(compile("you may have it draw two cards.").is_none());
        assert!(compile("draw a card unless you control an unknown.").is_none());
    }

    #[test]
    fn req_ing_009_damage_and_assignment_share_one_decision() {
        let text = "whenever ~ becomes blocked, you may have it deal damage equal to its power to target creature. if you do, ~ assigns no combat damage this turn.";
        let value = compile(text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(value["targets"].as_array().unwrap().len(), 1);
        let action = &value["effect"][0];
        assert_eq!(action["op"], "MAY");
        assert_eq!(action["body"][0]["op"], "BITE");
        let follow = &action["body"][1];
        assert_eq!(follow["duration"]["kind"], "UNTIL_END_OF_TURN");
        assert_eq!(follow["effects"][0]["assignment"], "NONE");
        assert_eq!(follow["effects"][0]["objects"]["ref"], "SELF");
        assert!(compile(&text.replace("this turn", "next game")).is_none());
        let forced = compile(
            "target creature assigns its combat damage this turn as though it weren't blocked.",
        )
        .unwrap();
        assert_eq!(
            forced["effect"][0]["effects"][0]["assignment"],
            "AS_UNBLOCKED"
        );
    }

    #[test]
    fn req_ing_009_optional_subject_does_damage() {
        for (text, source) in [
            (
                "when ~ enters, you may have ~ deal 3 damage to target player.",
                "SELF",
            ),
            (
                "when ~ dies, you may have it deal 1 damage to target creature.",
                "SELF",
            ),
            (
                "when another creature enters, you may have it deal 2 damage to target opponent.",
                "BOUND",
            ),
            (
                "you may have target creature deal 1 damage to you.",
                "TARGET",
            ),
        ] {
            let value = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(value["targets"].as_array().unwrap().len(), 1);
            assert_eq!(value["effect"][0]["op"], "MAY");
            assert_eq!(value["effect"][0]["body"][0]["source"]["ref"], source);
        }
        assert!(compile("you may have it deal 1 damage to you.").is_none());
        assert!(compile("you may have target creature get -2/-1 until end of turn.").is_some());
    }

    #[test]
    fn req_ing_009_payment_source_is_a_unique_live_permanent() {
        for (price, cost) in [
            ("sacrifice it", "SACRIFICE"),
            ("return it to its owner's hand", "RETURN_TO_HAND"),
            ("exile it", "EXILE_FROM_ZONE"),
        ] {
            let value=compile(&format!("whenever ~ deals combat damage to a player, you may {price}. if you do, that player discards a card.")).unwrap_or_else(||panic!("{price}"));
            let fee = &value["effect"][0]["cost"][0];
            assert_eq!(fee["cost"], cost);
            assert_eq!(fee["selector"], json!({"ref":"SELF"}));
            assert_eq!(value["effect"][0]["ifPaid"][0]["op"], "DISCARD");
        }
        let yard=compile("whenever a creature you control dies while ~ is in your graveyard, you may pay {1}. if you do, draw a card.").unwrap();
        assert_eq!(yard["functionsIn"], json!(["GRAVEYARD"]));
        assert!(yard.get("interveningIf").is_none());
        for event in [
            "when ~ dies",
            "whenever ~ deals damage to a creature",
            "when another artifact enters",
            "at the beginning of your upkeep",
        ] {
            assert!(
                compile(&format!(
                    "{event}, you may sacrifice it. if you do, draw a card."
                ))
                .is_none(),
                "{event}"
            );
        }
    }

    #[test]
    fn req_ing_009_payment_alternatives_and_compound_prices() {
        let pair=compile("you may pay {1}{g} and 2 life. if you do, draw two cards. if you don't, discard a card.").unwrap();
        let op = &pair["effect"][0];
        assert_eq!(pair["effect"].as_array().unwrap().len(), 1);
        assert_eq!(op["cost"][0]["cost"], "PAY_MANA");
        assert_eq!(op["cost"][1]["cost"], "PAY_LIFE");
        assert_eq!(op["body"][0]["op"], "DISCARD");
        assert_eq!(op["ifPaid"][0]["op"], "DRAW");
        let reverse = compile(
            "you may pay {2}. if you don't, you lose 2 life. otherwise, you may draw a card.",
        )
        .unwrap();
        assert_eq!(reverse["effect"][0]["ifPaid"][0]["op"], "MAY");
        let reflex =
            compile("you may pay {1} and 2 life. when you do, tap target creature.").unwrap();
        assert_eq!(reflex["effect"][0]["payment"].as_array().unwrap().len(), 2);
        assert!(reflex.get("targets").is_none());
        assert!(
            compile("you may pay {2}. if you do, draw a card. if you do, you gain 2 life.")
                .is_none()
        );
        assert!(compile("you may pay {1} and an unknown price. if you do, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_payment_trigger_announces_targets_later() {
        for cost in ["{2}", "2 life"] {
            let value = compile(&format!(
                "you may pay {cost}. when you do, tap target creature."
            ))
            .unwrap();
            let trigger = &value["effect"][0];
            assert!(value.get("targets").is_none());
            assert_eq!(trigger["op"], "REFLEXIVE_TRIGGER");
            assert_eq!(trigger["payment"].as_array().unwrap().len(), 1);
            assert!(trigger.get("ifActionTaken").is_none());
            assert_eq!(trigger["targets"].as_array().unwrap().len(), 1);
            let immediate =
                compile(&format!("you may pay {cost}. if you do, draw a card.")).unwrap();
            assert_eq!(immediate["effect"][0]["op"], "UNLESS");
        }
    }

    /// REQ-ING-009, CR 120.8. A damaged permanent is a resolution
    /// result. A named target is fixed even if the damage was prevented.
    #[test]
    fn req_ing_009_follow_damage_redirects_only_the_recipients() {
        for (kind, action) in [
            ("creature", "EXILE_IF_CREATURE_DIES"),
            ("permanent", "EXILE_IF_DIES"),
        ] {
            for recipient in ["any target", "each creature", "target creature or luminary"] {
                let input = format!(
                    "~ deals 2 damage to {recipient}. if a {kind} dealt damage this way would die this turn, exile it instead."
                );
                let value = compile(&input).expect(&input);
                let flow = &value["effect"][0];
                assert_eq!(flow["op"], "FOLLOW_DAMAGE", "{value}");
                assert_eq!(flow["body"][1]["effects"][0]["action"], action);
                assert_eq!(
                    flow["bind"],
                    flow["body"][1]["effects"][0]["objects"]["var"]
                );
            }
        }
        assert!(compile("draw a card. if a creature dealt damage this way would die this turn, exile it instead.").is_none());
    }

    #[test]
    fn req_ing_009_exile_on_death_requires_matching_target() {
        for first in [
            "~ deals 2 damage to target creature",
            "target creature gets -1/-1 until end of turn",
        ] {
            let value = compile(&format!(
                "{first}. if that creature would die this turn, exile it instead."
            ))
            .unwrap();
            let rule = &value["effect"][0]["body"][1]["effects"][0];
            assert_eq!(rule["objects"]["slot"], 0);
            assert_eq!(rule["action"], "EXILE_IF_DIES");
        }
        assert!(compile("~ deals 1 damage to target player. if that creature would die this turn, exile it instead.").is_none());
    }

    #[test]
    fn req_ing_009_ability_resolution_ordinals_are_scoped() {
        let text = "whenever a land you control enters, you gain 2 life if this is the first time this ability has resolved this turn. if it's the second time, draw a card.";
        let ast = compile(text).expect("ordered conditions");
        for (index, n) in [1, 2].into_iter().enumerate() {
            let test = &ast["effect"][index]["cond"];
            assert_eq!(test["lhs"]["MEMORY"], "ability.resolutionThisTurn.sample");
            assert_eq!(test["rhs"]["LITERAL"], n);
        }
        let ast = compile("{2}: draw a card. if this is the first or second time this ability has resolved this turn, you gain 1 life.").expect("activated");
        assert_eq!(ast["effect"][1]["cond"]["cmp"], "LE");
        assert!(
            compile("if this is the third time this ability has resolved this turn, draw a card.")
                .is_none()
        );
        assert!(compile("{2}: if it's the second time, draw a card.").is_none());
        assert!(
            compile(
                "{2}: if this is the third time this ability has resolved this game, draw a card."
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_immediate_condition_recognizes_the_same_single_target() {
        for text in [
            "target creature gets +2/+1 until end of turn. if it's a warrior, it also gains haste until end of turn.",
            "tap target permanent. if it's an artifact, draw a card.",
            "tap target land. if it's not a creature, draw a card.",
        ] {
            let ast = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
            assert_eq!(
                ast["effect"][1]["cond"]["lhs"]["COUNT"]["conditions"][0]["slot"],
                0
            );
        }
        for (condition, attribute) in [
            ("its power is 3 or greater", "POWER"),
            ("it has mana value 3 or more", "MANA_VALUE"),
            ("that creature's toughness is at least 3", "TOUGHNESS"),
        ] {
            let text = format!("tap target creature. if {condition}, draw a card.");
            let ast = compile(&text).unwrap_or_else(|| panic!("{text}"));
            let gate = &ast["effect"][1]["cond"];
            assert_eq!(gate["lhs"]["ATTR"]["slot"], 0);
            assert_eq!(gate["lhs"]["ATTR"]["attr"], attribute);
            assert_eq!(gate["cmp"], "GE");
        }
        assert!(
            compile("tap up to two target creatures. if it's a warrior, draw a card.").is_none()
        );
        assert!(compile("if its power is 3 or greater, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_runtime_condition_checks_the_named_object() {
        let a = compile("if ~ is tapped, draw a card.").unwrap();
        assert_eq!(
            a["effect"][0]["cond"]["lhs"]["COUNT"]["conditions"][0]["ref"],
            "SELF"
        );
        let b=compile("put a charge counter on target artifact. then if it has two or more charge counters on it, draw a card.").unwrap();
        let attr = &b["effect"][1]["cond"]["lhs"]["ATTR"];
        assert_eq!(attr["ref"], "TARGET");
        assert_eq!(attr["slot"], 0);
        assert_eq!(attr["attr"]["COUNTERS"], "charge");
        let c=compile("whenever another creature you control attacks, put a charge counter on it. then if it has three or more charge counters on it, you gain 2 life.").unwrap();
        assert_eq!(c["effect"][0]["objects"]["var"], "$triggerSubject");
        assert_eq!(
            c["effect"][1]["cond"]["lhs"]["ATTR"]["var"],
            "$triggerSubject"
        );
        let d =
            compile("tap target creature. if that creature is attacking, draw a card.").unwrap();
        assert_eq!(
            d["effect"][1]["cond"]["lhs"]["COUNT"]["conditions"][0]["slot"],
            0
        );
        let e = compile("if enchanted creature has flying, draw a card.").unwrap();
        assert_eq!(
            e["effect"][0]["cond"]["lhs"]["COUNT"]["conditions"][0]["ref"],
            "ENCHANTED"
        );
        assert!(compile("if it has two or more charge counters on it, draw a card.").is_none());
        assert!(compile("tap up to two target artifacts. then if it has a charge counter on it, draw a card.").is_none());
    }

    /// REQ-ING-009. CR 115.3, 601.2c, 702.33. A paid kicker adds
    /// a second distinct target. It never changes the base target.
    #[test]
    fn req_ing_009_kicker_can_link_another_target() {
        for line in [
            "destroy target land. if ~ was kicked, destroy another target land.",
            "return target nonland permanent to its owner's hand. if ~ was kicked, return another target nonland permanent to its owner's hand.",
            "return target creature card from your graveyard to your hand. you gain 2 life. if ~ was kicked, return another target permanent card from your graveyard to your hand.",
        ] {
            let ast = compile(line).unwrap_or_else(|| panic!("{line}"));
            let slots = &ast["targets"];
            assert!(slots[0].get("ifCost").is_none());
            assert_eq!(slots[1]["ifCost"], "KICKED");
            assert_eq!(slots[1]["previous"], "DIFFERENT");
        }
    }

    #[test]
    fn req_ing_009_resolution_threshold_reads_announced_x() {
        for (predicate, op) in [
            ("four or more", "GE"),
            ("4 or greater", "GE"),
            ("at least 4", "GE"),
            ("less than 4", "LT"),
            ("greater than 4", "GT"),
            ("4 or less", "LE"),
            ("4", "EQ"),
        ] {
            let rule = format!("~ deals x damage to target creature. if x is {predicate}, scry 2.");
            let ast = compile(&rule).unwrap_or_else(|| panic!("{rule}"));
            assert_eq!(
                ast["effect"][1]["cond"],
                json!({"pred":"COMPARE",
                "cmp":op,"lhs":"X","rhs":{"LITERAL":4}})
            );
        }
        let added = compile("draw x cards. if x is 3 or more, also tap target creature.").unwrap();
        assert!(added["targets"][0].get("ifCost").is_none());
        assert!(compile("if x is x or more, draw a card.").is_none());
    }

    #[test]
    fn req_ing_009_kicked_damage_uses_spell_not_its_target() {
        for text in [
            "~ deals 1 damage to any target. if ~ was kicked, it deals 2 damage to another target.",
            "~ deals 2 damage to target creature. if ~ was kicked, it also deals 3 damage to target player or luminary.",
            "return target creature to its owner's hand. if ~ was kicked, it deals 1 damage to another target creature.",
        ] {
            let ability = compile(text).unwrap_or_else(|| panic!("{text}"));
            let op = &ability["effect"][1]["then"][0];
            assert_eq!(op["source"]["ref"], "SELF", "{ability}");
            assert_eq!(ability["targets"][1]["ifCost"], "KICKED", "{ability}");
            if text.contains("another target") {
                assert_eq!(ability["targets"][1]["previous"], "DIFFERENT");
            }
        }
        assert!(compile("~ deals 2 damage to another target.").is_none());
    }

    #[test]
    fn req_ing_009_gift_and_bargain_choose_announced_targets() {
        for (clause, positive, negative, key) in [
            ("the gift was promised", "GIFT", "NOT_GIFT", "gift"),
            ("the gift wasn't promised", "NOT_GIFT", "GIFT", "gift"),
            ("~ was bargained", "BARGAINED", "NOT_BARGAINED", "bargain"),
            (
                "~ was cast using teamwork",
                "TEAMWORK",
                "NOT_TEAMWORK",
                "teamwork",
            ),
        ] {
            let unless = compile(&format!("tap target artifact unless {clause}.")).unwrap();
            assert_eq!(unless["targets"][0]["ifCost"], negative);
            assert_eq!(unless["effect"][0]["cond"]["op"], "NOT");
            let text = format!("tap target artifact. if {clause}, untap target land instead.");
            let ast = compile(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(ast["targets"][0]["ifCost"], negative, "{text}");
            assert_eq!(ast["targets"][1]["ifCost"], positive, "{text}");
            assert_eq!(
                ast["effect"][0]["cond"]["lhs"]["MEMORY"],
                format!("costPaid.{key}")
            );
        }
    }

    #[test]
    fn req_ing_009_kicker_chooses_announced_targets() {
        let a = compile(
            "destroy target artifact. if ~ was kicked, destroy target enchantment instead.",
        )
        .unwrap();
        assert_eq!(a["targets"][0]["ifCost"], "NOT_KICKED");
        assert_eq!(a["targets"][1]["ifCost"], "KICKED");
        assert_eq!(a["effect"][0]["then"][0]["objects"]["slot"], 1);
        let extra = compile("draw a card. if ~ was kicked, tap target creature.").unwrap();
        assert_eq!(extra["targets"][0]["ifCost"], "KICKED");
        let same = compile("destroy target creature. if ~ was kicked, exile it instead.").unwrap();
        assert!(same["targets"][0].get("ifCost").is_none());
        let live = compile("if you control a creature, tap target land.").unwrap();
        assert!(live["targets"][0].get("ifCost").is_none());
        assert!(
            compile(
                "destroy target creature. if you control a land, destroy target artifact instead."
            )
            .is_none()
        );
    }

    /// REQ-ING-009. CR 608.2c. A conditional draw references the
    /// earlier target. The guard cannot silently manufacture a target.
    #[test]
    fn req_ing_009_suffix_guard_keeps_the_prior_target() {
        let spell = compile("target creature you control gains flying until end of turn. draw two cards if that creature has a +1/+1 counter on it.").unwrap();
        assert_eq!(spell["targets"].as_array().unwrap().len(), 1);
        let step = &spell["effect"][1];
        assert_eq!(step["op"], "IF");
        assert_eq!(step["cond"]["lhs"]["ATTR"]["ref"], "TARGET");
        assert_eq!(step["cond"]["lhs"]["ATTR"]["slot"], 0);
        assert_eq!(step["then"][0]["op"], "DRAW");
        assert!(compile("draw two cards if that creature has a +1/+1 counter on it.").is_none());
        assert!(
            compile(
                "exile target creature. draw two cards if that creature has a +1/+1 counter on it."
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_instead_uses_the_same_recipient() {
        for text in [
            "~ deals 1 damage to target creature. if ~ was kicked, it deals 5 damage instead.",
            "~ deals 1 damage to target creature. if that creature is white or blue, ~ deals 5 damage to it instead.",
            "~ deals 1 damage to target creature. if that creature has a +1/+1 counter on it, ~ deals 5 damage to it instead.",
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(a["targets"].as_array().unwrap().len(), 1);
            let branch = &a["effect"][0];
            assert_eq!(branch["op"], "IF");
            assert_eq!(branch["then"][0]["amount"]["LITERAL"], 5);
            assert_eq!(branch["else"][0]["amount"]["LITERAL"], 1);
            assert_eq!(
                branch["then"][0]["recipients"],
                branch["else"][0]["recipients"]
            );
        }
        let a = compile("destroy target creature. if that creature is a demon, exile it instead.")
            .unwrap();
        assert_eq!(
            a["effect"][0]["cond"]["lhs"]["COUNT"]["conditions"][0]["slot"],
            0
        );
        assert!(
            compile(
                "~ deals 1 damage to target creature. if it is red, it deals 5 damage instead."
            )
            .is_none()
        );
        assert!(compile("draw a card. if ~ was kicked, it deals 5 damage instead.").is_none());
    }

    #[test]
    fn req_ing_009_conditional_branches_and_replacement() {
        let value =
            compile("draw two cards. if you control a land, draw four cards instead. gain 1 life.")
                .unwrap();
        let branch = &value["effect"][0];
        assert_eq!(branch["op"], "IF");
        assert_eq!(branch["then"][0]["count"]["LITERAL"], 4);
        assert_eq!(branch["else"][0]["count"]["LITERAL"], 2);
        assert_eq!(value["effect"].as_array().unwrap().len(), 2);
        let value =
            compile("if you control a swamp, you may draw a card. otherwise, draw 2 cards.")
                .unwrap();
        assert_eq!(value["effect"][0]["then"][0]["op"], "MAY");
        assert_eq!(value["effect"][0]["else"][0]["op"], "DRAW");
        let value = compile("target creature gets +1/+1 until end of turn. if you control a creature, that creature gets +2/+2 until end of turn instead.").unwrap();
        assert_eq!(value["targets"].as_array().unwrap().len(), 1);
        assert!(value["effect"][0]["then"][0].to_string().contains("TARGET"));
        let value = compile("you gain 3 life if you control a creature.").unwrap();
        assert_eq!(value["effect"][0]["op"], "IF");
        for text in [
            "draw a card. if you control a creature, draw three cards instead of discarding.",
            "gain 2 life if you control a strange test word.",
            "if you control a creature, tap target creature. otherwise, untap it.",
        ] {
            assert!(compile(text).is_none(), "{text}");
        }
    }
}
