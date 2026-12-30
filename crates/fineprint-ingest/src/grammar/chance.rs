// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Several dice or coins at once (REQ-ING-005, REQ-DSL-010; CR 705, 706). RANDOM_TRIAL makes all the
//! throws and then runs its body once, which reads how they came out. Every sentence after the throw
//! has to read a result; otherwise the ability stays residue.

use super::semantic::{Targets, quantity};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

/// The results that "for each ..." counts.
const ITEMS: [(&str, &str, Kind); 11] = [
    ("heads", "heads", Kind::Heads),
    ("tails", "tails", Kind::Heads),
    ("coin that comes up heads", "heads", Kind::Heads),
    ("coin that comes up tails", "tails", Kind::Heads),
    ("flip you win", "wins", Kind::Calls),
    ("flip you won", "wins", Kind::Calls),
    ("flip you lose", "losses", Kind::Calls),
    ("flip you lost", "losses", Kind::Calls),
    ("even result", "even", Kind::Dice),
    ("odd result", "odd", Kind::Dice),
    ("different result", "distinct", Kind::Dice),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Coins of which only the side matters: nobody calls them.
    Heads,
    /// Coins that the player calls.
    Calls,
    Dice,
}

/// A number of dice or coins.
fn many(word: &str) -> Option<Value> {
    if word == "x" {
        return Some(json!("X"));
    }
    Some(json!({"LITERAL":quantity(word).filter(|n| *n > 0)?}))
}

/// Reads `trial.<key>` wherever `v` reads the single result.
fn rename(v: &mut Value, key: &str) -> usize {
    match v {
        Value::Array(items) => items.iter_mut().map(|v| rename(v, key)).sum(),
        Value::Object(map) => {
            if map.get("MEMORY").is_some_and(|m| m == "trial.result") {
                map.insert("MEMORY".into(), json!(format!("trial.{key}")));
                return 1;
            }
            map.values_mut().map(|v| rename(v, key)).sum()
        }
        _ => 0,
    }
}

impl Targets {
    /// The instructions of a `chance_action`.
    pub(super) fn chance(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<Vec<Value>> {
        let text = text.trim_end_matches('.');
        if let Some(rest) = text.strip_prefix("flip a coin. if ") {
            return self.uncalled(vocab, rest);
        }
        let (mut trial, kind, rest) = if let Some(rest) = text.strip_prefix("flip ") {
            if let Some(rest) = rest.strip_prefix("a coin until you lose a flip") {
                (json!({"untilLoss":true}), Kind::Calls, rest)
            } else {
                let (n, rest) = rest.split_once(" coins")?;
                let heads = rest.contains("heads") || rest.contains("tails");
                if heads && rest.contains(" flip") {
                    return None;
                }
                if heads {
                    (json!({"count":many(n)?,"uncalled":true}), Kind::Heads, rest)
                } else {
                    (json!({"count":many(n)?}), Kind::Calls, rest)
                }
            }
        } else {
            let (n, rest) = text.strip_prefix("roll ")?.split_once(' ')?;
            let (sides, rest) = if let Some(rest) = rest.strip_prefix('d') {
                let end = rest
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len());
                rest.split_at(end)
            } else {
                rest.split_once("-sided dice")?
            };
            let sides = quantity(sides).filter(|n| *n > 0)?;
            let ignored = [
                (" and ignore the lower roll", "HIGHEST"),
                (" and ignore the higher roll", "LOWEST"),
            ]
            .into_iter()
            .find_map(|(words, keep)| Some((rest.strip_prefix(words)?, keep)));
            if let Some((rest, keep)) = ignored {
                if n != "two" {
                    return None;
                }
                // What follows reads the one result, exactly as after a single die.
                let mut steps = self.piece(vocab, &format!("roll a d{sides}{rest}"))?;
                let first = steps.first_mut().filter(|s| s["op"] == "RANDOM_TRIAL")?;
                first["count"] = json!({"LITERAL":2});
                first["keep"] = json!(keep);
                return Some(steps);
            }
            let mut trial = json!({"count":many(n)?,"sides":sides});
            let rest = if let Some(rest) = rest.strip_prefix(" and choose one result") {
                if n != "two" {
                    return None;
                }
                trial["keep"] = json!("CHOSEN");
                rest
            } else {
                rest
            };
            (trial, Kind::Dice, rest)
        };
        // "Where X is ..." belongs to the number of throws.
        let rest = if trial["count"] == "X"
            && let Some(stated) = rest.strip_prefix(", where x is ")
        {
            let (value, rest) = stated.split_once(". ")?;
            trial["count"] = self.stated_value(vocab, value)?;
            format!(". {rest}")
        } else {
            rest.to_owned()
        };
        let mut body = Vec::new();
        for sentence in rest.strip_prefix(". ")?.split(". ") {
            let sentence = sentence.strip_prefix("then ").unwrap_or(sentence);
            body.extend(if trial.get("keep").is_some() {
                self.of_two(vocab, sentence)?
            } else {
                self.of_many(vocab, sentence, kind, &trial["count"])?
            });
        }
        trial["op"] = json!("RANDOM_TRIAL");
        trial["player"] = json!({"ref":"CONTROLLER"});
        trial["action"] = json!(if kind == Kind::Dice {
            "ROLL_DIE"
        } else {
            "FLIP_COIN"
        });
        trial["body"] = json!(body);
        Some(vec![trial])
    }

