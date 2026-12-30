// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compile complete top-of-library procedures with a fixed set of identities.
use super::semantic::{Rule, Targets, literal};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

fn selected(key: &str, kind: &str, quality: &str) -> Option<Value> {
    let same = json!({"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    let mut filter = if kind.is_empty() && quality.is_empty() {
        same
    } else {
        let typed = super::zones::inspected_card(kind, quality)?;
        json!({"op":"AND","conditions":[same,typed]})
    };
    filter["zones"] = json!(["LIBRARY"]);
    Some(filter)
}

fn visible_destination(objects: Value, dest: &str) -> Option<Value> {
    let mut op = match dest {
        " into your graveyard" => json!({"op":"MOVE","objects":objects,"toZone":"GRAVEYARD"}),
        " into your hand" | " to your hand" => {
            json!({"op":"MOVE","objects":objects,"toZone":"HAND"})
        }
        " on top of your library" => {
            json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":"TOP"})
        }
        " on the bottom of your library" => {
            json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":"BOTTOM"})
        }
        " onto the battlefield"
        | " onto the battlefield tapped"
        | " onto the battlefield tapped and attacking" => {
            json!({"op":"MOVE","objects":objects,"toZone":"BATTLEFIELD"})
        }
        _ => return None,
    };
    if dest.ends_with(" attacking") {
        op["attacking"] = json!(true);
    }
    if dest.contains(" tapped") {
        op["tapped"] = json!(true);
    }
    Some(op)
}

fn conditioned_card(key: &str, action: Pair<'_, Rule>, reveal: bool) -> Option<Vec<Value>> {
    let text = action.as_str();
    let reversed = action.as_rule() == Rule::alternate_first;
    let mut fields = action.into_inner().peekable();
    let first = fields.next()?.as_str();
    let mut kind = first;
    if reversed {
        kind = fields.next()?.as_str();
    }
    let quality = fields
        .next_if(|p| p.as_rule() == Rule::quality)
        .map_or("", |p| p.as_str());
    let dest = if reversed {
        first
    } else {
        fields.next()?.as_str()
    };
    let alternative = fields.next();
    let optional = reversed || text.split_once(", ")?.1.starts_with("you may ");
    let show = text.contains("reveal it and ");
    if !reveal && !show && dest.ends_with("hand") {
        return None;
    }
    if dest.contains("battlefield") && !can_enter(kind) {
        return None;
    }
    // Moving a card makes it a new object. The second move still tests
    // the old library identity, so it applies only when the first did not.
    let mut op = visible_destination(selected(key, kind, quality)?, dest)?;
    if optional || show || reveal {
        op["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"max":{"LITERAL":1},"hidden":!reveal});
        if optional {
            op["choice"]["upTo"] = json!(true);
        } else {
            op["choice"]["min"] = json!({"LITERAL":1});
        }
        if show || reveal {
            op["choice"]["revealTo"] = json!({"players":"ALL_PLAYERS"});
        }
    }
    let mut ops = vec![op];
    if let Some(alt) = alternative {
        if alt.as_str().starts_with(". if you don't") != optional {
            return None;
        }
        let clause = alt.as_str();
        if clause.contains("onto the battlefield,") && !dest.contains("battlefield")
            || clause.contains("into your hand,") && !dest.ends_with("hand")
        {
            return None;
        }
        let dest = alt.into_inner().next()?.as_str();
        let mut rest = visible_destination(selected(key, "", "")?, dest)?;
        if clause.contains(", you may ") {
            rest["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":!reveal,"upTo":true,"max":{"LITERAL":1}});
            if reveal && dest.ends_with("hand") {
                rest["choice"]["revealTo"] = json!({"players":"ALL_PLAYERS"});
            }
        } else if reveal && dest.ends_with("hand") {
            rest["choice"] = reveal_all(&rest["objects"]);
        }
        ops.push(rest);
    }
    Some(ops)
}

fn can_enter(kind: &str) -> bool {
    !kind.is_empty()
        && kind
            .replace(", or ", " or ")
            .replace(", ", " or ")
            .split(" or ")
            .all(|t| {
                t.split_whitespace().any(|w| {
                    matches!(
                        w,
                        "permanent"
                            | "creature"
                            | "artifact"
                            | "land"
                            | "enchantment"
                            | "luminary"
                            | "battle"
                    )
                })
            })
}

// CR 401.2, 701.20. A private look can involve another player's
// library. Keep the chooser, the owner and the original cards distinct.
fn matches_owner(mention: &str, owner: &str) -> bool {
    mention == owner
        || match mention {
            "their" | "that player's" => matches!(
                owner,
                "target player's"
                    | "target opponent's"
                    | "that player's"
                    | "that opponent's"
                    | "defending player's"
            ),
            "that opponent's" => matches!(owner, "target opponent's" | "that opponent's"),
            _ => false,
        }
}

fn keep_on_top(key: &str, action: Pair<'_, Rule>, reveal: bool, owner: &str) -> Option<Vec<Value>> {
    let text = action.as_str();
    let mut fields = action.into_inner();
    let n = literal(fields.next()?)?;
    let yard = fields.next()?.as_str().strip_suffix(" graveyard")?;
    if !matches_owner(yard, owner)
        || (text.contains("your library") && owner != "your")
        || (text.contains("that player's library") && !matches_owner("that player's", owner))
    {
        return None;
    }
    let seen = selected(key, "", "")?;
    let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":!reveal,
        "candidates":{"SELECTOR":seen},"max":n});
    if text.starts_with("you may ") || text.contains(" up to ") {
        choice["upTo"] = json!(true);
    } else {
        choice["min"] = n;
    }
    let mut rest = seen.clone();
    rest.as_object_mut()?.remove("zones");
    let unkept = json!({"zones":["LIBRARY"],"op":"AND","conditions":[rest,
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$libraryKept"}}]});
    let mut body = vec![json!({"op":"MOVE","objects":unkept,"toZone":"GRAVEYARD"})];
    if text.contains(" in any order") {
        body.push(order_top(seen));
    }
    Some(vec![
        json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$libraryKept","body":body}),
    ])
}

fn order_top(cards: Value) -> Value {
    json!({"op":"MOVE","objects":cards,"toZone":"LIBRARY","position":"TOP",
        "choice":{"kind":"ORDER","hidden":true,"chooser":{"ref":"CONTROLLER"}}})
}

fn take_from_top(
    key: &str,
    action: Pair<'_, Rule>,
    reveal: bool,
    single: bool,
    owner: &str,
) -> Option<Vec<Value>> {
    let text = action.as_str();
    let bottom = action.as_rule() == Rule::bottom_seen;
    let mut fields = action.into_inner().peekable();
    let seen = selected(key, "", "")?;
    let any = text.contains("any number of");
    let count = if let Some(n) = fields.next_if(|p| p.as_rule() == Rule::number) {
        literal(n)?
    } else if single {
        json!({"LITERAL":1})
    } else if any {
        json!({"COUNT":seen})
    } else {
        return None;
    };
    let mut op = if bottom {
        if !matches_owner(fields.next()?.as_str().strip_suffix(" library")?, owner) {
            return None;
        }
        json!({"op":"MOVE","objects":seen,"toZone":"LIBRARY","position":"BOTTOM"})
    } else if let Some(yard) = fields.next_if(|p| p.as_rule() == Rule::top_yard) {
        if !matches_owner(yard.as_str().strip_suffix(" graveyard")?, owner) {
            return None;
        }
        json!({"op":"MOVE","objects":seen,"toZone":"GRAVEYARD"})
    } else {
        json!({"op":"MOVE","objects":seen,"toZone":"EXILE"})
    };
    let mut choice =
        json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":!reveal,"max":count});
    if text.starts_with("you may ") || any {
        choice["upTo"] = json!(true);
    } else {
        choice["min"] = count;
    }
    if text.contains(" at random") {
        if any || text.starts_with("you may ") {
            return None;
        }
        choice["random"] = json!(true);
    }
    op["choice"] = choice;
    let rest = fields.next_if(|p| p.as_rule() == Rule::put_remaining);
    let play = fields.next();
    let down = text.contains(" face down");
    let exile_key = format!("action.impulse.exiled.{key}");
    let mut ops = vec![];
    if down || play.is_some() {
        if op["toZone"] != "EXILE" || down && reveal {
            return None;
        }
        // Keep the remaining library cards separate from the new
        // exile objects. Only those actually moved become playable.
        ops.push(json!({"op":"REMEMBER","key":exile_key,"into":"MEMORY","objects":seen}));
        op["objects"] = json!({"ref":"REMEMBERED","key":exile_key});
        if down {
            op["faceDown"] = json!(true)
        }
    }
    ops.push(op);
    if down {
        ops.push(private_look(&exile_key));
    }
    if let Some(rest) = rest {
        if single || rest.as_rule() != Rule::put_remaining || bottom {
            return None;
        }
        let phrase = rest.as_str();
        if let Some(named) = rest.into_inner().next()
            && !matches_owner(named.as_str().strip_suffix(" library")?, owner)
        {
            return None;
        }
        if phrase.contains("bottom") {
            let mut move_rest =
                json!({"op":"MOVE","objects":seen,"toZone":"LIBRARY","position":"BOTTOM"});
            if phrase.ends_with("random order") {
                move_rest["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"random":true,"hidden":true});
            } else if owner != "your" && !phrase.contains("the other on ") {
                return None;
            }
            ops.push(move_rest);
        } else if phrase.ends_with("random order") {
            return None;
        } else {
            ops.push(order_top(seen));
        }
    }
    if let Some(permit) = play {
        if permit.as_rule() != Rule::play_exiled {
            return None;
        }
        ops.push(play_exiled(&exile_key, permit)?);
    }
    Some(ops)
}

// CR 608.2d. Keep the first choice fixed while selecting a distinct
// second card. Reveal the union only after both decisions are locked.
fn paired_choices(key: &str, action: Pair<'_, Rule>, reveal: bool) -> Option<Vec<Value>> {
    let text = action.as_str();
    let show = text.starts_with("you may reveal ");
    if show != text.split_once(" into your hand")?.0.contains(" and put ") || !show && !reveal {
        return None;
    }
    let mut parts = action.into_inner();
    let first = selected(key, parts.next()?.as_str(), "")?;
    let mut second = selected(key, parts.next()?.as_str(), "")?;
    second.as_object_mut()?.remove("zones");
    let a = json!({"pred":"SAME_AS","ref":"BOUND","var":"$libraryFirst"});
    let b = json!({"pred":"SAME_AS","ref":"BOUND","var":"$librarySecond"});
    let remaining = json!({"zones":["LIBRARY"],"op":"AND","conditions":[second,
        {"op":"NOT","condition":a}]});
    let chosen = json!({"zones":["LIBRARY"],"op":"OR","conditions":[a,b]});
    let pick = |candidates: Value, bind: &str, body: Value| {
        json!({
            "op":"CHOOSE_FROM","bind":bind,"choice":{
                "kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"candidates":{"SELECTOR":candidates},
                "hidden":!reveal,"upTo":true,"max":{"LITERAL":1}
            },"body":[body]
        })
    };
    let take = json!({"op":"MOVE","objects":chosen,"toZone":"HAND","choice":reveal_all(&chosen)});
    let both = pick(
        first,
        "$libraryFirst",
        pick(remaining, "$librarySecond", take),
    );
    append_remainder(
        vec![both],
        selected(key, "", "")?,
        parts.next().map(|p| p.as_str()),
        reveal,
    )
}

// CR 401.4, 608.2g. Keeping one card on top does not change
// its zone. Explicitly exclude it when handling the other cards.
fn choose_inspected(key: &str, action: Pair<'_, Rule>, reveal: bool) -> Option<Vec<Value>> {
    let cast = action.as_rule() == Rule::cast_selected;
    let text = action.as_str();
    let mut parts = action.into_inner().peekable();
    let kind = parts
        .next_if(|p| p.as_rule() == Rule::library_filter)
        .map_or("", |p| p.as_str());
    let quality = parts
        .next_if(|p| p.as_rule() == Rule::quality)
        .map_or("", |p| p.as_str());
    let rest = parts.next().map(|p| p.as_str());
    let seen = selected(key, "", "")?;
    let candidates = selected(key, kind, quality)?;
    let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":!reveal,
        "candidates":{"SELECTOR":candidates},"max":{"LITERAL":1}});
    if text.starts_with("you may ") {
        choice["upTo"] = json!(true);
    } else {
        choice["min"] = json!({"LITERAL":1});
    }
    let bind = "$libraryPick";
    let pick =
        |body: Vec<Value>| json!({"op":"CHOOSE_FROM","choice":choice,"bind":bind,"body":body});
    if cast {
        let cast = json!({"op":"CAST_FROM","objects":group(bind),"withoutPaying":true});
        return append_remainder(vec![pick(vec![cast])], seen, rest, reveal);
    }
    let mut before = Vec::new();
    if text.contains("reveal ") {
        before.push(json!({"op":"REVEAL","objects":group(bind)}));
    }
    if rest?.contains("on top") {
        return None;
    }
    let others = json!({"zones":["LIBRARY"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"REMEMBERED","key":key},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":bind}}
    ]});
    Some(vec![pick(append_remainder(before, others, rest, reveal)?)])
}

