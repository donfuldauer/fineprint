// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Splits a line into its head and its steps.

/// The places where the instructions of a line can start: after a trigger condition, after a cost,
/// or at the start.
pub(super) fn heads(text: &str) -> Vec<(&str, &str)> {
    let trigger = [
        "when ",
        "whenever ",
        "at the beginning ",
        "at end of combat",
    ]
    .iter()
    .any(|word| text.starts_with(word));
    if trigger {
        let stop = text.find(['.', '"']).unwrap_or(text.len());
        let mut cuts: Vec<_> = text[..stop]
            .match_indices(", ")
            .map(|(at, _)| at + 2)
            .collect();
        // An intervening condition belongs to the head.
        cuts.sort_by_key(|&at| {
            let conditional = |from: usize| text[from..].starts_with("if ");
            (conditional(at), at)
        });
        return cuts
            .into_iter()
            .filter(|&at| !text[at..].starts_with("if "))
            .take(6)
            .map(|at| text.split_at(at))
            .collect();
    }
    if let Some(at) = text.find(": ")
        && !text[..at].contains(['"', '.'])
    {
        return vec![text.split_at(at + 2)];
    }
    vec![("", text)]
}

/// The sentences of `text`. Text in quotes stays whole.
pub(super) fn sentences(text: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for piece in text.split(". ") {
        if open && let Some(last) = out.last_mut() {
            last.push_str(". ");
            last.push_str(piece);
        } else {
            out.push(piece.to_owned());
        }
        open ^= piece.matches('"').count() % 2 == 1;
    }
    (!open && out.len() <= 12 && out.iter().all(|s| !s.is_empty() && !s.contains('\n')))
        .then_some(out)
}

/// Whether a step can name something that an earlier one did.
pub(super) fn points_back(step: &str) -> bool {
    const WORDS: [&str; 24] = [
        "it",
        "its",
        "it's",
        "they",
        "their",
        "them",
        "those",
        "that",
        "this",
        "he",
        "she",
        "his",
        "her",
        "him",
        "otherwise",
        "instead",
        "rest",
        "others",
        "copy",
        "token",
        "tokens",
        "exiled",
        "chosen",
        "sacrificed",
    ];
    step.split([' ', ',', '\'', '.'])
        .any(|word| WORDS.contains(&word))
        || step.starts_with("if you do")
        || step.starts_with("when you do")
        || step.starts_with("if you don't")
}

/// Whether a step leaves out something that is already named: "each other creature".
pub(super) fn compares(step: &str) -> bool {
    step.split([' ', ','])
        .any(|word| matches!(word, "other" | "another" | "else"))
}

/// "If you do, " and its like at the start of a step, and what follows.
pub(super) fn outcome(step: &str) -> Option<(&str, &str)> {
    [
        "if you do, ",
        "when you do, ",
        "if you don't, ",
        "if they do, ",
        "if they don't, ",
        "if that player does, ",
        "if the player does, ",
    ]
    .iter()
    .find(|word| step.starts_with(*word))
    .map(|word| step.split_at(word.len()))
}

/// What happens in the other case.
pub(super) fn otherwise(step: &str) -> Option<&str> {
    step.strip_prefix("otherwise, ")
}

/// A condition at the start of a step, and what follows.
pub(super) fn condition(step: &str) -> Option<(&str, &str)> {
    let plain = step.strip_prefix("then ").unwrap_or(step);
    let starts = plain.starts_with("if ")
        || plain.starts_with("at the beginning of ")
        || plain.starts_with("at end of combat, ");
    if !starts || outcome(plain).is_some() || plain.contains(" instead") {
        return None;
    }
    let at = plain.find(", ")? + 2;
    Some(plain.split_at(at))
}