    /// CR 705.1. "If it comes up heads": the coin isn't called, and heads count as its result 1.
    fn uncalled(&mut self, vocab: &RulesVocabulary, rest: &str) -> Option<Vec<Value>> {
        let line = format!("flip a coin. if {rest}")
            .replace("if the coin comes up ", "if it comes up ")
            .replace("if it comes up heads, ", "if you win the flip, ")
            .replace("if it comes up tails, ", "if you lose the flip, ");
        if line.contains(" comes up ") || rest.contains(" the flip") {
            return None;
        }
        let mut steps = self.piece(vocab, &line)?;
        let first = steps.first_mut().filter(|s| s["op"] == "RANDOM_TRIAL")?;
        first["uncalled"] = json!(true);
        Some(steps)
    }

    /// The value of "where X is ...", through an instruction that takes any value.
    pub(super) fn stated_value(&mut self, vocab: &RulesVocabulary, value: &str) -> Option<Value> {
        let step = self.single(vocab, &format!("you gain x life, where x is {value}"))?;
        (step["op"] == "GAIN_LIFE").then(|| step["amount"].clone())
    }

    /// A sentence that reads "the result" as `key`.
    fn reading(&mut self, vocab: &RulesVocabulary, line: &str, key: &str) -> Option<Vec<Value>> {
        let prior = std::mem::replace(&mut self.trial_value, true);
        let steps = self.piece(vocab, line);
        self.trial_value = prior;
        let mut steps = steps?;
        let read: usize = steps.iter_mut().map(|s| rename(s, key)).sum();
        (read > 0).then_some(steps)
    }

    /// After "roll two dice and choose one result".
    fn of_two(&mut self, vocab: &RulesVocabulary, sentence: &str) -> Option<Vec<Value>> {
        match (
            sentence.contains("that result"),
            sentence.contains("the other result"),
        ) {
            (true, false) => self.reading(
                vocab,
                &sentence.replace("that result", "the result"),
                "result",
            ),
            (false, true) => self.reading(
                vocab,
                &sentence.replace("the other result", "the result"),
                "other",
            ),
            _ => None,
        }
    }

    fn of_many(
        &mut self,
        vocab: &RulesVocabulary,
        sentence: &str,
        kind: Kind,
        count: &Value,
    ) -> Option<Vec<Value>> {
        let item = |words: &str| {
            ITEMS
                .into_iter()
                .find(|(name, _, of)| *name == words && *of == kind)
                .map(|(_, key, _)| json!({"MEMORY":format!("trial.{key}")}))
        };
        if let Some(rest) = sentence.strip_prefix("for each ") {
            let (words, body) = rest.split_once(", ")?;
            let times = item(words)?;
            let body = self.piece(vocab, body)?;
            return Some(vec![json!({"op":"REPEAT","times":times,"body":body})]);
        }
        if let Some((main, words)) = sentence.split_once(" for each ") {
            let times = item(words)?;
            let mut step = self.single(vocab, main)?;
            let key = match step["op"].as_str()? {
                "GAIN_LIFE" | "LOSE_LIFE" | "DEAL_DAMAGE" => "amount",
                "DRAW" | "MILL" | "DISCARD" | "PUT_COUNTERS" | "CREATE_TOKEN" => "count",
                _ => return None,
            };
            let one = step[key].get("LITERAL")?.as_i64()?;
            step[key] = if one == 1 {
                times
            } else {
                json!({"MATH":{"op":"MUL","lhs":step[key],"rhs":times}})
            };
            return Some(vec![step]);
        }
        if let Some(rest) = sentence.strip_prefix("if both coins come up ") {
            let (side, body) = rest.split_once(", ")?;
            if *count != json!({"LITERAL":2}) || !matches!(side, "heads" | "tails") {
                return None;
            }
            let body = self.piece(vocab, body)?;
            return Some(vec![json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
                "lhs":{"MEMORY":format!("trial.{side}")},"rhs":{"LITERAL":2}},"then":body})]);
        }
        for (words, key, of) in [
            (
                "the number of coins that came up heads",
                "heads",
                Kind::Heads,
            ),
            (
                "the number of coins that came up tails",
                "tails",
                Kind::Heads,
            ),
            ("the number of flips you won", "wins", Kind::Calls),
            ("the total of those results", "total", Kind::Dice),
            ("the total result", "total", Kind::Dice),
            ("the highest result", "highest", Kind::Dice),
        ] {
            if of == kind && sentence.contains(words) {
                return self.reading(vocab, &sentence.replace(words, "the result"), key);
            }
        }
        None
    }
}