// CR 700.3. The divider knows all cards. Only the chosen pile
// reaches hand. The second move still tests the initial library IDs.
fn divide_cards(
    targets: &mut Targets,
    key: &str,
    action: Pair<'_, Rule>,
    reveal: bool,
    viewer: Option<Value>,
) -> Option<Vec<Value>> {
    let text = action.as_str();
    let self_divides = text.starts_with("separate ");
    let private = text.contains("face-down pile");
    if private == reveal
        || viewer.is_some() != text.starts_with("separates ")
        || (private && !self_divides && viewer.is_none())
    {
        return None;
    }
    let actor = action
        .into_inner()
        .find(|p| p.as_rule() == Rule::public_chooser)
        .map(|p| p.as_str());
    let opponent = match actor {
        Some("an opponent") => group("$pilePlayer"),
        Some(person) => targets.reference(person)?,
        None => viewer?,
    };
    let controller = json!({"ref":"CONTROLLER"});
    let (divider, picker) = if self_divides {
        (controller, opponent)
    } else {
        (opponent, controller)
    };
    let seen = selected(key, "", "")?;
    let chosen = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"BOUND","var":"$handPile"});
    let mut take = json!({"op":"MOVE","objects":chosen,"toZone":"HAND"});
    if reveal {
        take["choice"] = reveal_all(&chosen);
    }
    let split = json!({"op":"CHOOSE_FROM","bind":"$handPile","pileChooser":picker,
        "choice":{"kind":"OBJECTS","chooser":divider,"candidates":{"SELECTOR":seen},
        "hidden":private,"min":{"LITERAL":0},"max":{"COUNT":seen}},"body":[take]});
    let pick = if actor == Some("an opponent") {
        super::flow::choose_player("$pilePlayer", true, false, vec![split])
    } else {
        split
    };
    Some(vec![
        pick,
        json!({"op":"MOVE","objects":seen,"toZone":"GRAVEYARD"}),
    ])
}

fn opponent_pick(targets: &mut Targets, key: &str, action: Pair<'_, Rule>) -> Option<Vec<Value>> {
    let mut fields = action.into_inner().peekable();
    let actor = fields.next()?.as_str();
    let kind = fields
        .next_if(|p| p.as_rule() == Rule::library_filter)
        .map_or("", |p| p.as_str());
    let quality = fields
        .next_if(|p| p.as_rule() == Rule::quality)
        .map_or("", |p| p.as_str());
    let dest = fields.next()?.as_str();
    if dest.contains("battlefield") && !can_enter(kind) {
        return None;
    }
    let chooser = if actor == "an opponent" {
        group("$divider")
    } else {
        targets.reference(actor)?
    };
    let candidates = selected(key, kind, quality)?;
    let chosen = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"BOUND","var":"$pickedCard"});
    let mut take = visible_destination(chosen.clone(), dest)?;
    if dest.ends_with("hand") {
        take["choice"] = reveal_all(&chosen);
    }
    let pick = json!({"op":"CHOOSE_FROM","bind":"$pickedCard",
        "choice":{"kind":"OBJECTS","chooser":chooser,"candidates":{"SELECTOR":candidates},
            "min":{"LITERAL":1},"max":{"LITERAL":1}},"body":[take]});
    let first = if actor == "an opponent" {
        super::flow::choose_player("$divider", true, false, vec![pick])
    } else {
        pick
    };
    append_remainder(
        vec![first],
        selected(key, "", "")?,
        fields.next().map(|p| p.as_str()),
        true,
    )
}

fn inspect(
    key: &str,
    action: Pair<'_, Rule>,
    reveal: bool,
    single: bool,
    owner: &str,
) -> Option<Vec<Value>> {
    let rule = action.as_rule();
    let text = action.as_str();
    let seen = selected(key, "", "")?;
    if rule == Rule::keep_cards {
        return keep_on_top(key, action, reveal, owner);
    }
    if rule == Rule::reorder_cards {
        let mut ops = vec![order_top(seen)];
        if text.ends_with("shuffle") {
            if owner != "your" {
                return None;
            }
            ops.push(json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[{"op":"SHUFFLE","player":{"ref":"CONTROLLER"}}]}));
        }
        return Some(ops);
    }
    if matches!(rule, Rule::top_other | Rule::bottom_seen) {
        return take_from_top(key, action, reveal, single, owner);
    }
    if owner != "your" {
        return None;
    }
    if matches!(rule, Rule::keep_selected | Rule::cast_selected) {
        return choose_inspected(key, action, reveal);
    }
    if rule == Rule::take_pair {
        return paired_choices(key, action, reveal);
    }
    if matches!(rule, Rule::if_card | Rule::alternate_first) {
        return single
            .then(|| conditioned_card(key, action, reveal))
            .flatten();
    }
    let (mut kind, mut quality, mut dest) = ("", "", " into your hand");
    let (mut n, mut leftover, mut alternative) = (None, None, None);
    for child in action.into_inner() {
        match child.as_rule() {
            Rule::number | Rule::quantity => n = Some(literal(child)?),
            Rule::library_filter => kind = child.as_str(),
            Rule::library_alternative => {
                let mut parts = child.into_inner().peekable();
                let other = parts
                    .next_if(|p| p.as_rule() == Rule::library_filter)
                    .map_or("", |p| p.as_str());
                let constraint = parts.next().map_or("", |p| p.as_str());
                alternative = Some((other, constraint));
            }
            Rule::quality | Rule::chosen_quality => quality = child.as_str(),
            Rule::library_destination => dest = child.as_str(),
            Rule::leftover_cards => leftover = Some(child.as_str()),
            _ => return None,
        }
    }
    let show = text.starts_with("you may reveal ") || text.starts_with("reveal ");
    let field = dest.contains("battlefield");
    if (rule == Rule::take_card && !single)
        || (!reveal && text.contains("revealed this way"))
        || (show
            != [
                " and put it ",
                " and put them ",
                " and put that card ",
                " and put those cards ",
                " and put the revealed cards ",
            ]
            .iter()
            .any(|part| text.contains(part)))
        || (!reveal && !show && dest.ends_with("hand") && (!kind.is_empty() || !quality.is_empty()))
        || (rule == Rule::take_all && !reveal)
        || (field && !can_enter(kind))
    {
        return None;
    }
    let list;
    if rule == Rule::take_all && kind.contains(" and ") {
        list = kind.replace(" and ", " or ");
        kind = &list;
    }
    let objects = if let Some((other, constraint)) = alternative {
        if n.as_ref()?["LITERAL"] != 1
            || (!reveal && !show && dest.ends_with("hand"))
            || (field && !can_enter(other))
        {
            return None;
        }
        // Both branches describe a single choice among the initial cards.
        // Keep the per-branch restriction local to its card type.
        let first = super::zones::inspected_card(kind, quality)?;
        let second = super::zones::inspected_card(other, constraint)?;
        json!({"zones":["LIBRARY"],"op":"AND","conditions":[
            {"pred":"SAME_AS","ref":"REMEMBERED","key":key},
            {"op":"OR","conditions":[first,second]}
        ]})
    } else {
        selected(key, kind, quality)?
    };
    let mut take = visible_destination(objects, dest)?;
    let unrestricted = text.contains(" any number of ");
    if unrestricted {
        n = Some(json!({"COUNT":seen}));
    }
    if let Some(n) = n {
        let mut choice =
            json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"max":n,"hidden":!reveal});
        if unrestricted || text.starts_with("you may ") || text.contains(" up to ") {
            choice["upTo"] = json!(true);
        } else {
            choice["min"] = n;
        }
        if show || reveal {
            choice["revealTo"] = json!({"players":"ALL_PLAYERS"});
        }
        take["choice"] = choice;
    } else if reveal {
        take["choice"] = reveal_all(&take["objects"]);
    }
    let mut ops = vec![take];
    if rule == Rule::take_card && text.ends_with("life equal to its mana value") {
        if !reveal {
            return None;
        }
        let mv = format!("{key}.manaValue");
        let op = if text.contains("lose life") {
            "LOSE_LIFE"
        } else {
            "GAIN_LIFE"
        };
        ops.insert(0,json!({"op":"REMEMBER","key":mv,"into":"MEMORY","value":{"AGGREGATE":{"op":"SUM","attr":"MANA_VALUE","selector":seen}}}));
        ops.push(json!({"op":op,"player":{"ref":"CONTROLLER"},"amount":{"MEMORY":mv}}));
    }
    append_remainder(ops, seen, leftover, reveal)
}

// A plain revealTo spec has min=0. A public move of the entire
// eligible subset must never turn into an optional choice.
fn reveal_all(objects: &Value) -> Value {
    let n = json!({"COUNT":objects});
    json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"revealTo":{"players":"ALL_PLAYERS"},"min":n,"max":n})
}

fn append_remainder(
    mut ops: Vec<Value>,
    seen: Value,
    leftover: Option<&str>,
    reveal: bool,
) -> Option<Vec<Value>> {
    if let Some(rest) = leftover {
        let mut put = if rest.contains("exile ") {
            json!({"op":"MOVE","objects":seen,"toZone":"EXILE"})
        } else if rest.ends_with("hand") {
            if !reveal {
                return None;
            }
            json!({"op":"MOVE","objects":seen,"toZone":"HAND","choice":reveal_all(&seen)})
        } else if rest.contains("on top") {
            if rest.ends_with("random order") {
                return None;
            }
            order_top(seen)
        } else if rest.ends_with("graveyard") {
            json!({"op":"MOVE","objects":seen,"toZone":"GRAVEYARD"})
        } else {
            json!({"op":"MOVE","objects":seen,"toZone":"LIBRARY","position":"BOTTOM"})
        };
        if rest.ends_with("random order") {
            put["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"random":true,"hidden":true});
        }
        ops.push(put);
    }
    Some(ops)
}

fn spending(text: &str) -> Option<&'static str> {
    if text.contains("mana of any type") {
        Some("ANY_TYPE")
    } else if text.contains("mana of any color") {
        Some("ANY_COLOR")
    } else {
        None
    }
}

fn permission(objects: Value, text: &str) -> Option<Value> {
    let window = if text.contains("for as long as you control ~") {
        json!({"kind":"WHILE_CONTROLLED_BY","player":{"ref":"CONTROLLER"}})
    } else if text.contains("for as long as ~ remains on the battlefield") {
        json!({"kind":"WHILE_SOURCE_ON_BATTLEFIELD"})
    } else if text.contains("for as long as ") {
        // CR 400.7: the grant is on the particular exiled object.
        // Even an immediate return to exile has a new identity.
        json!({"kind":"PERMANENT"})
    } else if text.contains("until the beginning of your next upkeep") {
        json!({"kind":"UNTIL","step":"UPKEEP","whose":{"ref":"CONTROLLER"}})
    } else if text.contains("until your next end step") {
        json!({"kind":"UNTIL","step":"END","whose":{"ref":"CONTROLLER"}})
    } else if text.contains("until your next turn") {
        json!({"kind":"UNTIL_YOUR_NEXT_TURN"})
    } else if text.contains("your next turn") {
        json!({"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"})
    } else {
        json!({"kind":"UNTIL_END_OF_TURN"})
    };
    let mut grant = json!({"op":"PLAY_PERMISSION_GRANT","objects":objects,"who":{"ref":"CONTROLLER"},"duration":window});
    match (
        text.contains("you may cast "),
        text.contains("during your next turn"),
    ) {
        (true, true) => grant["alsoAs"] = json!("CAST_DURING_NEXT_TURN"),
        (false, true) => grant["alsoAs"] = json!("PLAY_DURING_NEXT_TURN"),
        (true, false) => grant["alsoAs"] = json!("CAST_ONLY"),
        _ => {}
    }
    if text.ends_with("without paying its mana cost")
        || text.ends_with("without paying their mana costs")
    {
        grant["alsoAs"] = json!(match grant["alsoAs"].as_str() {
            Some("CAST_ONLY") => "CAST_WITHOUT_PAYING",
            Some("CAST_DURING_NEXT_TURN") => "CAST_FREE_DURING_NEXT_TURN",
            Some("PLAY_DURING_NEXT_TURN") => "PLAY_FREE_DURING_NEXT_TURN",
            None => "PLAY_WITHOUT_PAYING",
            _ => return None,
        });
    } else if let Some(spend) = spending(text) {
        let mode = grant["alsoAs"].as_str().unwrap_or("PLAY");
        grant["alsoAs"] = json!(format!("{mode}:{spend}"));
    }
    Some(grant)
}

