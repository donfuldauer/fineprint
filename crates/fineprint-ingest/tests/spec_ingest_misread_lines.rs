// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-006, REQ-ING-007: lines whose words were read as something else, from rules text to a
//! live match. A line that can't be expressed stays unread. All cards are synthetic.

#[path = "../../fineprint-core/tests/spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_base::hash::sha256;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    artifact::run_build,
    grammar::{Grammar, Readings},
    import::normalize::normalize_card,
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::json;
use std::{collections::BTreeMap, ffi::OsString};

const ID: &str = "00000000-0000-0000-0000-00000000000a";
const OTHER: &str = "00000000-0000-0000-0000-00000000000b";

/// The definition of a card with `text`, which `words` stand for if there are any.
fn define(id: &str, ty: &str, text: &str, words: Option<&str>) -> CardDefinitionDSL {
    let mut raw = json!({"oracle_id":id,"name":"Synthetic Prism","layout":"normal",
        "type_line":ty,"mana_cost":"{0}","oracle_text":text});
    if ty.contains("Creature") {
        raw["power"] = json!("1");
        raw["toughness"] = json!("1");
    }
    let config = TokenizerConfig::default();
    let mut grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    if let Some(words) = words {
        let lines = json!({"version":1,"lines":[{"sourceId":id,"face":0,"ability":0,
            "textHash":sha256(text.as_bytes()).to_hex(),"words":words}]});
        grammar.set_readings(Readings::from_json(lines.to_string().as_bytes()).unwrap());
    }
    let cards = [normalize_card(&raw).unwrap()];
    let mut out = build(&cards, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    out.definitions.remove(id).unwrap()
}

fn read(ty: &str, text: &str) -> CardDefinitionDSL {
    let d = define(ID, ty, text, None);
    assert_eq!(d.support_status, SupportStatus::AutoParsed, "{text}");
    d
}

fn is_read(ty: &str, text: &str) -> bool {
    define(ID, ty, text, None).support_status == SupportStatus::AutoParsed
}

#[test]
fn an_entry_bonus_for_another_kind_of_cast_is_not_one_for_any_cast() {
    let line =
        |test: &str| format!("Synthetic Prism enters with two +1/+1 counters on it if you {test}.");
    for test in ["cast it", "cast it from your hand"] {
        let mut g = Game::new(vec![read("Creature", &line(test))]);
        g.cast(ID);
        assert_eq!(g.power(ID), json!(3), "{test}");
    }
    for test in [
        "didn't cast it",
        "did not cast it",
        "didn't cast it from your hand",
        "cast it from your graveyard",
        "cast it from exile",
    ] {
        assert!(!is_read("Creature", &line(test)), "{test}");
    }
}

/// Casts the card, attacks with it if it can and accepts every offer. Returns the offers taken
/// in the first turn.
fn offers(g: &mut Game) -> usize {
    let (mut cast, mut taken) = (false, 0);
    for _ in 0..200 {
        let req = pending(&g.e, g.s).unwrap();
        let v = g.view();
        if cast && v["turnInfo"]["turnNumber"].as_u64().unwrap_or(1) > 1
            || cast && v["turnInfo"].to_string().contains("POSTCOMBAT")
        {
            return taken;
        }
        let mut a = scripted_answer(&req);
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P1 => {
                if let Some(c) = actions.iter().find(|a| matches!(a, R::InitiateCast { .. })) {
                    cast = true;
                    a = c.clone();
                }
            }
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                a = R::SubmitAttackers {
                    attacks: attackers.iter().map(|a| (a.0, a.1[0])).collect(),
                };
            }
            ChoicePayload::MulliganDecision { .. } => {}
            _ if cast && req.validate(&R::Yes).is_ok() => {
                taken += 1;
                a = R::Yes;
            }
            _ => {}
        }
        respond(&mut g.e, g.s, req.chooser, req.request_id, a).unwrap();
    }
    panic!("turn never ended");
}
/// One printed ability with two events has one decision in a turn.
#[test]
fn two_events_of_one_ability_share_its_decision() {
    let t = "Haste\nWhenever Synthetic Prism enters or attacks, you may gain 5 life. Do this only once each turn.";
    let mut g = Game::new(vec![read("Creature", t)]);
    assert_eq!(offers(&mut g), 1);

    let t = "Whenever you cast or copy a spell, you may gain 5 life. Do this only once each turn.";
    let copier = "When you cast this spell, copy it.\nYou lose 1 life.";
    let mut g = Game::new(vec![
        read("Artifact", t),
        define(OTHER, "Sorcery", copier, None),
    ]);
    g.cast(ID);
    assert_eq!(offers(&mut g), 1);
}

