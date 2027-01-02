// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-006, REQ-ING-007: the zone an ability works from, the object that "other" leaves out,
//! and the number that X or "that many" stands for, from rules text to a live match. All cards are
//! synthetic.

#[path = "../../fineprint-core/tests/spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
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
const C: &str = "00000000-0000-0000-0000-00000000000c";

fn define(id: &str, ty: &str, cost: &str, text: &str) -> CardDefinitionDSL {
    let mut raw = json!({"oracle_id":id,"name":"Synthetic Lantern","layout":"normal",
        "type_line":ty,"mana_cost":cost,"oracle_text":text});
    if ty.contains("Creature") {
        raw["power"] = json!("1");
        raw["toughness"] = json!("1");
    }
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let cards = [normalize_card(&raw).unwrap()];
    let mut out = build(&cards, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    let d = out.definitions.remove(id).unwrap();
    assert_eq!(d.support_status, SupportStatus::AutoParsed, "{text}");
    d
}

fn abilities(d: &CardDefinitionDSL) -> Value {
    serde_json::to_value(d).unwrap()["faces"][0]["abilities"].clone()
}

fn land(g: &mut Game) {
    g.act("land", |a| matches!(a, R::PlayLand { .. }));
}

/// Casts the card and accepts every offer. `respond_with` is cast once in response to the first
/// ability on the stack above it.
fn cast_through(g: &mut Game, id: &str, respond_with: Option<&str>) {
    let hand = |g: &Game, id: &str| {
        g.view()["zones"]["hands"]["PLAYER_1"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["cardDefId"] == id)
            .map(|o| o["objectId"].clone())
    };
    let is = |a: &R, object: &Value| matches!(a, R::InitiateCast { object: o, .. } if json!(format!("OBJ_{}", o.get())) == *object);
    let first = hand(g, id).unwrap();
    let (mut cast, mut answered) = (false, false);
    for _ in 0..200 {
        let req = pending(&g.e, g.s).unwrap();
        let stack = g.view()["zones"]["stack"].as_array().unwrap().len();
        let mut a = scripted_answer(&req);
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P1 => {
                let reply = respond_with
                    .and_then(|id| hand(g, id))
                    .and_then(|o| actions.iter().find(|a| is(a, &o)));
                if !cast {
                    a = actions.iter().find(|a| is(a, &first)).unwrap().clone();
                    cast = true;
                } else if let Some(reply) = reply.filter(|_| !answered && stack == 2) {
                    a = reply.clone();
                    answered = true;
                } else if stack == 0 {
                    assert_eq!(answered, respond_with.is_some());
                    return;
                }
            }
            ChoicePayload::MulliganDecision { .. } => {}
            ChoicePayload::PayManaAndCosts { mana_abilities, .. } if req.chooser == P1 => {
                a = R::PayCosts {
                    auto_pay: mana_abilities.is_empty(),
                    methods: vec![],
                    mana_abilities: mana_abilities.clone(),
                };
            }
            _ if cast && req.validate(&R::Yes).is_ok() => a = R::Yes,
            _ => {}
        }
        respond(&mut g.e, g.s, req.chooser, req.request_id, a).unwrap();
    }
    panic!("the stack never emptied");
}

/// CR 603.4: "other" leaves out the creature that entered, not the source.
#[test]
fn other_of_the_entering_kind_leaves_out_the_entrant() {
    let watcher = define(
        A,
        "Enchantment",
        "{0}",
        "Whenever a creature you control enters, if you control at least one other creature, you gain 5 life.",
    );
    let creatures = [B, C].map(|id| define(id, "Creature", "{0}", "Vigilance"));
    let mut g = Game::new([vec![watcher], creatures.to_vec()].concat());
    g.cast(A);
    let life = g.life();
    cast_through(&mut g, B, None);
    assert_eq!(g.life(), life, "the entrant is the only creature");
    cast_through(&mut g, C, None);
    assert_eq!(g.life(), life + 5);
}