// CR 406.3. Looking at an exiled face-down card is an
// entitlement for that player alone. Preserve the hidden status.
fn private_look(key: &str) -> Value {
    json!({"op":"LOOK_AT","objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key},"player":{"ref":"CONTROLLER"}})
}

fn private_exile(key: &str, action: Pair<'_, Rule>) -> Option<Vec<Value>> {
    let text = action.as_str();
    if !text.contains("look at ") {
        return Some(vec![]);
    }
    let mut result = vec![private_look(key)];
    if let Some(permit) = action.into_inner().next() {
        result.push(play_exiled(key, permit)?);
    } else if text.contains("look at and ") {
        let grant = text.replace("look at and ", "");
        result.push(permission(
            json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key}),
            &grant,
        )?);
    }
    Some(result)
}

fn play_exiled(key: &str, permit: Pair<'_, Rule>) -> Option<Value> {
    let cards = json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    let mut grant = permission(cards.clone(), permit.as_str())?;
    if let Some(pick) = permit.into_inner().next() {
        let up_to = pick.as_str().contains("up to ");
        let count = literal(pick.into_inner().next()?)?;
        let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"candidates":{"SELECTOR":cards},"max":count});
        if up_to {
            choice["upTo"] = json!(true);
        } else {
            choice["min"] = count;
        }
        grant["objects"] = json!({"ref":"BOUND","var":"$playable"});
        return Some(json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$playable","body":[grant]}));
    }
    Some(grant)
}

impl Targets {
    fn top_consequence(
        &mut self,
        vocab: &RulesVocabulary,
        action: Pair<'_, Rule>,
        key: &str,
        reveal: bool,
        zone: &str,
    ) -> Option<Vec<Value>> {
        if zone != "LIBRARY" && action.as_str().contains("revealed this way") {
            return None;
        }
        if !reveal
            && (action.as_str().contains("revealed this way")
                || action.as_str().contains("that card's ")
                || action.as_str().contains(" its "))
        {
            return None;
        }
        let guard = action.as_rule() == Rule::top_guard;
        let mut parts = action.into_inner().peekable();
        let mut noun = "";
        let condition = if guard {
            noun = parts.next()?.as_str();
            let quality = parts
                .next_if(|p| p.as_rule() == Rule::quality)
                .map_or("", |p| p.as_str());
            let mut target = selected(key, noun, quality)?;
            target["zones"] = json!([zone]);
            Some(json!({"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":target},"rhs":{"LITERAL":0}}))
        } else {
            None
        };
        let mut branch = |clause: Pair<'_, Rule>| {
            let mut cards = selected(key, "", "")?;
            cards["zones"] = json!([zone]);
            match clause.as_rule() {
                // An exile permission follows this object, never a later
                // incarnation or an arbitrary card in the same zone.
                Rule::play_exiled
                    if zone == "EXILE" && clause.clone().into_inner().next().is_none() =>
                {
                    return Some(vec![play_exiled(key, clause)?]);
                }
                Rule::immediate_cast if reveal => {
                    return Some(vec![cast_immediately(
                        &json!({"ref":"REMEMBERED","key":key}),
                        clause,
                        zone,
                    )?]);
                }
                Rule::top_enter if zone == "EXILE" && can_enter(noun) => {
                    let text = clause.as_str();
                    let mut movement = json!({"op":"MOVE","objects":cards,"toZone":"BATTLEFIELD","underControlOf":{"ref":"CONTROLLER"}});
                    if text.contains(" tapped") {
                        movement["tapped"] = json!(true);
                    }
                    if text.contains(" attacking") {
                        movement["attacking"] = json!(true);
                    }
                    if text.starts_with("you may ") {
                        movement =
                            json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[movement]});
                    }
                    return Some(vec![movement]);
                }
                Rule::consequence => (),
                _ => return None,
            }
            self.observed_card = Some(cards);
            let ops = self.sequence(vocab, clause)?;
            self.observed_card = None;
            Some(ops)
        };
        let primary = branch(parts.next()?)?;
        let Some(cond) = condition else {
            return Some(primary);
        };
        let mut action = json!({"op":"IF","cond":cond,"then":primary});
        if let Some(other) = parts.next() {
            action["else"] = json!(branch(other)?);
        }
        Some(vec![action])
    }

    pub(super) fn library(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let offset = pair.as_span().start();
        // A hidden exile has its own optional look and permission sequence.
        let mut parts = pair.into_inner();
        let opening = parts.next()?;
        let mut actor = None;
        let verb = if opening.as_rule() == Rule::owner_verb {
            let exile = opening.as_str().ends_with(" exiles ");
            actor = Some(opening.into_inner().next()?.as_str());
            if exile { "exile " } else { "reveal " }
        } else {
            opening.as_str()
        };
        let key = if verb == "exile " {
            format!("action.impulse.exiled.{offset}")
        } else {
            format!("library.{offset}")
        };
        let top = parts.next()?;
        let random = top.as_rule() == Rule::random_library_cards;
        let single = top.as_str().starts_with("the top card ");
        let mut operands = top.into_inner().peekable();
        let mut count = if single {
            json!({"LITERAL":1})
        } else if operands
            .peek()
            .is_some_and(|p| p.as_rule() == Rule::that_many_cards)
        {
            // CR 608.2h. "That many" is the amount of the triggering event.
            operands.next();
            if !self.event {
                return None;
            }
            json!({"MEMORY":"event.amount"})
        } else {
            literal(operands.next()?)?
        };
        let plus = operands
            .next_if(|p| p.as_rule() == Rule::number)
            .map(literal);
        let explicit_owner = actor.map(|p| format!("{p}'s"));
        let printed_owner = operands.next()?.as_str().strip_suffix(" library")?;
        let owner = explicit_owner.as_deref().unwrap_or(printed_owner);
        let controller = json!({"ref":"CONTROLLER"});
        let player = match owner {
            "your" => controller.clone(),
            _ => self.reference(owner.strip_suffix("'s")?)?,
        };
        let mut after = parts.next();
        if after
            .as_ref()
            .is_some_and(|p| p.as_rule() == Rule::top_value)
        {
            if count != "X" {
                return None;
            }
            count = self.expression(after?.into_inner().next()?, None)?;
            after = parts.next();
        }
        if let Some(plus) = plus {
            count = json!({"MATH":{"op":"ADD","lhs":count,"rhs":plus?}});
        }
        let viewer = if verb == "target opponent looks at " {
            if owner != "your" || after.as_ref()?.as_rule() != Rule::divide_cards {
                return None;
            }
            Some(self.reference("target opponent")?)
        } else {
            None
        };
        let group = owner.starts_with("each ");
        // CR 101.4, 608.2e. A library position is local to its
        // owner. Select before moving anything and keep all of the
        // related objects in the same event batch.
        let simultaneous = group && (actor.is_some() || verb == "exile " || verb == "reveal ");
        if simultaneous && let Some(next) = &after {
            match next.as_rule() {
                Rule::owner_put | Rule::ordered_cast => (),
                Rule::private_exile
                    if next.as_str() == " face down"
                        || next.as_str().contains("those cards")
                        || next.as_str().contains("those exiled cards")
                        || next.as_str().contains("them") => {}
                Rule::play_exiled
                    if !next.as_str().contains("choose ")
                        && [
                            "those cards",
                            "them",
                            "cards exiled this way",
                            "those exiled cards",
                            "the exiled cards",
                        ]
                        .iter()
                        .any(|s| next.as_str().contains(s)) => {}
                _ => return None,
            }
        }
        let iterator = if group && !simultaneous {
            json!({"ref":"BOUND","var":"$libraryOwner"})
        } else {
            player.clone()
        };
        if random && group {
            return None;
        }
        let top = if random {
            json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":iterator})
        } else if simultaneous {
            json!({"zones":["LIBRARY"],"op":"AND","conditions":[
                {"pred":"OWNED_BY","player":iterator},
                {"pred":"ZONE_POSITION","cmp":"LT","value":count}
            ],"ordering":{"by":"ZONE_POSITION","direction":"ASC"}})
        } else {
            json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":iterator,
                         "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":count})
        };
        let mut ops = Vec::new();
        let cards = if after.is_some() {
            ops.push(json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":top}));
            if verb == "exile " {
                json!({"ref":"REMEMBERED","key":key})
            } else {
                selected(&key, "", "")?
            }
        } else {
            top
        };
        if verb == "exile " {
            let mut exile = json!({"op":"MOVE","objects":cards,"toZone":"EXILE"});
            if random {
                exile["choice"] = json!({"kind":"OBJECTS","chooser":controller,"random":true,"hidden":true,"min":count,"max":count});
            }
            if after
                .as_ref()
                .is_some_and(|p| p.as_rule() == Rule::private_exile)
            {
                exile["faceDown"] = json!(true);
            }
            ops.push(exile);
            if let Some(permit) = after {
                if permit.as_rule() == Rule::private_exile {
                    ops.extend(private_exile(&key, permit)?);
                } else if permit.as_rule() == Rule::immediate_cast && single {
                    ops.push(cast_immediately(
                        &json!({"ref":"REMEMBERED","key":key}),
                        permit,
                        "EXILE",
                    )?);
                } else if permit.as_rule() == Rule::ordered_cast && (!group || simultaneous) {
                    ops.extend(ordered_cast(&key, permit, verb, owner, None)?);
                } else if permit.as_rule() == Rule::play_exiled {
                    ops.push(play_exiled(&key, permit)?);
                } else if single
                    && !group
                    && matches!(permit.as_rule(), Rule::top_guard | Rule::top_value_action)
                {
                    ops.extend(self.top_consequence(vocab, permit, &key, true, "EXILE")?);
                } else {
                    return None;
                }
            }
        } else {
            let reveal = verb == "reveal ";
            ops.push(if reveal {
                json!({"op":"REVEAL","objects":cards})
            } else {
                json!({"op":"LOOK_AT","objects":cards,"player":viewer.as_ref().unwrap_or(&controller)})
            });
            if let Some(action) = after {
                if action.as_rule() == Rule::play_exiled {
                    return None;
                }
                if action.as_rule() == Rule::owner_put {
                    let owner = actor?;
                    ops.extend(owner_put(&key, action, &iterator, owner, single)?);
                } else if action.as_rule() == Rule::immediate_cast {
                    if !single {
                        return None;
                    }
                    ops.push(cast_immediately(
                        &json!({"ref":"REMEMBERED","key":key}),
                        action,
                        "LIBRARY",
                    )?);
                } else if action.as_rule() == Rule::ordered_cast && (!group || simultaneous) {
                    ops.extend(ordered_cast(&key, action, verb, owner, None)?);
                } else if action.as_rule() == Rule::divide_cards {
                    if owner != "your" {
                        return None;
                    }
                    ops.extend(divide_cards(self, &key, action, reveal, viewer)?);
                } else if action.as_rule() == Rule::opponent_pick {
                    if !reveal || owner != "your" {
                        return None;
                    }
                    ops.extend(opponent_pick(self, &key, action)?);
                } else if action.as_rule() == Rule::shared_top {
                    if !single || reveal || owner != "your" {
                        return None;
                    }
                    // CR 608.2h. The optional reveal tests the object
                    // just seen and the live or last-known source.
                    let mut pieces = action.into_inner();
                    let attr = super::selection::shared_attr(pieces.next()?.as_str())?;
                    let filter = json!({"zones":["LIBRARY"],"op":"AND","conditions":[
                        {"pred":"SAME_AS","ref":"REMEMBERED","key":key},
                        {"pred":"SHARES","attr":attr,"with":{"ref":"SELF"}}
                    ]});
                    let seen = selected(&key, "", "")?;
                    let mut body = vec![json!({"op":"REVEAL","objects":seen})];
                    if let Some(after) = pieces.next() {
                        body.extend(self.sequence(vocab, after)?);
                    } else {
                        body.push(json!({"op":"MOVE","objects":seen,"toZone":"HAND","choice":reveal_all(&seen)}));
                    }
                    ops.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":filter},"rhs":{"LITERAL":1}},
                        "then":[{"op":"MAY","player":controller,"body":body}]}));
                } else if matches!(action.as_rule(), Rule::top_guard | Rule::top_value_action) {
                    if !single || group {
                        return None;
                    }
                    ops.extend(self.top_consequence(vocab, action, &key, reveal, "LIBRARY")?);
                } else if action.as_rule() == Rule::offer_shuffle
                    || (action.as_rule() == Rule::reorder_cards
                        && action.as_str().contains(" have that "))
                {
                    let target = if action.as_str().contains("that opponent") {
                        "that opponent's"
                    } else {
                        "that player's"
                    };
                    if !matches_owner(target, owner) || group {
                        return None;
                    }
                    if action.as_rule() == Rule::reorder_cards {
                        ops.push(order_top(selected(&key, "", "")?));
                    }
                    ops.push(json!({"op":"MAY","player":controller,"body":[{"op":"SHUFFLE","player":player}]}));
                } else {
                    ops.extend(inspect(&key, action, reveal, single, owner)?);
                }
            }
        }
        if group && !simultaneous {
            return Some(vec![
                json!({"op":"FOR_EACH","iterator":player,"bind":"$libraryOwner","body":ops}),
            ]);
        }
        Some(ops)
    }
}

