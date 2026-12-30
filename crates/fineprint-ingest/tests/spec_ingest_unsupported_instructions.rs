// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-007, REQ-ING-008 (issue #446): a mana ability in rules text whose cost a live match
//! can't have paid is UNSUPPORTED with a fault that names the cost, and one with a cost that
//! works has no fault. Synthetic text only.

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    grammar::Grammar,
    import::normalize::normalize_card,
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ID: &str = "00000000-0000-0000-0000-000000000001";
const TYPES: [&str; 3] = ["Artifact", "Land", "Creature"];

/// What becomes of a text.
#[derive(Debug)]
struct Read {
    /// Whether the grammar reads all of it.
    whole: bool,
    /// The definition that is built from it.
    built: CardDefinitionDSL,
    /// The diagnostics of the build.
    issues: Vec<String>,
    /// The status and the faults after registration in an engine of its own.
    status: SupportStatus,
    faults: Vec<String>,
}
fn read(kind: &str, text: &str) -> Read {
    let mut raw = json!({"oracle_id": ID, "name": "Synthetic Offer", "layout": "normal",
        "type_line": kind, "mana_cost": "{2}", "oracle_text": text});
    if kind == "Land" {
        raw["mana_cost"] = json!("");
    }
    if kind == "Creature" {
        raw["power"] = json!("1");
        raw["toughness"] = json!("1");
    }
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let records = [normalize_card(&raw).unwrap()];
    let whole = grammar.parse(&records[0]).fully_parsed();
    let mut out = build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    let built = out.definitions.remove(ID).unwrap();
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![built.clone()]);
    assert!(report.rejected.is_empty(), "{text}: {report:?}");
    Read {
        whole,
        built,
        issues: out.issues.remove(ID).unwrap_or_default(),
        status: engine.card_definition(ID).unwrap().support_status,
        faults: engine
            .get_card_support_report()
            .into_iter()
            .flat_map(|r| r.faults)
            .collect(),
    }
}
/// The names of the costs of the one mana ability of the card.
fn mana_costs(r: &Read) -> Vec<String> {
    let abilities = json!(r.built.faces[0].abilities);
    let all: Vec<&Value> = abilities
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["isManaAbility"] == true)
        .collect();
    assert_eq!(all.len(), 1, "{abilities}");
    let costs = all[0]["cost"].as_array().unwrap().iter();
    costs
        .map(|c| c["cost"].as_str().unwrap().to_owned())
        .collect()
}
/// Checks every text, with what is expected of it, on every card type and names all that fail.
fn each<T>(texts: &[(&str, T)], check: impl Fn(&Read, &T) -> Result<(), String>) {
    let mut failed = vec![];
    for (text, wanted) in texts {
        for kind in TYPES {
            let r = read(kind, text);
            if let Err(why) = check(&r, wanted) {
                failed.push(format!(
                    "{kind}, {text:?}: {why}: {:?} {:?}",
                    r.status, r.faults
                ));
            }
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// REQ-ING-008: the costs that a mana ability can have. The text compiles into a mana
/// ability, and neither the build nor the engine reports a fault.
#[test]
fn req_ing_008_mana_abilities_with_a_supported_cost_have_no_fault() {
    for (cost, names) in [
        ("{T}", vec!["TAP_SOURCE"]),
        ("Pay 1 life", vec!["PAY_LIFE"]),
        ("Discard a card", vec!["DISCARD"]),
        ("{1}", vec!["PAY_MANA"]),
        ("{1}, {T}", vec!["PAY_MANA", "TAP_SOURCE"]),
        ("{T}, Pay 1 life", vec!["TAP_SOURCE", "PAY_LIFE"]),
        (
            "{T}, Sacrifice Synthetic Offer",
            vec!["TAP_SOURCE", "SACRIFICE"],
        ),
        ("Sacrifice Synthetic Offer", vec!["SACRIFICE"]),
        (
            "{T}, Sacrifice a creature, Sacrifice a creature",
            vec!["TAP_SOURCE", "SACRIFICE", "SACRIFICE"],
        ),
        ("Discard a card, Discard a card", vec!["DISCARD", "DISCARD"]),
    ] {
        for output in ["{G}", "{C}", "{U}{G}"] {
            let one = format!("{cost}: Add {output}.");
            let more = format!("Flying\n{cost}: Add {output}.");
            each(&[(&one, &names), (&more, &names)], |r, names| {
                assert_eq!(mana_costs(r), **names);
                if r.status == SupportStatus::Unsupported || !r.faults.is_empty() {
                    return Err("has a fault".into());
                }
                if r.built.support_status != r.status || !r.issues.is_empty() {
                    return Err(format!("the build has issues: {:?}", r.issues));
                }
                Ok(())
            });
        }
    }
}

/// REQ-ING-007, REQ-ING-008: the text compiles into a mana ability with another cost. It is
/// UNSUPPORTED, in the build and in the engine, and the fault names the ability and the cost.
#[test]
fn req_ing_008_mana_abilities_with_another_cost_are_unsupported() {
    let texts = [
        ("Pay 0 life: Add {C}.", "PAY_LIFE"),
        ("{T}, Pay 0 life: Add {C}.", "PAY_LIFE"),
        ("{X}, {T}: Add {C}.", "PAY_MANA"),
        ("{X}: Add {G}.", "PAY_MANA"),
    ];
    each(&texts, |r, item| {
        assert!(mana_costs(r).iter().any(|c| c == item), "{r:?}");
        let parts = ["f0a0", "mana ability", "cost", item];
        let named = |all: &[String]| all.iter().any(|f| parts.iter().all(|p| f.contains(p)));
        if r.status != SupportStatus::Unsupported || !named(&r.faults) {
            return Err(format!("no fault names {item}"));
        }
        if r.built.support_status != SupportStatus::Unsupported || !named(&r.issues) {
            return Err(format!("the build does not name {item}: {:?}", r.issues));
        }
        Ok(())
    });
}

/// REQ-ING-008: whatever the cost or the output, a mana ability that the grammar doesn't read
/// as a whole is never taken for complete or VERIFIED.
#[test]
fn req_ing_008_unread_mana_abilities_are_not_accepted_as_complete() {
    let texts = [
        "Pay 0 life: Add {C}.",
        "{X}, {T}: Add {C}.",
        "{T}: Target player adds {G}.",
        "{T}: Add one mana of any color except green.",
    ];
    each(&texts.map(|t| (t, ())), |r, ()| {
        let incomplete = [SupportStatus::Partial, SupportStatus::Unsupported];
        if r.whole || !incomplete.contains(&r.status) {
            return Err(format!("taken for complete: {:?}", r.built));
        }
        if r.status == SupportStatus::Partial && r.built.known_gaps.is_none() {
            return Err("no gap is known".into());
        }
        Ok(())
    });
    // The control: texts that are read as a whole and that the engine carries out.
    let complete = [
        "{T}: You gain 1 life.",
        "{W/U}, {T}: Add {G}{G}.",
        "Sacrifice two creatures: Add {C}{C}.",
        "Remove a charge counter from Synthetic Offer: Add {G}.",
        "{T}: Add {G}. You gain 1 life.",
        "When Synthetic Offer enters, add {G}.",
    ];
    each(&complete.map(|t| (t, ())), |r, ()| {
        let whole = r.whole && r.status == SupportStatus::AutoParsed && r.faults.is_empty();
        whole.then_some(()).ok_or_else(|| "not accepted".into())
    });
}