/// CR 107.3i: one definition of X serves the whole ability, and nobody chooses it.
#[test]
fn a_stated_x_serves_the_later_sentence_and_both_halves() {
    let t = "When Synthetic Lantern enters, put X +1/+1 counters on target creature you control, where X is the number of creatures you control. If X is one or more, you gain 5 life.";
    let mut g = Game::new(vec![define(A, "Creature", "{0}", t)]);
    let life = g.life();
    cast_through(&mut g, A, None);
    assert_eq!((g.power(A), g.life()), (json!(2), life + 5));

    let t = "When Synthetic Lantern enters, target creature you control gets +X/+0 until end of turn and up to one target creature an opponent controls gets -X/-0 until end of turn, where X is the number of creatures you control.";
    let mut g = Game::new(vec![define(A, "Creature", "{0}", t)]);
    cast_through(&mut g, A, None);
    assert_eq!(g.power(A), json!(2));
}

/// CR 603.4, 608.2h: the symbols of a spell that has left the stack are still counted.
#[test]
fn symbols_of_a_countered_spell_are_counted() {
    let t = "Whenever you cast a noncreature spell with one or more red mana symbols in its mana cost, create that many 2/1 red Goblin creature tokens.";
    let cards = vec![
        define(A, "Creature", "{0}", t),
        define(B, "Land", "", "{T}: Add {R}."),
        define(C, "Sorcery", "{R}", "You gain 1 life."),
        define(
            "00000000-0000-0000-0000-00000000000d",
            "Instant",
            "{0}",
            "Counter target spell.",
        ),
    ];
    let mut g = Game::new(cards);
    g.cast(A);
    land(&mut g);
    let life = g.life();
    cast_through(&mut g, C, Some("00000000-0000-0000-0000-00000000000d"));
    assert_eq!(g.life(), life, "countered");
    assert_eq!(g.battlefield().len(), 3, "source, land and one token");
}

/// CR 603.4, 603.10a: the test is of the creature as it last was, not of a permanent.
#[test]
fn a_nontoken_creature_that_died_is_copied() {
    let t = "When Synthetic Lantern dies, if it isn't a token, create two tokens that are copies of it.";
    let cards = vec![
        define(A, "Creature", "{0}", t),
        define(B, "Sorcery", "{0}", "Destroy target creature."),
    ];
    let mut g = Game::new(cards);
    g.cast(A);
    cast_through(&mut g, B, None);
    assert_eq!(g.board_ids().len(), 2);
}

/// CR 113.6m: a trigger that exiles its own card from a graveyard works there.
#[test]
fn a_trigger_that_exiles_itself_from_a_graveyard_works_there() {
    let t = "You lose 1 life.\nWhenever you cast a creature spell, you may exile this card from your graveyard. If you do, you gain 5 life.";
    let cards = vec![
        define(A, "Sorcery", "{0}", t),
        define(B, "Creature", "{0}", "Vigilance"),
    ];
    let mut g = Game::new(cards);
    let life = g.life();
    g.cast(A);
    cast_through(&mut g, B, None);
    assert_eq!(g.life(), life - 1 + 5);
}

/// CR 113.6m: the card moves out of the graveyard, whatever moves with it.
#[test]
fn an_activation_that_returns_itself_and_more_is_made_from_a_graveyard() {
    let t =
        "{1}: Return this card and target artifact card from your graveyard to the battlefield.";
    let d = define(A, "Creature", "{0}", t);
    assert_eq!(abilities(&d)[0]["functionsIn"], json!(["GRAVEYARD"]));
}

/// CR 113.6m, 603.6e: an Aura sees what it enchants leave, then returns itself from the graveyard.
#[test]
fn an_aura_sees_its_land_leave_from_the_battlefield() {
    let t = "Enchant land\nWhen enchanted land is put into a graveyard, return this card from your graveyard to your hand.";
    let cards = vec![
        define(A, "Enchantment — Aura", "{0}", t),
        define(B, "Land", "", "{T}: Add {G}."),
        define(C, "Sorcery", "{0}", "Destroy target land."),
    ];
    let mut g = Game::new(cards);
    land(&mut g);
    g.cast(A);
    cast_through(&mut g, C, None);
    let hand = g.view()["zones"]["hands"]["PLAYER_1"].clone();
    assert!(
        hand.as_array().unwrap().iter().any(|o| o["cardDefId"] == A),
        "{hand}"
    );
}