#[test]
fn a_granted_ability_with_two_events_has_one_decision() {
    let t = "Creatures you control have \"Whenever this creature attacks or blocks, you may gain 5 life. Do this only once each turn.\"";
    let text = serde_json::to_string(&read("Enchantment", t)).unwrap();
    let keys: std::collections::BTreeSet<_> = text
        .split('"')
        .filter(|word| word.starts_with("turn.accepted."))
        .collect();
    assert_eq!(keys.len(), 1, "{keys:?}");
}

#[test]
fn another_target_creature_after_a_player_is_not_the_source() {
    let t = "When Synthetic Prism enters, target opponent loses 1 life. Return another target creature you control to its owner's hand.";
    let mut g = Game::new(vec![read("Creature", t)]);
    g.act("cast", |a| matches!(a, R::InitiateCast { .. }));
    assert_eq!(g.battlefield().len(), 1, "the source is the only creature");

    // Another player is still one other than the first.
    let t = "Target player draws a card. Another target player loses 1 life.";
    let d = serde_json::to_value(read("Sorcery", t)).unwrap();
    assert_eq!(
        d["faces"][0]["abilities"][0]["targets"][1]["previous"],
        "DIFFERENT"
    );
}

#[test]
fn a_written_reading_binds_names_like_a_printed_line() {
    let words = "Create a 1/1 white Bird creature token named Orn.";
    let d = define(
        ID,
        "Sorcery",
        "Let there be something quite odd here.",
        Some(words),
    );
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    let mut g = Game::new(vec![d]);
    g.cast(ID);
    assert_eq!(
        g.battlefield()[0]["evaluatedCharacteristics"]["name"],
        "Orn"
    );

    let words =
        "Search your library for a card named Orn, reveal it, put it into your hand, then shuffle.";
    let d = define(
        ID,
        "Sorcery",
        "Let there be something quite odd here.",
        Some(words),
    );
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    let text = serde_json::to_string(&d).unwrap();
    assert!(
        text.contains("\"Orn\"") && !text.contains("~named"),
        "{text}"
    );
}

/// "It" is the object chosen before, never the source. Nothing is chosen here.
#[test]
fn it_is_not_the_source_after_another_object() {
    for t in [
        "When Synthetic Prism enters, untap up to one other creature you control. Put a +1/+1 counter on it.",
        "When Synthetic Prism enters, return up to one creature card from your graveyard to the battlefield. You gain life equal to its power.",
        "When Synthetic Prism enters, return the exiled card to the battlefield tapped. Put a +1/+1 counter on it.",
        "When Synthetic Prism enters, tap enchanted creature. Put a +1/+1 counter on it.",
        "When Synthetic Prism enters, untap equipped creature. Put a +1/+1 counter on it.",
    ] {
        let d = define(ID, "Creature", t, None);
        // An unread line is safe too.
        if d.support_status != SupportStatus::AutoParsed {
            continue;
        }
        let mut g = Game::new(vec![d]);
        let life = g.life();
        g.cast(ID);
        assert_eq!((g.power(ID), g.life()), (json!(1), life), "{t}");
    }
    let t = "When Synthetic Prism enters, you gain 1 life. Put a +1/+1 counter on it.";
    let mut g = Game::new(vec![read("Creature", t)]);
    g.cast(ID);
    assert_eq!(g.power(ID), json!(2));
}

#[test]
fn a_build_never_writes_over_its_readings() {
    for flag in ["--report", "--out"] {
        let dir = std::env::temp_dir().join(format!("fpdb-kept{flag}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("scryfall")).unwrap();
        let card = json!([{"oracle_id":ID,"name":"Synthetic Prism","set":"demo","layout":"normal",
            "type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":"",
            "legalities":{"modern":"legal"}}]);
        std::fs::write(dir.join("scryfall/oracle-cards.json"), card.to_string()).unwrap();
        let readings = dir.join("readings.json");
        let before = br#"{"version":1,"lines":[]}"#;
        std::fs::write(&readings, before).unwrap();
        let mut args: Vec<OsString> = vec!["--cache".into(), dir.clone().into()];
        args.extend(["--readings".into(), readings.clone().into()]);
        args.extend([flag.into(), readings.clone().into()]);
        if flag != "--out" {
            args.extend(["--out".into(), dir.join("db.fpdb").into()]);
        }
        let mut stderr = vec![];
        let code = run_build(&args, &mut vec![], &mut stderr);
        let kept = std::fs::read(&readings).unwrap() == before;
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            code == 2 && kept,
            "{flag}: {}",
            String::from_utf8_lossy(&stderr)
        );
    }
}