const LIBRARY_MATCH: &str = "$libraryMatched";
const LIBRARY_OTHER: &str = "$libraryOther";
const LIBRARY_BATCH: &str = "$libraryBatch";

fn group(name: &str) -> Value {
    json!({"ref":"BOUND","var":name})
}

// CR 701.20. The player of a compound sentence still owns
// these specific objects. Never inspect a new top card on return.
fn owner_put(
    key: &str,
    action: Pair<'_, Rule>,
    player: &Value,
    actor: &str,
    single: bool,
) -> Option<Vec<Value>> {
    let text = action.as_str();
    if text.contains("that opponent ") && !actor.contains("opponent") {
        return None;
    }
    let mut fields = action.into_inner();
    let seen = selected(key, "", "")?;
    if text.starts_with("puts all ") {
        let kind = fields.next()?.as_str();
        if !can_enter(kind) {
            return None;
        }
        // The default controller is each individual card's owner.
        let mut movement =
            json!({"op":"MOVE","objects":selected(key,kind,"")?,"toZone":"BATTLEFIELD"});
        if text.contains("battlefield tapped") {
            movement["tapped"] = json!(true)
        }
        let remainder = if text.ends_with("exiles the rest") {
            "EXILE"
        } else {
            "GRAVEYARD"
        };
        return Some(vec![
            movement,
            json!({"op":"MOVE","objects":seen,"toZone":remainder}),
        ]);
    }
    if !single {
        return None;
    }
    let mut body = vec![];
    let matching = if let Some(noun) = fields.next() {
        Some(selected(
            key,
            noun.as_str(),
            fields.next().map_or("", |p| p.as_str()),
        )?)
    } else {
        None
    };
    let grouped = actor.starts_with("each ");
    let cards = matching.as_ref().filter(|_| grouped).unwrap_or(&seen);
    if text.contains("loses life equal to ") {
        let mut relevant = cards.clone();
        if grouped {
            relevant.as_object_mut()?.remove("zones");
            relevant = json!({"zones":["LIBRARY"],"op":"AND","conditions":[relevant,{"pred":"OWNED_BY","player":{"ref":"BOUND","var":"$effectRecipient"}}]});
        }
        body.push(json!({"op":"LOSE_LIFE","player":player,"amount":{"AGGREGATE":{"op":"SUM","attr":"MANA_VALUE","selector":relevant}}}));
    }
    body.push(json!({"op":"MOVE","objects":cards,"toZone":"HAND"}));
    if !grouped && let Some(filter) = matching {
        return Some(vec![
            json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":filter},"rhs":{"LITERAL":0}},"then":body}),
        ]);
    }
    Some(body)
}

// CR 601.3. Card restrictions narrow the original group, whereas
// spell restrictions test each legal prospective spell independently.
fn ordered_cast(
    key: &str,
    action: Pair<'_, Rule>,
    verb: &str,
    owner: &str,
    prefix: Option<&str>,
) -> Option<Vec<Value>> {
    let text = action.as_str();
    let exile = verb == "exile ";
    let reveal = verb == "reveal ";
    let mut parts = action.into_inner();
    let offer = parts.next()?;
    let count = if offer.as_rule() == Rule::one_cast {
        "ONE"
    } else {
        "ANY"
    };
    let free = offer.as_str().contains(" without paying ");
    let mut terms = offer.into_inner().peekable();
    let cap = terms.next_if(|p| p.as_rule() == Rule::cast_allowance);
    let kind = terms
        .next_if(|p| p.as_rule() == Rule::library_filter)
        .map_or("", |p| p.as_str());
    // Plural lists of spell types are alternatives (CR 109.2).
    let kind = match (kind, count) {
        ("instant and sorcery", "ANY") | ("sorcery and instant", "ANY") => "instant or sorcery",
        _ => kind,
    };
    let subject = terms
        .next_if(|p| p.as_rule() == Rule::offered_subject)
        .map_or("card", |p| p.as_str());
    let before = terms.next_if(|p| matches!(p.as_rule(), Rule::quality | Rule::cast_budget));
    let pool_phrase = terms.next()?;
    let pool = pool_phrase.as_str();
    let subset = pool_phrase.into_inner().next().map(|p| p.as_str());
    if subset.is_some() && subset != prefix
        || prefix.is_some() && matches!(pool, "them" | "those cards")
    {
        return None;
    }
    let after = terms.next();
    if before.is_some() && after.is_some() {
        return None;
    }
    let mut budget = None;
    let quality = match before.or(after) {
        Some(part) if part.as_rule() == Rule::cast_budget => {
            if subject != "spell" {
                return None;
            }
            budget = Some(literal(part.into_inner().next()?)?);
            ""
        }
        Some(part) => part.as_str(),
        None => "",
    };
    let remaining = parts.next();
    let rest = remaining.as_ref().map(|p| p.as_str());
    if !exile && (pool.contains("exiled") || rest.is_some_and(|s| s.contains("exiled")))
        || !reveal && (pool.contains("revealed") || rest.is_some_and(|s| s.contains("revealed")))
    {
        return None;
    }
    if let Some(part) = remaining {
        let s = part.as_str();
        if part.as_rule() == Rule::other_cast_rest {
            let mention = if s.contains("that opponent ") {
                "that opponent's"
            } else {
                "their"
            };
            if !matches_owner(mention, owner) {
                return None;
            }
        } else if owner != "your"
            || s.contains("their")
            || s.contains("that library")
            || s.contains("they ")
            || s.contains("that opponent ")
            || s.contains("that player ")
            || s.contains("the player ")
            || s.contains("puts ")
            || exile && (s.contains("exile the rest") || s.contains("on top"))
        {
            return None;
        }
    }
    let zone = if exile { "EXILE" } else { "LIBRARY" };
    let seen = if prefix.is_some() {
        if rest.is_some() {
            return None;
        }
        // CR 608.2g. Select only the final matches if the pool
        // names them. "Cards exiled this way" means the whole batch.
        let bind = if subset.is_some() {
            LIBRARY_MATCH
        } else {
            LIBRARY_BATCH
        };
        json!({"zones":[zone],"pred":"SAME_AS","ref":"BOUND","var":bind})
    } else {
        json!({"zones":[zone],"pred":"SAME_AS","ref":"REMEMBERED","key":key})
    };
    let mut cast = json!({"op":"CAST_FROM","objects":seen,"offer":count});
    if let Some(n) = cap {
        cast["maxSpells"] = literal(n.into_inner().next()?)?
    }
    if let Some(max) = budget {
        cast["maxManaValue"] = max
    }
    if free {
        cast["withoutPaying"] = json!(true)
    }
    if let Some(mode) = spending(text) {
        cast["spendAs"] = json!(mode)
    }
    if !kind.is_empty() || !quality.is_empty() {
        if subject == "spell" {
            cast["spellFilter"] = super::zones::inspected_card(kind, quality)?;
        } else {
            let mut same = seen.clone();
            same.as_object_mut()?.remove("zones");
            let restriction = super::zones::inspected_card(kind, quality)?;
            cast["objects"] = json!({"zones":[zone],"op":"AND","conditions":[same,restriction]});
        }
    }
    append_remainder(vec![cast], seen, rest, reveal || exile)
}

fn cast_immediately(seen: &Value, phrase: Pair<'_, Rule>, zone: &str) -> Option<Value> {
    let mut objects = seen.clone();
    if let Some(quality) = phrase.into_inner().next() {
        let kind = super::zones::inspected_card(quality.as_str(), "")?;
        let mut same = seen.clone();
        same["pred"] = json!("SAME_AS");
        objects = json!({"zones":[zone],"op":"AND","conditions":[same,kind]});
    }
    Some(json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[
        {"op":"CAST_FROM","objects":objects,"withoutPaying":true}
    ]}))
}

// CR 400.7, 608.2g. A spell that was cast no longer has the
// identity of its revealed/exiled card. A declined or impossible
// spell is still in that group until another clause moves it.
fn prefix_cast(actor: &Value, zone: &str, phrase: Pair<'_, Rule>) -> Option<Vec<Value>> {
    let mut fields = phrase.into_inner();
    let mut ops = vec![cast_immediately(
        &group(LIBRARY_MATCH),
        fields.next()?,
        zone,
    )?];
    let remaining = |key: &str| json!({"zones":[zone],"pred":"SAME_AS","ref":"BOUND","var":key});
    for field in fields {
        if field.as_rule() == Rule::cast_declined {
            if actor["ref"] != "CONTROLLER" {
                return None;
            }
            ops.push(json!({"op":"MOVE","objects":remaining(LIBRARY_MATCH),"toZone":"HAND"}));
            continue;
        }
        let text = field.as_str();
        let set = field.into_inner().next()?.as_str();
        if (set.contains("exiled") && zone != "EXILE")
            || (set.contains("revealed") && zone != "LIBRARY")
            || (text.contains("your library") && actor["ref"] != "CONTROLLER")
            || (text.contains("their library") && actor["ref"] == "CONTROLLER")
        {
            return None;
        }
        let key = if set == "the rest" {
            LIBRARY_OTHER
        } else {
            LIBRARY_BATCH
        };
        let mut put =
            json!({"op":"MOVE","objects":remaining(key),"toZone":"LIBRARY","position":"BOTTOM"});
        if text.ends_with("random order") {
            put["choice"] = json!({"kind":"OBJECTS","chooser":actor,"random":true,"hidden":true});
        } else if actor["ref"] != "CONTROLLER" && !text.contains(" puts ") {
            // A non-random order selected by someone other than
            // the owner requires a separate ordering prompt.
            return None;
        }
        ops.push(put);
    }
    Some(ops)
}