/// Two actions joined in one sentence: the second gets the subject of the first.
pub(super) fn joined(step: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if step.contains('"') {
        return out;
    }
    let subject = subject(step);
    // "Put that card into your hand and the rest into your graveyard."
    if step.starts_with("put ") {
        for (at, _) in step.match_indices(" and the ") {
            out.push((
                step[..at].to_owned(),
                format!("put {}", &step[at + " and ".len()..]),
            ));
        }
    }
    for joint in [", then ", " and ", ", and "] {
        for (at, _) in step.match_indices(joint) {
            let (left, right) = (&step[..at], &step[at + joint.len()..]);
            if left.split(' ').count() < 2 || !verb(right) {
                continue;
            }
            let right = match subject {
                Some(who) if third_person(right) => format!("{who} {right}"),
                None if third_person(right) => continue,
                _ => right.to_owned(),
            };
            out.push((left.to_owned(), right));
        }
    }
    out
}

/// The words for the subject of a sentence that isn't an instruction to its reader.
fn subject(step: &str) -> Option<&'static str> {
    const PLAYERS: [&str; 8] = [
        "target player ",
        "target opponent ",
        "that player ",
        "each player ",
        "each opponent ",
        "its controller ",
        "its owner ",
        "defending player ",
    ];
    const GROUPS: [&str; 2] = ["each player ", "each opponent "];
    if let Some(who) = GROUPS.iter().find(|who| step.starts_with(*who)) {
        return Some(who.trim_end());
    }
    if step.starts_with("~ ") {
        return Some("~");
    }
    if PLAYERS.iter().any(|who| step.starts_with(who)) {
        return Some("that player");
    }
    ["target ", "that ", "it "]
        .iter()
        .any(|word| step.starts_with(word))
        .then_some("it")
}

const VERBS: [&str; 46] = [
    "add",
    "attach",
    "cast",
    "choose",
    "conjure",
    "copy",
    "counter",
    "create",
    "deal",
    "destroy",
    "discard",
    "double",
    "draw",
    "exchange",
    "exile",
    "fight",
    "flip",
    "gain",
    "get",
    "have",
    "investigate",
    "look",
    "lose",
    "manifest",
    "mill",
    "pay",
    "play",
    "prevent",
    "proliferate",
    "put",
    "regenerate",
    "remove",
    "return",
    "reveal",
    "roll",
    "sacrifice",
    "scry",
    "search",
    "shuffle",
    "surveil",
    "take",
    "tap",
    "transform",
    "untap",
    "venture",
    "goad",
];

pub(super) fn first_word(text: &str) -> &str {
    text.split([' ', ',']).next().unwrap_or(text)
}

pub(super) fn third_person(text: &str) -> bool {
    let word = first_word(text);
    !VERBS.contains(&word)
        && word.strip_suffix('s').is_some_and(|stem| {
            VERBS.contains(&stem) || VERBS.contains(&stem.trim_end_matches('e'))
        })
        || word == "has"
}

/// Whether `word` is a verb as an instruction uses it.
pub(super) fn base_verb(word: &str) -> bool {
    VERBS.contains(&word)
}

/// The verb as an instruction uses it.
pub(super) fn stem(word: &str) -> &str {
    if VERBS.contains(&word) {
        return word;
    }
    word.strip_suffix("es")
        .filter(|w| VERBS.contains(w))
        .or_else(|| word.strip_suffix('s'))
        .unwrap_or(word)
}

/// The verb for one person.
pub(super) fn third(word: &str) -> String {
    match word {
        "have" => "has".into(),
        _ if ["ch", "sh", "x"].iter().any(|end| word.ends_with(end)) => format!("{word}es"),
        _ => format!("{word}s"),
    }
}

/// Whether an action starts here.
fn verb(text: &str) -> bool {
    let subjects = [
        "you ", "it ", "they ", "that ", "those ", "each ", "target ", "~ ", "its ",
    ];
    VERBS.contains(&first_word(text))
        || third_person(text)
        || subjects.iter().any(|who| text.starts_with(who))
}
