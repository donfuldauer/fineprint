// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The combined face of a meld pair and the texts that meld (REQ-ING-003, REQ-ING-005; CR 701.42,
//! 713.5c).

use fineprint_dsl::{
    card::{AbilityAST, CardDefinitionDSL, FaceKind, SupportStatus},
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

const A: &str = "00000000-0000-0000-0000-00000000000a";
const B: &str = "00000000-0000-0000-0000-00000000000b";
const RESULT: &str = "00000000-0000-0000-0000-00000000000c";
const MELDS: &str = "At the beginning of combat on your turn, if you both own and control Orla \
    and a creature named Vex, the Gray Lamp, exile them, then meld them into Orla, Lamp of Tin.";

fn run(cards: &[Value]) -> BTreeMap<String, CardDefinitionDSL> {
    let records: Vec<_> = cards.iter().map(|c| normalize_card(c).unwrap()).collect();
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    build(&records, &grammar, &Overrides::default(), &BTreeMap::new())
        .unwrap()
        .definitions
}
fn part(id: &str, name: &str, text: &str) -> Value {
    json!({"oracle_id":id,"name":name,"layout":"meld","type_line":"Legendary Creature",
        "mana_cost":"{2}","power":"2","toughness":"2","oracle_text":text,"all_parts":[
            {"component":"meld_part","name":"Orla, the Tin Heron"},
            {"component":"meld_part","name":"Vex, the Gray Lamp"},
            {"component":"meld_result","name":"Orla, Lamp of Tin"}]})
}
/// The pair and its combined face, with these texts.
fn cards(front: &str, combined: &str) -> [Value; 3] {
    let mut result = part(RESULT, "Orla, Lamp of Tin", combined);
    result["mana_cost"] = json!("");
    [
        part(A, "Orla, the Tin Heron", &format!("Flying\n{front}")),
        part(B, "Vex, the Gray Lamp", "Flying"),
        result,
    ]
}
fn whole(d: &CardDefinitionDSL) {
    assert_eq!(d.support_status, SupportStatus::AutoParsed, "{d:?}");
}

/// REQ-ING-003: the card that melds the pair carries the combined face, the other one does not.
/// Every ability of the definition has an id of its own.
#[test]
fn req_ing_003_one_card_carries_the_combined_face() {
    let combined = "Flying, vigilance\nWhenever Orla attacks, you gain 7 life.\n\
        Your opponents can't cast artifact spells with mana value 6 or greater.";
    let out = run(&cards(MELDS, combined));
    let (a, b) = (&out[A], &out[B]);
    whole(a);
    whole(b);
    let kinds = |d: &CardDefinitionDSL| d.faces.iter().map(|f| f.face_kind).collect::<Vec<_>>();
    assert_eq!(kinds(a), [FaceKind::Main, FaceKind::MeldResult]);
    assert_eq!(kinds(b), [FaceKind::Main]);
    assert_eq!(a.faces[1].name, "Orla, Lamp of Tin");
    let mut ids: Vec<_> = a
        .faces
        .iter()
        .flat_map(|f| &f.abilities)
        .map(|x| x.base().ability_id.clone())
        .collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!((ids.len(), all), (6, 6));
}

/// REQ-ING-003, R11: what is missing in the combined face is a gap of the card that carries it.
#[test]
fn req_ing_003_gaps_of_the_combined_face_are_reported() {
    let unknown = "Whenever Orla sings, the moon answers.";
    let out = run(&cards(MELDS, unknown));
    assert_eq!(out[A].support_status, SupportStatus::Partial);
    assert_eq!(out[B].support_status, SupportStatus::AutoParsed);
    let [a, b, _] = cards(MELDS, unknown);
    let alone = run(&[a, b]);
    let gaps = alone[A].known_gaps.as_ref().unwrap();
    assert!(gaps.iter().any(|g| g.contains("meld result")), "{gaps:?}");
}

fn melding(front: &str) -> Value {
    let out = run(&cards(front, "Vigilance"));
    whole(&out[A]);
    let last = out[A].faces[0].abilities.last().unwrap();
    assert!(!matches!(last, AbilityAST::Keyword(_)));
    json!(last)
}

/// REQ-ING-005, CR 603.4, 701.42a: the test of a trigger is checked twice; one or more partners
/// satisfy it, and the player chooses one of them.
#[test]
fn req_ing_005_a_trigger_that_melds() {
    let a = melding(MELDS);
    let tests = a["interveningIf"]["conditions"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    assert!(tests.iter().all(|t| t["cmp"] == "GE"), "{tests:?}");
    assert!(
        a["interveningIf"]
            .to_string()
            .contains("Vex, the Gray Lamp")
    );
    assert_eq!(a["effect"][0]["op"], "CHOOSE_FROM");
    let paid = melding(
        "At the beginning of your upkeep, if you both own and control Orla and a creature named \
         Vex, the Gray Lamp, you may pay {4}{U}. If you do, exile them, then meld them into Orla, \
         Lamp of Tin.",
    );
    assert_eq!(paid["effect"][0]["op"], "UNLESS");
    assert_eq!(paid["effect"][0]["cost"][0]["mana"], "{4}{U}");
}

/// REQ-ING-005: an activated ability tests on resolution; an attacking pair stays in combat.
#[test]
fn req_ing_005_other_texts_that_meld() {
    let a = melding(
        "{6}{W}: If you both own and control Orla and a creature named Vex, the Gray Lamp, exile \
         them, then meld them into Orla, Lamp of Tin. Activate only as a sorcery.",
    );
    assert_eq!(a["effect"][0]["op"], "IF");
    let b = melding(
        "Whenever you attack, you gain 6 life. If Orla, the Tin Heron and a creature named Vex, \
         the Gray Lamp are attacking, and you both own and control them, exile them, then meld \
         them into Orla, Lamp of Tin. It enters tapped and attacking.",
    );
    assert!(b.get("interveningIf").is_none_or(Value::is_null));
    assert!(b.to_string().contains("native.action.meld"));
    let missing = "At the beginning of your upkeep, if you both own and control Orla and a \
        creature named Vex, the Gray Lamp, exile them, then meld them into Orla, Lamp of Tin. It \
        enters tapped and attacking.";
    let out = run(&cards(missing, "Vigilance"));
    assert_eq!(out[A].support_status, SupportStatus::Partial);
}