fn prefix_moves(
    actor: &Value,
    source: &str,
    part: Pair<'_, Rule>,
    many: bool,
    exile: bool,
) -> Option<Vec<Value>> {
    let text = part.as_str();
    if ((text.contains("revealed this way") || text.contains("the revealed cards")) && exile)
        || ((text.contains("exiled this way") || text.contains("the exiled cards")) && !exile)
    {
        return None;
    }
    let mut fields = part.into_inner();
    let set = fields.next()?.as_str();
    let named = set
        .strip_prefix("those ")
        .and_then(|s| s.strip_suffix(" cards"));
    if named.is_some_and(|kind| !many || kind != source) {
        return None;
    }
    let single_card = matches!(set, "that card" | "it");
    let matched = named.is_some() || single_card || (many && set == "those cards");
    if single_card && many {
        return None;
    }
    let target = if matched {
        LIBRARY_MATCH
    } else {
        LIBRARY_BATCH
    };
    let dest = fields.next()?.as_str();
    let mut actions = Vec::new();
    let mut first = if dest.starts_with(" onto the battlefield") {
        if !matched || !can_enter(source) {
            return None;
        }
        let to = if dest.ends_with("under your control") {
            json!({"ref":"CONTROLLER"})
        } else {
            actor.clone()
        };
        let mut op =
            json!({"op":"MOVE","objects":group(target),"toZone":"BATTLEFIELD","underControlOf":to});
        if dest.contains("tapped") {
            op["tapped"] = json!(true);
        }
        if dest.ends_with("attacking") {
            op["attacking"] = json!(true);
        }
        op
    } else {
        json!({"op":"MOVE","objects":group(target),
            "toZone":if dest.ends_with("hand") {"HAND"}else{"GRAVEYARD"}})
    };
    if dest.ends_with("or into your hand") {
        let hand = json!({"op":"MOVE","objects":group(target),"toZone":"HAND"});
        first = json!({"op":"CHOOSE_MODE","chooser":actor,"min":1,"max":1,
            "modes":[{"id":"battlefield","effect":[first]},{"id":"hand","effect":[hand]}]});
    }
    actions.push(first);
    if let Some(rest) = fields.next() {
        if !matched {
            return None;
        }
        let rest = rest.as_str();
        let shuffle = rest.contains("shuffle");
        if !shuffle || exile {
            let dest = if rest.contains("exile all") {
                "EXILE"
            } else if rest.ends_with("graveyard") {
                "GRAVEYARD"
            } else if rest.ends_with("hand") {
                "HAND"
            } else {
                "LIBRARY"
            };
            let mut move_rest = json!({"op":"MOVE","objects":group(LIBRARY_OTHER),"toZone":dest});
            if dest == "LIBRARY" {
                move_rest["position"] = json!("BOTTOM");
            }
            if rest.ends_with("random order") || shuffle {
                move_rest["choice"] =
                    json!({"kind":"OBJECTS","chooser":actor,"hidden":true,"random":true});
            }
            actions.push(move_rest);
        }
        if shuffle {
            actions.push(json!({"op":"SHUFFLE","player":actor}));
        }
    }
    Some(actions)
}

impl Targets {
    pub(super) fn library_until(
        &mut self,
        vocab: &RulesVocabulary,
        phrase: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = phrase.into_inner().peekable();
        let agent = parts.next()?;
        let exile = agent.as_str().contains("exile");
        let other = agent.clone().into_inner().next();
        let owner = parts.next()?.as_str();
        let verb = parts.next()?.as_str();
        if exile != verb.contains("exile")
            || other.is_none() != (owner == "your library")
            || other.is_none() != verb.starts_with("you ")
        {
            return None;
        }
        let mut each = None;
        let actor = match other {
            Some(p) if p.as_str().starts_with("each ") => {
                each = Some(self.reference(p.as_str())?);
                group("$prefixOwner")
            }
            Some(p) => self.reference(p.as_str())?,
            None => json!({"ref":"CONTROLLER"}),
        };
        let count = literal(parts.next()?)?;
        let many = count != json!({"LITERAL":1});
        let kind = parts.next()?.as_str();
        let quality = parts
            .next_if(|p| p.as_rule() == Rule::quality)
            .map_or("", |p| p.as_str());
        let filter = super::zones::inspected_card(kind, quality)?;
        let result = parts.next()?;
        let zone = if exile { "EXILE" } else { "LIBRARY" };
        let combined = result.as_rule() == Rule::ordered_cast && each.is_some();
        let body = match result.as_rule() {
            Rule::ordered_cast => ordered_cast(
                "",
                result,
                if exile { "exile " } else { "reveal " },
                owner,
                Some(kind),
            )?,
            Rule::prefix_move => prefix_moves(&actor, kind, result, many, exile)?,
            Rule::prefix_cast if !many => prefix_cast(&actor, zone, result)?,
            Rule::play_exiled if exile && !many => {
                let mut grant = play_exiled("", result)?;
                if grant["op"] != "PLAY_PERMISSION_GRANT" {
                    return None;
                }
                grant["objects"] = group(LIBRARY_MATCH);
                vec![grant]
            }
            Rule::top_value_action if !many => {
                self.observed_card = Some(
                    json!({"zones":[zone],"ref":"BOUND","pred":"SAME_AS","var":LIBRARY_MATCH}),
                );
                let body = self.sequence(vocab, result.into_inner().next()?);
                self.observed_card = None;
                body?
            }
            _ => return None,
        };
        let mut op = json!({"op":"LIBRARY_UNTIL","player":actor,"filter":filter,"body":body});
        if exile {
            op["exile"] = json!(true);
        }
        if many {
            op["count"] = count;
        }
        if let Some(iterator) = each {
            if combined {
                op["combined"] = json!(true);
                op["player"] = iterator;
                return Some(op);
            }
            Some(json!({"op":"FOR_EACH","iterator":iterator,"bind":"$prefixOwner","body":[op]}))
        } else {
            Some(op)
        }
    }
}

impl Targets {
    /// CR 601.2c, 608.2d, 608.2g. A hand choice is private and
    /// optional. The spell is cast while the parent is resolving.
    pub(super) fn resolution_cast(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let clause = pair.as_str();
        let spend = spending(clause);
        let timed = clause.contains("this turn")
            || clause.contains("until ")
            || clause.contains("during your next turn");
        let mut parts = pair.into_inner().peekable();
        let source = parts.next()?;
        let text = source.as_str();
        let free = parts.next_if(|p| p.as_rule() == Rule::cast_free).is_some();
        let exile = parts.next();
        let action = source.as_rule();
        let mut fields = source.into_inner().peekable();
        let cast = |objects: Value| {
            let mut op = json!({"op":"CAST_FROM","objects":objects});
            if free {
                op["withoutPaying"] = json!(true);
            }
            if exile.is_some() {
                op["exileOnGraveyard"] = json!(true);
            }
            if let Some(permission) = spend {
                op["spendAs"] = json!(permission);
            }
            op
        };
        match action {
            Rule::cast_hand | Rule::cast_unbound => {
                let private = action == Rule::cast_hand;
                if !free && exile.is_none() && spend.is_none() {
                    // An unqualified permission can also be a static ability.
                    return None;
                }
                let kind = fields
                    .next_if(|p| p.as_rule() == Rule::hand_filter)
                    .map_or("", |p| p.as_str());
                let damage = fields.next_if(|p| p.as_rule() == Rule::hand_damage_limit);
                let quality = fields.next().map_or("", |p| p.as_str());
                if fields.next().is_some() {
                    return None;
                }
                let mut filter = super::zones::inspected_card(kind, quality)?;
                if let Some(amount) = damage {
                    if !self.event || !quality.is_empty() {
                        return None;
                    }
                    let cmp = if amount.as_str().contains("less") {
                        "LE"
                    } else {
                        "EQ"
                    };
                    filter = json!({"op":"AND","conditions":[filter,{"pred":"MANA_VALUE","cmp":cmp,"value":{"MEMORY":"event.amount"}}]});
                }
                let zone = if private { "HAND" } else { "GRAVEYARD" };
                let candidates = json!({"zones":[zone],"op":"AND","conditions":[
                    {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},filter]});
                let mut choice = json!({
                    "kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
                    "candidates":{"SELECTOR":candidates},"min":{"LITERAL":0},"max":{"LITERAL":1}
                });
                if private {
                    choice["hidden"] = json!(true);
                    choice["revealTo"] = json!({"ref":"CONTROLLER"});
                }
                Some(
                    json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$castChoice",
                    "body":[cast(group("$castChoice"))]}),
                )
            }
            Rule::cast_yard => {
                let target = fields.next()?;
                let scope = fields.next()?.as_str();
                if !text.starts_with("target ")
                    || target.as_str().ends_with("cards")
                    || (exile
                        .as_ref()
                        .is_some_and(|p| p.as_str().contains("your graveyard"))
                        && !scope.ends_with("your graveyard"))
                {
                    return None;
                }
                let objects = if scope.contains("that ") {
                    let actor = if scope.contains("opponent") {
                        "that opponent"
                    } else {
                        "that player"
                    };
                    let who = self.reference(actor)?;
                    if who["ref"] != "THAT_PLAYER" {
                        return None;
                    }
                    let objects = self.graveyard(target, " from your graveyard")?;
                    self.slots.last_mut()?["selector"]["conditions"][0]["player"] = who;
                    objects
                } else {
                    self.graveyard(target, scope)?
                };
                if timed {
                    let terms = exile.as_ref().map_or(clause, |suffix| {
                        clause.strip_suffix(suffix.as_str()).unwrap_or(clause)
                    });
                    let mut grant = permission(objects, terms)?;
                    if exile.is_some() {
                        grant["exileOnGraveyard"] = json!(true);
                    }
                    return Some(grant);
                }
                Some(json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[cast(objects)]}))
            }
            _ => None,
        }
    }
}

// CR 400.7j. The selector must intersect the fixed, newly arrived
// objects even when the same destination contains other matching cards.
fn moved_candidates(
    kind: &str,
    quality: &str,
    alternative: Option<Pair<'_, Rule>>,
    field: bool,
) -> Option<Value> {
    if field && !can_enter(kind) {
        return None;
    }
    let mut eligible = super::zones::inspected_card(kind, quality)?;
    if let Some(alt) = alternative {
        let mut parts = alt.into_inner().peekable();
        let other = parts
            .next_if(|p| p.as_rule() == Rule::library_filter)
            .map_or("", |p| p.as_str());
        if field && !can_enter(other) {
            return None;
        }
        let quality = parts.next().map_or("", |p| p.as_str());
        let second = super::zones::inspected_card(other, quality)?;
        eligible = json!({"op":"OR","conditions":[eligible,second]});
    }
    Some(
        json!({"zones":["GRAVEYARD","EXILE","BATTLEFIELD","COMMAND","STACK"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"BOUND","var":"$movedCards"},eligible]}),
    )
}

impl Targets {
    // CR 608.2h. A controller reference asks for the controller at
    // departure, not the owner of the object now in another zone.
    fn departed(
        &mut self,
        vocab: &RulesVocabulary,
        first: Value,
        verb: &str,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        use pest::Parser;
        let each = pair.as_str().starts_with("for each ");
        let mut parts = pair.into_inner();
        let kind = parts.next()?.as_str();
        if parts.next()?.as_str() != verb || !matches!(verb, "destroyed" | "sacrificed" | "exiled")
        {
            return None;
        }
        let mut filter = super::selection::filter(
            &kind
                .replace("you controlled", "you control")
                .replace("an opponent controlled", "an opponent controls"),
            false,
        )?;
        filter.as_object_mut()?.remove("zones");
        let count = json!({"MEMORY":"resolution.movedCount"});
        let mut result = json!({"op":"FOLLOW_MOVE","before":filter,"bind":"$departedCards"});
        let action = parts.next()?;
        let mut body = vec![first];
        if action.as_rule() == Rule::former_action {
            if !each {
                let index = body[0]["objects"]["slot"].as_u64()? as usize;
                if self.slots.get(index)?["max"] != 1 {
                    return None;
                }
            }
            result["controllerBind"] = json!("$formerController");
            let mut actor = Targets {
                declared_player: Some(group("$formerController")),
                ..Default::default()
            };
            let rule = action.into_inner().next()?;
            let text = rule.as_str().replacen("its controller ", "that player ", 1);
            let parsed = super::semantic::Core::parse(rule.as_rule(), &text)
                .ok()?
                .next()?;
            if parsed.as_str() != text {
                return None;
            }
            if parsed.as_rule() == Rule::search {
                let sequence = actor.search(parsed)?;
                body.push(json!({"op":"REPEAT","times":count,"body":sequence}));
            } else {
                let mut step = actor.instruction(vocab, parsed)?;
                let field = match step["op"].as_str()? {
                    "DRAW" | "CREATE_TOKEN" => "count",
                    "LOSE_LIFE" | "GAIN_LIFE" => "amount",
                    _ => return None,
                };
                let n = step[field]["LITERAL"].as_u64()?;
                step[field] = if n == 1 {
                    count
                } else {
                    json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":count}})
                };
                body.push(step);
            }
            if !actor.slots.is_empty() {
                return None;
            }
        } else {
            // Leave already supported measured effects to their original
            // lowering. New per-object forms require explicit grouping.
            if each {
                return None;
            }
            let consequence = self.sequence(vocab, action)?;
            body.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":count,"rhs":{"LITERAL":0}},"then":consequence}));
        }
        result["body"] = json!(body);
        Some(result)
    }

