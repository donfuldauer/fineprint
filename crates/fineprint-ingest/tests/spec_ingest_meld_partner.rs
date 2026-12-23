// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-003, SRS §4.2 (CR 701.42b, 713.1): `meldPartner` is the `cardDefId` of the other
//! half of the pair, resolved within the import.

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

const A: &str = "00000000-0000-0000-0000-00000000000a";
const B: &str = "00000000-0000-0000-0000-00000000000b";
const RESULT: &str = "00000000-0000-0000-0000-00000000000c";
const OTHER: &str = "00000000-0000-0000-0000-00000000000d";

fn run(cards: &[Value]) -> BTreeMap<String, CardDefinitionDSL> {
    let records: Vec<_> = cards.iter().map(|c| normalize_card(c).unwrap()).collect();
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    build(&records, &grammar, &Overrides::default(), &BTreeMap::new())
        .unwrap()
        .definitions
}

/// One record of the set "Synthetic Bravo" + "Synthetic Zulu" = `result`.
fn meld(id: &str, name: &str, result: &str) -> Value {
    json!({"oracle_id":id,"name":name,"layout":"meld","type_line":"Creature","mana_cost":"{2}",
        "power":"2","toughness":"2","oracle_text":"Flying","all_parts":[
            {"component":"meld_part","name":"Synthetic Bravo"},
            {"component":"meld_part","name":"Synthetic Zulu"},
            {"component":"meld_result","name":result}]})
}

#[test]
fn req_ing_003_meld_partner_is_the_other_parts_card_def_id() {
    // The result sorts before, between and after the parts.
    for result in ["Synthetic Alpha", "Synthetic Mike", "Synthetic Zzz"] {
        let out = run(&[
            meld(A, "Synthetic Bravo", result),
            meld(B, "Synthetic Zulu", result),
            meld(RESULT, result, result),
        ]);
        let partner = |id: &str| out[id].meld_partner.as_deref();
        assert_eq!(partner(A), Some(B), "{result}");
        assert_eq!(partner(B), Some(A), "{result}");
        assert_eq!(partner(RESULT), None, "{result}: the result is not a half");
        for d in out.values() {
            assert_eq!(d.support_status, SupportStatus::AutoParsed, "{result}");
        }
    }
}

#[test]
fn req_ing_003_an_unresolved_meld_partner_is_a_known_gap() {
    let part = meld(A, "Synthetic Bravo", "Synthetic Mike");
    // A card with the partner's name but another layout is not the partner.
    let mut unrelated = meld(OTHER, "Synthetic Zulu", "Synthetic Mike");
    unrelated["layout"] = json!("normal");
    let twins = [
        part.clone(),
        meld(B, "Synthetic Zulu", "Synthetic Mike"),
        meld(OTHER, "Synthetic Zulu", "Synthetic Mike"),
    ];
    for cards in [&[part.clone()][..], &[part, unrelated], &twins] {
        let d = &run(cards)[A];
        assert_eq!(d.meld_partner, None);
        assert_eq!(d.support_status, SupportStatus::Partial);
        let gaps = d.known_gaps.as_ref().unwrap();
        assert!(gaps[0].contains("Synthetic Zulu"), "{gaps:?}");
    }
}