    // CR 608.2h. "Was" describes the card in the graveyard. Decide
    // using the announced object before changing its zone; either branch
    // first performs the same exile, even if it will be replaced.
    fn former_card(
        &mut self,
        vocab: &RulesVocabulary,
        exile: Value,
        source: &str,
        test: Pair<'_, Rule>,
    ) -> Option<Value> {
        let card = &exile["objects"];
        let slot = self
            .slots
            .get(usize::try_from(card["slot"].as_u64()?).ok()?)?;
        if card["ref"] != "TARGET"
            || slot["min"] != 1
            || slot["max"] != 1
            || slot["selector"]["zones"] != json!(["GRAVEYARD"])
        {
            return None;
        }
        let negative = test.as_str().contains(" wasn't ");
        let mut fields = test.into_inner().peekable();
        let kind = fields.next()?.as_str();
        let quality = fields
            .next_if(|p| p.as_rule() == Rule::quality)
            .map_or("", |p| p.as_str());
        let filter = super::zones::inspected_card(kind, quality)?;
        let mut target = card.clone();
        target["pred"] = json!("SAME_AS");
        let cmp = if negative { "EQ" } else { "GT" };
        let cond = json!({"pred":"COMPARE","cmp":cmp,"lhs":{"COUNT":{
            "zones":["GRAVEYARD"],"op":"AND","conditions":[target,filter]
        }},"rhs":{"LITERAL":0}});
        let previous = self.declared_player.clone();
        if source.ends_with("an opponent's graveyard") {
            self.declared_player = Some(json!({"ref":"OWNER_OF","of":card}));
        }
        let mut branch = |action: Option<Pair<'_, Rule>>| {
            let mut steps = vec![exile.clone()];
            if let Some(action) = action {
                // The original spell has one mandatory target. Avoid
                // introducing unresolved references between branches.
                let initial_slots = self.slots.len();
                self.recent_moved = true;
                steps.extend(self.sequence(vocab, action)?);
                if self.slots.len() != initial_slots {
                    return None;
                }
            }
            Some(steps)
        };
        let yes = branch(Some(fields.next()?))?;
        let no = branch(fields.next())?;
        self.declared_player = previous;
        Some(json!({"op":"IF","cond":cond,"then":yes,"else":no}))
    }

    pub(super) fn movement_sequence(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let primary = parts.next()?;
        let source = primary.as_str();
        let first = if primary.as_rule() == Rule::typed_exile {
            self.typed_exile(vocab, primary)?
        } else {
            self.instruction(vocab, primary)?
        };
        let verb = match first["op"].as_str()? {
            "MILL" => "milled",
            "DISCARD" => "discarded",
            "SACRIFICE" => "sacrificed",
            "DESTROY" => "destroyed",
            "MOVE" if first["toZone"] == "EXILE" => "exiled",
            _ => return None,
        };
        let outcome = parts.next()?;
        if outcome.as_rule() == Rule::former_card {
            if verb != "exiled" {
                return None;
            }
            return self.former_card(vocab, first, source, outcome);
        }
        if outcome.as_rule() == Rule::copied_batch {
            let offer = outcome.into_inner().next()?;
            let copies = super::copies::offer(&group("$movedCards"), offer)?;
            return (verb == "exiled")
                .then(|| json!({"op":"FOLLOW_MOVE","bind":"$movedCards","body":[first,copies]}));
        }
        if outcome.as_rule() == Rule::departed {
            return self.departed(vocab, first, verb, outcome);
        }
        if matches!(outcome.as_rule(), Rule::moved_copy | Rule::play_exiled) {
            let cards = if verb == "exiled" {
                group("$movedCards")
            } else {
                if !matches!(verb, "milled" | "discarded")
                    || outcome.as_rule() != Rule::play_exiled
                    || outcome.as_str().contains("exiled")
                {
                    return None;
                }
                let singular = first["count"]["LITERAL"] == 1 && !source.starts_with("each ");
                if !singular
                    && !outcome.as_str().contains("those cards")
                    && !outcome.as_str().contains("them")
                {
                    return None;
                }
                // CR 400.7j, 701.17c. A replaced mill can put that
                // card in exile. Only the observed public object is eligible.
                json!({"zones":["GRAVEYARD","EXILE"],"pred":"SAME_AS","ref":"BOUND","var":"$movedCards"})
            };
            let cast = if outcome.as_rule() == Rule::moved_copy {
                // CR 707.12. The subject is one particular card, never
                // an arbitrary card already in exile.
                let index = first["objects"]["slot"].as_u64()? as usize;
                if self.slots.get(index)?["max"] != 1 {
                    return None;
                }
                let mut params = json!({"objects":cards,"optional":true});
                if outcome.as_str().ends_with("without paying its mana cost") {
                    params["withoutPaying"] = json!(true);
                }
                json!({"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,"params":params})
            } else {
                let text = outcome.as_str();
                if outcome.into_inner().next().is_some() {
                    return None;
                }
                permission(cards, text)?
            };
            return Some(json!({"op":"FOLLOW_MOVE","bind":"$movedCards","body":[first,cast]}));
        }
        let check = outcome.as_rule() == Rule::moved_check;
        let text = outcome.as_str();
        let mut fields = outcome.into_inner().peekable();
        let n = fields
            .next_if(|p| matches!(p.as_rule(), Rule::number | Rule::quantity))
            .map(literal)
            .unwrap_or_else(|| Some(json!({"LITERAL":1})))?;
        let kind = fields
            .next_if(|p| p.as_rule() == Rule::library_filter)
            .map_or("", |p| p.as_str());
        let quality = fields
            .next_if(|p| p.as_rule() == Rule::quality)
            .map_or("", |p| p.as_str());
        let alt = fields.next_if(|p| p.as_rule() == Rule::library_alternative);
        if let Some(word) = fields.next_if(|p| p.as_rule() == Rule::moved_verb) {
            if word.as_str() != verb {
                return None;
            }
        } else if verb != "milled" {
            return None;
        }
        let next = if check {
            let eligible = moved_candidates(kind, quality, alt, false)?;
            let body = self.sequence(vocab, fields.next()?)?;
            let mut branch = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":eligible},"rhs":n},"then":body});
            if let Some(otherwise) = fields.next() {
                branch["else"] = json!(self.sequence(vocab, otherwise)?);
            }
            branch
        } else {
            // Only cards milled or discarded by the controller can go
            // to "your hand" without crossing player ownership.
            if !matches!(verb, "milled" | "discarded") || first["player"]["ref"] != "CONTROLLER" {
                return None;
            }
            let dest = fields.next()?.as_str();
            let returned = text.starts_with("return ") || text.starts_with("you may return ");
            // CR 401.4. Only one card goes on top without an order to choose.
            let several = text.contains(" any number of ") || n["LITERAL"] != 1;
            if returned != (dest == " to your hand") || dest == " on top of your library" && several
            {
                return None;
            }
            let any = text.contains(" any number of ");
            let up_to = text.contains(" up to ");
            let optional = text.starts_with("you may ");
            if (optional && !any && !up_to && n["LITERAL"] != 1)
                || (alt.is_some() && n["LITERAL"] != 1)
            {
                return None;
            }
            let eligible = moved_candidates(kind, quality, alt, dest.contains("battlefield"))?;
            let selected = group("$taken");
            let movement = visible_destination(selected.clone(), dest)?;
            let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"candidates":{"SELECTOR":eligible},
                "min":if optional || up_to || any {json!({"LITERAL":0})} else {n.clone()},
                "max":if any {json!({"COUNT":eligible})} else {n}});
            let action = if let Some(otherwise) = fields.next() {
                if !optional || any || up_to {
                    return None;
                }
                let missed = self.sequence(vocab, otherwise)?;
                json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":selected},"rhs":{"LITERAL":0}},
                    "then":[movement],"else":missed})
            } else {
                movement
            };
            choice["revealTo"] = json!({"players":"ALL_PLAYERS"});
            json!({"op":"CHOOSE_FROM","bind":"$taken","choice":choice,"body":[action]})
        };
        Some(json!({"op":"FOLLOW_MOVE","bind":"$movedCards","body":[first,next]}))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{reject, snapshot};

    #[test]
    fn req_ing_009_single_top_card_guard_preserves_timing_and_identity() {
        let exiled = snapshot(
            "Exile the top card of your library. If it's a nonland card, you may cast that card this turn.",
        );
        let grant = &exiled["effect"][2]["then"][0];
        assert_eq!(grant["op"], "PLAY_PERMISSION_GRANT");
        assert_eq!(grant["alsoAs"], "CAST_ONLY");
        assert_eq!(grant["objects"]["key"], exiled["effect"][0]["key"]);
        let immediate = snapshot(
            "Reveal the top card of your library. If it's an instant or sorcery card, you may cast it without paying its mana cost.",
        );
        assert!(immediate.to_string().contains("CAST_FROM"));
        let entered = snapshot(
            "Exile the top card of your library. If it's a permanent card, you may put it onto the battlefield tapped.",
        );
        assert_eq!(entered["effect"][2]["then"][0]["body"][0]["tapped"], true);
        reject(&[
            "Exile the top card of your library. If it's a sorcery card, put it onto the battlefield.",
            "Look at the top card of your library. If it's a nonland card, you may cast it this turn.",
        ]);
    }

    #[test]
    fn req_ing_009_exile_checks_the_prior_card_and_same_owner() {
        let card = snapshot(
            "Exile target card from an opponent's graveyard. If it was a creature card, that player loses 3 life. Otherwise, draw a card.",
        );
        let gate = &card["effect"][0];
        assert_eq!(gate["op"], "IF");
        assert_eq!(
            gate["cond"]["lhs"]["COUNT"]["zones"],
            serde_json::json!(["GRAVEYARD"])
        );
        assert_eq!(gate["then"][0], gate["else"][0]);
        assert_eq!(gate["then"][0]["toZone"], "EXILE");
        assert_eq!(gate["then"][1]["player"]["ref"], "OWNER_OF");
        assert_eq!(gate["else"][1]["op"], "DRAW");
        let absent = snapshot(
            "Exile target card from a graveyard. If it wasn't a land card, you gain 1 life.",
        );
        assert_eq!(absent["effect"][0]["cond"]["cmp"], "EQ");
        reject(&[
            "Exile up to two target cards from a graveyard. If it was a land card, draw a card.",
            "Exile target creature. If it was an artifact card, draw a card.",
        ]);
    }

    #[test]
    fn req_ing_009_departure_group_binds_its_controller() {
        let card = snapshot(
            "Destroy all artifacts. For each artifact destroyed this way, its controller creates two Treasure tokens.",
        );
        let movement = &card["effect"][0];
        assert_eq!(movement["op"], "FOLLOW_MOVE");
        assert!(movement["before"].to_string().contains("Artifact"));
        let token = &movement["body"][1];
        assert_eq!(token["controller"]["var"], movement["controllerBind"]);
        assert_eq!(
            token["count"]["MATH"]["rhs"]["MEMORY"],
            "resolution.movedCount"
        );
        let check = snapshot(
            "Destroy target permanent. If an enchantment was destroyed this way, draw two cards.",
        );
        assert_eq!(check["effect"][0]["body"][1]["op"], "IF");
        reject(&[
            "Destroy target land. If a land was sacrificed this way, draw two cards.",
            "Mill two cards. If a creature was milled this way, draw two cards.",
        ]);
    }

    #[test]
    fn req_ing_009_hand_spell_uses_exact_values_or_bound_damage() {
        let choice = snapshot(
            "You may cast an instant or sorcery spell with mana value 2 or 4 from your hand without paying its mana cost.",
        );
        let filter = &choice["effect"][0]["choice"]["candidates"]["SELECTOR"];
        assert_eq!(filter.to_string().matches("MANA_VALUE").count(), 2);
        let trigger = snapshot(
            "Whenever Synthetic Probe deals combat damage to a player, you may cast an artifact spell with mana value less than or equal to that damage from your hand without paying its mana cost.",
        );
        assert!(trigger.to_string().contains("event.amount"));
        reject(&[
            "You may cast a creature spell with mana value equal to that damage from your hand without paying its mana cost.",
            "You may cast an instant spell with mana value 2 or 4 or unknown from your hand without paying its mana cost.",
        ]);
    }

    #[test]
    fn req_ing_009_exiled_cards_grant_or_cast_only_the_current_object() {
        let card = snapshot(
            "Exile target instant card from your graveyard. Copy it. You may cast the copy.",
        );
        let movement = &card["effect"][0];
        assert_eq!(movement["op"], "FOLLOW_MOVE");
        let copy = &movement["body"][1];
        assert_eq!(copy["id"], "native.copy.cast_copy_of_card");
        assert_eq!(copy["params"]["objects"]["var"], movement["bind"]);
        assert_eq!(copy["params"]["optional"], true);
        assert!(copy["params"].get("withoutPaying").is_none());
        let free = snapshot(
            "Exile target sorcery card from a graveyard. Copy that card. You may cast the copy without paying its mana cost.",
        );
        assert_eq!(
            free["effect"][0]["body"][1]["params"]["withoutPaying"],
            true
        );
        let grant = snapshot(
            "Exile target artifact. Until your next turn, you may cast that card, and mana of any type can be spent to cast that spell.",
        );
        assert_eq!(
            grant["effect"][0]["body"][1]["alsoAs"],
            "CAST_ONLY:ANY_TYPE"
        );
        reject(&[
            "Mill three cards. Copy that card. You may cast the copy.",
            "Exile two target instant cards from a graveyard. Copy it. You may cast the copy.",
        ]);
    }

    #[test]
    fn req_ing_009_grant_spending_matches_the_cast_route() {
        let top = snapshot(
            "Exile the top two cards of target player's library. Until your next turn, you may play those cards, and you may spend mana as though it were mana of any color to cast those spells.",
        );
        assert!(top.to_string().contains("PLAY:ANY_COLOR"));
        let later = snapshot(
            "During your next turn, you may cast target artifact card from an opponent's graveyard, and mana of any type can be spent to cast that spell.",
        );
        assert_eq!(
            later["effect"][0]["alsoAs"],
            "CAST_DURING_NEXT_TURN:ANY_TYPE"
        );
        let now = snapshot(
            "You may cast target enchantment card from a graveyard, and mana of any type can be spent to cast that spell. If that spell would be put into a graveyard, exile it instead.",
        );
        let op = &now["effect"][0]["body"][0];
        assert_eq!(op["spendAs"], "ANY_TYPE");
        assert_eq!(op["exileOnGraveyard"], true);
        let timed = snapshot(
            "Until end of turn, you may cast target sorcery card from your graveyard without paying its mana cost. If that spell would be put into a graveyard, exile it instead.",
        );
        let grant = &timed["effect"][0];
        assert_eq!(grant["alsoAs"], "CAST_WITHOUT_PAYING");
        assert_eq!(grant["exileOnGraveyard"], true);
        assert_eq!(grant["duration"]["kind"], "UNTIL_END_OF_TURN");
        reject(&[
            "You may cast target sorcery card from your graveyard this turn. If that spell would be put into a graveyard, exile it instead unless you pay {2}.",
            "You may cast target artifact card from a graveyard, and mana of any type can be spent to activate that ability.",
        ]);
    }

    #[test]
    fn req_ing_009_grave_cast_destination_is_bound_to_one_spell() {
        let paid = snapshot(
            "You may cast target sorcery card from your graveyard. If that spell would be put into your graveyard, exile it instead.",
        );
        let op = &paid["effect"][0]["body"][0];
        assert_eq!(op["objects"]["slot"], 0);
        assert_eq!(op["exileOnGraveyard"], true);
        assert!(op.get("withoutPaying").is_none());
        let free = snapshot(
            "You may cast target artifact card from a graveyard without paying its mana cost. If that spell would be put into a graveyard, exile it instead.",
        );
        let op = &free["effect"][0]["body"][0];
        assert_eq!(op["withoutPaying"], true);
        assert_eq!(op["exileOnGraveyard"], true);
        let choice = snapshot(
            "You may cast an instant spell with mana value 4 or less from your graveyard. If that spell would be put into a graveyard, exile it instead.",
        );
        assert_eq!(choice["effect"][0]["op"], "CHOOSE_FROM");
        assert_eq!(choice["effect"][0]["body"][0]["exileOnGraveyard"], true);
        assert!(choice["effect"][0]["choice"].get("hidden").is_none());
        reject(&[
            "You may cast target sorcery card from an opponent's graveyard. If that spell would be put into your graveyard, exile it instead.",
            "You may cast target artifact card from a graveyard. If that spell would be put into a graveyard, exile it instead and unparsed.",
        ]);
    }

    #[test]
    fn req_ing_009_library_mill_follows_only_the_completed_batch() {
        let a = snapshot(
            "Mill seven cards. You may put a land card from among the milled cards into your hand. If you don't, you gain 4 life.",
        );
        let group = &a["effect"][0];
        assert_eq!(group["op"], "FOLLOW_MOVE");
        let pick = &group["body"][1];
        assert_eq!(
            pick["choice"]["candidates"]["SELECTOR"]["conditions"][0]["var"],
            group["bind"]
        );
        assert_eq!(pick["body"][0]["else"][0]["op"], "GAIN_LIFE");
        let b = snapshot(
            "Mill six cards, then put an artifact or instant card from among them into your hand.",
        );
        assert_eq!(b["effect"][0]["body"][1]["choice"]["min"]["LITERAL"], 1);
        let c =
            snapshot("Discard two cards. If a land card was discarded this way, draw three cards.");
        assert_eq!(c["effect"][0]["body"][1]["then"][0]["op"], "DRAW");
        reject(&[
            "Discard two cards. If a creature card was milled this way, draw two cards.",
            "Target opponent mills seven cards. You may put a card milled this way into your hand.",
            "Mill seven cards. You may put an instant card milled this way onto the battlefield.",
        ]);
    }

    #[test]
    fn req_ing_009_library_choice_keeps_disjoint_qualities() {
        let a = snapshot(
            "Look at the top eight cards of your library. You may reveal a Forest card or an artifact card with mana value 7 or less from among them and put it into your hand. Put the rest into your graveyard.",
        );
        let take = &a["effect"][2];
        assert_eq!(take["choice"]["max"]["LITERAL"], 1);
        assert_eq!(take["objects"]["conditions"][1]["op"], "OR");
        let terms = &take["objects"]["conditions"][1]["conditions"];
        assert!(!terms[0].to_string().contains("MANA_VALUE"));
        assert!(terms[1].to_string().contains("MANA_VALUE"));
        reject(&[
            "Look at the top eight cards of your library. You may put a land card or a creature card from among them into your hand.",
        ]);
    }

    #[test]
    fn req_ing_009_library_divider_and_pile_chooser() {
        let a = snapshot(
            "Reveal the top seven cards of your library. An opponent separates them into two piles. Put one pile into your hand and the other into your graveyard.",
        );
        let pick = &a["effect"][2]["body"][0];
        assert_eq!(pick["pileChooser"]["ref"], "CONTROLLER");
        assert_eq!(pick["choice"]["chooser"]["var"], "$pilePlayer");
        assert_eq!(pick["choice"]["min"]["LITERAL"], 0);
        assert_eq!(pick["choice"]["hidden"], false);
        let a = snapshot(
            "Look at the top six cards of your library and separate them into a face-up pile and a face-down pile. Target opponent chooses one of those piles. Put that pile into your hand and the other into your graveyard.",
        );
        let pick = &a["effect"][2];
        assert_eq!(pick["choice"]["hidden"], true);
        assert_eq!(pick["choice"]["chooser"]["ref"], "CONTROLLER");
        assert_eq!(pick["pileChooser"]["slot"], 0);
        let a = snapshot(
            "Target opponent looks at the top seven cards of your library and separates them into a face-up pile and a face-down pile. Put one pile into your hand and the other into your graveyard.",
        );
        assert_eq!(a["effect"][1]["player"]["slot"], 0);
        assert_eq!(a["effect"][2]["choice"]["chooser"]["slot"], 0);
        assert_eq!(a["effect"][2]["pileChooser"]["ref"], "CONTROLLER");
        reject(&[
            "Look at the top six cards of your library. An opponent separates them into two piles. Put one pile into your hand and the other into your graveyard.",
        ]);
    }

    #[test]
    fn req_ing_009_library_opponent_decisions_preserve_timing() {
        let a = snapshot(
            "Reveal the top eight cards of your library. An opponent chooses an artifact card from among them. Put that card onto the battlefield and the rest into your graveyard.",
        );
        assert!(a.get("targets").is_none());
        let chooser = &a["effect"][2];
        assert_eq!(chooser["choice"]["kind"], "PLAYER");
        assert_eq!(
            chooser["body"][0]["choice"]["chooser"]["var"],
            chooser["bind"]
        );
        assert_eq!(chooser["body"][0]["body"][0]["toZone"], "BATTLEFIELD");
        assert_eq!(a["effect"][3]["toZone"], "GRAVEYARD");
        let a = snapshot(
            "Reveal the top six cards of your library. Target opponent chooses one of them. Put that card into your graveyard and the rest into your hand.",
        );
        assert_eq!(a["targets"][0]["slot"], 0);
        assert_eq!(a["effect"][2]["choice"]["chooser"]["slot"], 0);
        reject(&[
            "Look at the top eight cards of your library. An opponent chooses one of them. Put that card into your graveyard and the rest into your hand.",
        ]);
    }

    #[test]
    fn req_ing_009_shared_properties_at_look_and_resolution() {
        let a = snapshot(
            "At the beginning of your upkeep, you may look at the top card of your library. If it shares a creature type with ~, you may reveal it. If you do, draw three cards.",
        );
        let check = &a["effect"][0]["body"][2];
        let filter = &check["cond"]["lhs"]["COUNT"]["conditions"][1];
        assert_eq!(filter["pred"], "SHARES");
        assert_eq!(filter["attr"], "CREATURE_TYPE");
        assert_eq!(filter["with"]["ref"], "SELF");
        assert_eq!(check["then"][0]["body"][0]["op"], "REVEAL");
        assert_eq!(check["then"][0]["body"][1]["op"], "DRAW");
        let a =
            snapshot("Tap target artifact and each other artifact that shares a color with it.");
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let objects = &a["effect"][0]["objects"];
        assert_eq!(objects["op"], "OR");
        assert_eq!(objects["conditions"][0]["pred"], "SAME_AS");
        assert_eq!(objects["conditions"][1]["conditions"][1]["with"]["slot"], 0);
        let a = snapshot("Destroy target creature that shares a card type with ~.");
        assert_eq!(
            a["targets"][0]["selector"]["conditions"][1]["attr"],
            "CARD_TYPE"
        );
        reject(&[
            "Tap target artifact that shares a color with it.",
            "Look at the top four cards of your library. If it shares a color with ~, you may reveal it. If you do, draw three cards.",
            "Tap target creature and each other creature that shares a power with it.",
        ]);
    }

    #[test]
    fn req_ing_009_free_timed_permission() {
        for (text, mode) in [
            (
                "Exile the top seven cards of your library. You may play them this turn without paying their mana costs.",
                "PLAY_WITHOUT_PAYING",
            ),
            (
                "Exile the top card of your library. During your next turn, you may cast it without paying its mana cost.",
                "CAST_FREE_DURING_NEXT_TURN",
            ),
            (
                "Exile the top card of your library. Until your next end step, you may play it without paying its mana cost.",
                "PLAY_WITHOUT_PAYING",
            ),
        ] {
            let a = snapshot(text);
            let grant = &a["effect"][2];
            assert_eq!(grant["op"], "PLAY_PERMISSION_GRANT");
            assert_eq!(grant["alsoAs"], mode);
        }
    }

    #[test]
    fn req_ing_009_library_lists_fix_membership_before_moves() {
        let a = snapshot(
            "Look at the top eight cards of your library. You may reveal an artifact, enchantment, or battle card from among them and put it into your hand. Then put the rest on the bottom in any order.",
        );
        assert_eq!(a["effect"][2]["objects"]["conditions"][1]["op"], "OR");
        assert_eq!(a["effect"][3]["objects"]["key"], a["effect"][0]["key"]);
        let a = snapshot(
            "Reveal the top nine cards of your library. Put all enchantment and battle cards revealed this way into your hand and the rest into your graveyard.",
        );
        let take = &a["effect"][2];
        assert_eq!(take["choice"]["min"]["COUNT"], take["objects"]);
        assert_eq!(take["choice"]["min"], take["choice"]["max"]);
        let a = snapshot(
            "Look at the top six cards of your library. You may reveal any number of land cards from among them and put the revealed cards into your hand. Put the rest into your graveyard.",
        );
        assert_eq!(a["effect"][2]["choice"]["upTo"], true);
        assert_eq!(
            a["effect"][2]["choice"]["max"]["COUNT"]["key"],
            a["effect"][0]["key"]
        );
        let a = snapshot(
            "Look at the top seven cards of your library. You may reveal an artifact card and/or an enchantment card from among them and put the revealed cards into your hand. Put the remaining cards into your graveyard.",
        );
        let first = &a["effect"][2];
        let second = &first["body"][0];
        assert_eq!(
            second["choice"]["candidates"]["SELECTOR"]["conditions"][1]["condition"]["var"],
            first["bind"]
        );
        assert_eq!(second["body"][0]["objects"]["op"], "OR");
        assert_eq!(a["effect"][3]["toZone"], "GRAVEYARD");
        reject(&[
            "Look at the top six cards of your library. You may put a land card and/or a creature card from among them into your hand.",
            "Reveal the top nine cards of your library. Put all artifact, instant, or land cards revealed this way onto the battlefield.",
        ]);
    }

    #[test]
    fn req_ing_009_face_down_library_access_and_random_grants() {
        let a = snapshot(
            "Exile the top four cards of target opponent's library face down. You may look at and play those cards for as long as they remain exiled.",
        );
        let steps = &a["effect"];
        assert_eq!(steps[1]["faceDown"], true);
        assert_eq!(steps[2]["op"], "LOOK_AT");
        assert_eq!(steps[2]["player"]["ref"], "CONTROLLER");
        assert_eq!(steps[3]["objects"], steps[2]["objects"]);
        let a = snapshot(
            "Exile two random cards from your library face down and look at them. Until end of turn, you may cast those cards.",
        );
        let steps = &a["effect"];
        assert_eq!(steps[1]["choice"]["random"], true);
        assert_eq!(steps[1]["choice"]["max"]["LITERAL"], 2);
        assert_eq!(steps[3]["alsoAs"], "CAST_ONLY");
        let a = snapshot(
            "Look at the top five cards of your library. Exile one of them face down and put the rest on the bottom of your library in any order. You may play the exiled card this turn.",
        );
        let steps = &a["effect"];
        assert_ne!(steps[0]["key"], steps[2]["key"]);
        assert_eq!(steps[4]["op"], "LOOK_AT");
        assert_eq!(steps[5]["objects"]["key"], steps[0]["key"]);
        assert_eq!(steps[6]["objects"]["key"], steps[2]["key"]);
        reject(&[
            "Exile the top card of your library face down. You may play it this turn.",
            "Exile the top two cards of your library face down. You may look at and play those cards until the beginning of an opponent's next upkeep.",
        ]);
    }

    #[test]
    fn req_ing_009_temporary_grave_and_control_permissions() {
        let a = snapshot("Mill a card. You may play that card this turn.");
        let cast = &a["effect"][0]["body"][1];
        assert_eq!(cast["op"], "PLAY_PERMISSION_GRANT");
        assert_eq!(cast["objects"]["zones"][0], "GRAVEYARD");
        assert_eq!(cast["objects"]["var"], a["effect"][0]["bind"]);
        let a = snapshot(
            "Exile the top three cards of target opponent's library. For as long as you control ~, you may cast those cards.",
        );
        let permission = &a["effect"][2];
        assert_eq!(permission["duration"]["kind"], "WHILE_CONTROLLED_BY");
        assert_eq!(permission["alsoAs"], "CAST_ONLY");
        reject(&[
            "Mill three cards. You may play that card this turn.",
            "Mill a card. You may play it for as long as it remains exiled.",
            "Each player reveals the top card of their library. You may play those cards this turn.",
        ]);
    }

    #[test]
    fn req_ing_009_owned_library_head_and_consequences() {
        let a = snapshot(
            "Target opponent exiles the top three cards of their library. You may play those cards this turn.",
        );
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["objects"]["player"]["slot"], 0);
        assert_eq!(a["effect"][2]["who"]["ref"], "CONTROLLER");
        let a = snapshot(
            "Each player reveals the top card of their library, loses life equal to its mana value, then puts it into their hand.",
        );
        let steps = &a["effect"];
        assert_eq!(
            steps[0]["objects"]["conditions"][1]["pred"],
            "ZONE_POSITION"
        );
        assert_eq!(steps[2]["player"]["players"], "ALL_PLAYERS");
        assert!(steps[2]["amount"].to_string().contains("$effectRecipient"));
        assert_eq!(steps[3]["toZone"], "HAND");
        let a = snapshot(
            "Each opponent reveals the top six cards of their library, puts all creature cards revealed this way onto the battlefield tapped, and exiles the rest.",
        );
        let steps = &a["effect"];
        assert_eq!(steps[2]["toZone"], "BATTLEFIELD");
        assert!(steps[2]["underControlOf"].is_null());
        assert_eq!(steps[3]["toZone"], "EXILE");
        let a = snapshot(
            "Whenever ~ attacks, defending player reveals the top card of their library. If it's an artifact card, that player puts it into their hand.",
        );
        assert_eq!(a["effect"][2]["op"], "IF");
        let a = snapshot(
            "At the beginning of each player's draw step, that player draws an additional card, then discards a card.",
        );
        assert_eq!(a["effect"][0]["player"]["ref"], "THAT_PLAYER");
        assert_eq!(a["effect"][1]["player"], a["effect"][0]["player"]);
        let a = snapshot(
            "Exile the top two cards of each opponent's library. Until end of turn, you may cast spells from among those exiled cards, and you may spend mana as though it were mana of any color to cast those spells.",
        );
        let steps = &a["effect"];
        assert_eq!(
            steps[0]["objects"]["conditions"][1]["pred"],
            "ZONE_POSITION"
        );
        assert_eq!(steps[1]["toZone"], "EXILE");
        assert_eq!(steps[2]["alsoAs"], "CAST_ONLY:ANY_COLOR");
        assert_eq!(steps[2]["objects"]["key"], steps[0]["key"]);
        reject(&[
            "Target player reveals the top two cards of their library, then puts that card into their hand.",
            "Each opponent exiles the top card of their library. You may cast it without paying its mana cost.",
        ]);
    }

    #[test]
    fn req_ing_009_ordered_offers_budget_combined_results() {
        let a = snapshot(
            "Exile the top eight cards of your library. You may cast up to three artifact spells with total mana value 7 or less from among them without paying their mana costs.",
        );
        let cast = &a["effect"][2];
        assert_eq!(cast["maxSpells"]["LITERAL"], 3);
        assert_eq!(cast["maxManaValue"]["LITERAL"], 7);
        let a = snapshot(
            "Each opponent exiles cards from the top of their library until they exile an artifact card. You may cast up to two spells from among those artifact cards without paying their mana costs.",
        );
        let prefix = &a["effect"][0];
        assert_eq!(prefix["op"], "LIBRARY_UNTIL");
        assert_eq!(prefix["combined"], true);
        assert_eq!(prefix["body"][0]["objects"]["var"], "$libraryMatched");
        let a = snapshot(
            "Each player reveals cards from the top of their library until they reveal an artifact card. You may cast any number of enchantment spells from among cards revealed this way without paying their mana costs.",
        );
        assert_eq!(a["effect"][0]["body"][0]["objects"]["var"], "$libraryBatch");
        reject(&[
            "Each opponent exiles cards from the top of their library until they exile an artifact card. You may cast up to two spells from among those enchantment cards without paying their mana costs.",
            "Reveal the top four cards of your library. You may cast up to two cards with total mana value 5 or less from among them.",
        ]);
    }

    #[test]
    fn req_ing_009_ordered_casts_restrict_cards_and_spell_faces_separately() {
        let a = snapshot(
            "Exile the top seven cards of your library. You may cast any number of artifact spells from among those cards without paying their mana costs. Put the rest on the bottom of your library in a random order.",
        );
        let cast = &a["effect"][2];
        assert_eq!(cast["offer"], "ANY");
        assert_eq!(cast["objects"]["zones"][0], "EXILE");
        assert_eq!(cast["objects"]["key"], a["effect"][0]["key"]);
        assert_eq!(cast["withoutPaying"], true);
        assert!(cast["spellFilter"].is_object());
        assert_eq!(a["effect"][3]["choice"]["random"], true);
        let a = snapshot(
            "Reveal the top five cards of your library. You may cast any number of enchantment cards from among them.",
        );
        assert!(a["effect"][2]["spellFilter"].is_null());
        assert_eq!(a["effect"][2]["objects"]["op"], "AND");
        assert!(a["effect"][2]["withoutPaying"].is_null());
        let a = snapshot(
            "Exile the top six cards of target opponent's library. You may cast one of them, and you may spend mana as though it were mana of any color to cast that spell.",
        );
        assert_eq!(a["effect"][2]["spendAs"], "ANY_COLOR");
        let a = snapshot(
            "Reveal the top seven cards of target player's library. You may cast instant and sorcery spells from among them with mana value 3 or less without paying their mana costs. Then that player puts the rest into their graveyard.",
        );
        assert_eq!(a["effect"][2]["spellFilter"]["op"], "AND");
        assert_eq!(a["effect"][3]["toZone"], "GRAVEYARD");
        reject(&[
            "Look at the top five cards of your library. You may cast a spell from among the exiled cards.",
        ]);
        reject(&[
            "Exile the top six cards of your library. You may cast a spell from among those cards without paying their mana costs.",
        ]);
    }

    #[test]
    fn req_ing_009_library_keep_and_cast_selected() {
        let a = snapshot(
            "Look at the top seven cards of your library. You may reveal a battle card from among them and put it on top of your library. Put the rest on the bottom of your library in a random order.",
        );
        let choice = &a["effect"][2];
        assert_eq!(choice["body"][0]["op"], "REVEAL");
        assert_eq!(
            choice["body"][1]["objects"]["conditions"][1]["condition"]["var"],
            choice["bind"]
        );
        let a = snapshot(
            "Look at the top eight cards of your library. You may cast a creature spell with mana value 2 or less from among them without paying its mana cost. Put the rest into your graveyard.",
        );
        assert_eq!(a["effect"][2]["op"], "CAST_FROM");
        assert_eq!(a["effect"][2]["offer"], "ONE");
        assert!(
            a["effect"][2]["spellFilter"]
                .to_string()
                .contains("IS_CREATURE")
        );
        assert_eq!(a["effect"][3]["objects"]["zones"][0], "LIBRARY");
        let a = snapshot(
            "Reveal the top card of your library. If it's a creature card with mana value 3 or less, put it onto the battlefield tapped and attacking. Otherwise, put it into your hand.",
        );
        assert_eq!(a["effect"][2]["attacking"], true);
        assert_eq!(a["effect"][3]["toZone"], "HAND");
    }

    #[test]
    fn req_ing_009_library_until_tracks_remaining_batch() {
        let a = snapshot(
            "Exile cards from the top of your library until you exile an artifact, enchantment, or battle card. You may cast that card without paying its mana cost. Then put the exiled cards that weren't cast this way on the bottom of your library in a random order.",
        );
        let op = &a["effect"][0];
        assert_eq!(op["filter"]["op"], "OR");
        assert_eq!(
            op["body"][0]["body"][0]["objects"]["var"],
            "$libraryMatched"
        );
        assert_eq!(op["body"][1]["objects"]["var"], "$libraryBatch");
        assert_eq!(op["body"][1]["objects"]["zones"][0], "EXILE");
        let a = snapshot(
            "Reveal cards from the top of your library until you reveal a battle card. You may cast that card without paying its mana cost. If you don't, put that card into your hand. Put the rest on the bottom of your library in a random order.",
        );
        let body = &a["effect"][0]["body"];
        assert_eq!(body[1]["objects"]["var"], "$libraryMatched");
        assert_eq!(body[2]["objects"]["var"], "$libraryOther");
        let a = snapshot(
            "Reveal cards from the top of your library until you reveal three artifact cards. Put those artifact cards onto the battlefield tapped and shuffle the rest of the revealed cards into your library.",
        );
        assert_eq!(a["effect"][0]["body"][1]["op"], "SHUFFLE");
        reject(&[
            "Reveal cards from the top of your library until you reveal three artifact cards. Put those creature cards onto the battlefield.",
            "Reveal cards from the top of your library until you reveal a battle card. You may cast it without paying its mana cost. Then put the exiled cards on the bottom of your library in any order.",
        ]);
    }
}
