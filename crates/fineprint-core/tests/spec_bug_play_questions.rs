// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The questions that play asks a person: which mana a source makes, which targets a copy can
//! take, which values of X a price by mana value leaves, and what a question as a card enters is
//! about (REQ-CAST-001, REQ-CAST-003, REQ-API-001; CR 103.5, 115.5, 601.2b, 608.2d, 614.12a,
//! 701.62a, 707.10c).

#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::{
    AllowedValues, ChoicePayload as P, ChoiceResponse as R, ChoiceTarget, ChoiceValue,
    PendingChoiceRequest,
};
use fineprint_core::keywords::expand_action;
use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn spell(id: &str, kind: &str, cost: &str, abilities: Vec<Value>) -> CardDefinitionDSL {
    let mut c = card(id, &[kind], None, abilities);
    c.faces[0].mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    c.seal().unwrap()
}
fn does(effect: Value) -> Value {
    json!({"kind":"SPELL","abilityId":"s","effect":effect})
}
fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":you(),"amount":amount})
}
fn five() -> Value {
    does(json!([gain(json!({"LITERAL":5}))]))
}

/// The priority action of P1 that casts the card `id` from the hand in `mode`.
fn cast_action(g: &Game, id: &str, mode: &str) -> Option<R> {
    let v = g.view();
    let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
    let object = hand.iter().find(|o| o["cardDefId"] == id)?["objectId"].clone();
    let P::PriorityAction { actions, .. } = pending(&g.e, g.s)?.payload else {
        return None;
    };
    actions.into_iter().find(|a| {
        matches!(a, R::InitiateCast { object: o, cast_mode, .. }
            if json!(format!("OBJ_{}", o.get())) == object && cast_mode == mode)
    })
}
fn send(g: &mut Game, req: &PendingChoiceRequest, answer: R) {
    respond(&mut g.e, g.s, req.chooser, req.request_id, answer).unwrap();
}
fn begin(g: &mut Game, id: &str, mode: &str) {
    let action = cast_action(g, id, mode).expect("offered");
    let req = pending(&g.e, g.s).unwrap();
    send(g, &req, action);
}
/// Answers requests until `stop` is true of one, which is returned unanswered.
fn until(
    g: &mut Game,
    mut answer: impl FnMut(&PendingChoiceRequest) -> Option<R>,
    stop: impl Fn(&PendingChoiceRequest) -> bool,
) -> PendingChoiceRequest {
    for _ in 0..100 {
        let req = pending(&g.e, g.s).unwrap();
        if stop(&req) {
            return req;
        }
        let a = answer(&req).unwrap_or_else(|| scripted_answer(&req));
        send(g, &req, a);
    }
    panic!("never asked");
}

/// CR 605.3a, 608.2d. A payment names the outputs of a mana ability as the ability does when it
/// is activated on its own.
#[test]
fn req_cast_001_output_of_a_payment_is_named() {
    let modes = ["W", "U"].map(|c| {
        json!({"id":c,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":format!("{{{c}}}")}}]})
    });
    let land = card(
        "test.gate",
        &["Land"],
        None,
        vec![
            json!({"kind":"ACTIVATED","abilityId":"tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],
            "activateOnlyIf":{"pred":"ENTERED_THIS_TURN"},
            "effect":[{"op":"CHOOSE_MODE","chooser":you(),"min":1,"max":1,"modes":modes}]}),
        ],
    );
    let note = spell("test.note", "Sorcery", "{U}", vec![five()]);
    let mut g = Game::new(vec![land, note]);
    g.act("the land", |a| matches!(a, R::PlayLand { .. }));
    begin(&mut g, "test.note", "NORMAL");
    let mut tapped = false;
    let req = until(
        &mut g,
        |q| match &q.payload {
            P::PayManaAndCosts { mana_abilities, .. } if !tapped => {
                tapped = true;
                Some(R::PayCosts {
                    auto_pay: false,
                    methods: vec![],
                    mana_abilities: mana_abilities.clone(),
                })
            }
            _ => None,
        },
        |q| {
            matches!(
                q.payload,
                P::ChooseModes { .. } | P::ChooseOptionOrValue { .. }
            )
        },
    );
    let P::ChooseModes { labels, .. } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    assert_eq!(labels, &["W", "U"]);
    let life = g.life();
    send(&mut g, &req, R::SelectModes { modes: vec![1] });
    g.idle();
    assert_eq!(g.life(), life + 5);
}

/// CR 115.5, 707.10c. A copy is another object than the spell copied, and can target it.
#[test]
fn req_cast_003_a_copy_can_target_the_original() {
    let bait = spell("test.bait", "Sorcery", "{0}", vec![five()]);
    let first = spell("test.first", "Sorcery", "{0}", vec![five()]);
    let storm = spell(
        "test.storm",
        "Instant",
        "{0}",
        vec![
            json!({"kind":"SPELL","abilityId":"s",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"],"op":"OR",
                    "conditions":[{"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
                        {"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}]}}],
                "effect":[{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}}]}),
            json!({"kind":"KEYWORD","abilityId":"kw","keyword":"STORM"}),
        ],
    );
    let mut g = Game::new(vec![first, bait, storm]);
    g.cast("test.first");
    begin(&mut g, "test.bait", "NORMAL");
    until(
        &mut g,
        |_| None,
        |q| q.chooser == P1 && matches!(q.payload, P::PriorityAction { .. }),
    );
    begin(&mut g, "test.storm", "NORMAL");
    let mut original = None;
    let req = until(
        &mut g,
        |q| match &q.payload {
            P::ChooseTargets { slots, .. } => {
                original = q.reason.source;
                Some(R::SelectTargets {
                    targets: vec![slots[0].legal[..1].to_vec()],
                })
            }
            _ => None,
        },
        |q| q.reason.cr == "CR 707.10c",
    );
    let P::ChooseTargets { slots, .. } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    let original = ChoiceTarget::Object(original.unwrap());
    assert!(slots[0].legal.contains(&original), "{slots:?}");
}

/// A spell that exiles a blue card with mana value X instead of its mana cost, and blue cards
/// with the mana values `held`.
fn priced(held: &[u32]) -> Game {
    let shoal = spell(
        "test.shoal",
        "Instant",
        "{X}{U}{U}",
        vec![
            json!({"kind":"STATIC","abilityId":"alt","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","cost":[
                    {"cost":"EXILE_FROM_ZONE","zone":"HAND","count":{"LITERAL":1},
                        "selector":{"zones":["HAND"],"op":"AND","conditions":[
                            {"pred":"HAS_COLOR","value":{"name":"blue"}},
                            {"pred":"MANA_VALUE","cmp":"EQ","value":"X"}]}}]}]}),
            does(json!([gain(json!("X"))])),
        ],
    );
    let mut hand = vec![shoal];
    for n in held {
        hand.push(spell(
            &format!("test.blue{n}"),
            "Sorcery",
            &format!("{{{}}}{{U}}", n - 1),
            vec![five()],
        ));
    }
    Game::new(hand)
}

/// CR 107.3a, 601.2b. The X of a price by mana value is one that a card in hand has.
#[test]
fn req_cast_001_x_of_a_card_price_is_payable() {
    assert!(cast_action(&priced(&[]), "test.shoal", "ALTERNATIVE").is_none());

    let mut g = priced(&[3]);
    begin(&mut g, "test.shoal", "ALTERNATIVE");
    let req = pending(&g.e, g.s).unwrap();
    let P::ChooseCostsAndX { x_range, .. } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    assert_eq!(*x_range, Some((3, 3)));

    let mut g = priced(&[2, 4]);
    let life = g.life();
    begin(&mut g, "test.shoal", "ALTERNATIVE");
    let req = pending(&g.e, g.s).unwrap();
    let P::ChooseOptionOrValue { allowed, .. } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    assert_eq!(allowed, &AllowedValues::Texts(vec!["2".into(), "4".into()]));
    let value = ChoiceValue::Text("4".into());
    send(&mut g, &req, R::SubmitChoiceValue { value });
    g.idle();
    assert_eq!(g.life(), life + 4);
}

/// CR 103.5. Every player is asked about exchanging the hand when some card in the match allows
/// it; a player without such a card has nothing to decide, and the question says so.
#[test]
fn req_turn_003_exchange_question_with_nothing_to_decide() {
    let powder = card(
        "test.powder",
        &["Artifact"],
        None,
        vec![
            json!({"kind":"STATIC","abilityId":"redraw","functionsIn":["HAND"],"effects":[
            {"type":"RULE","kind":"ZONE_RULE","action":"EXILE_HAND_TO_REDRAW","players":you()}]}),
        ],
    );
    let mut e = fineprint_core::api::RulesEngine::new();
    let mut defs = library();
    defs.push(powder);
    assert!(
        fineprint_core::api::IRulesEngine::register_card_definitions(&mut e, defs)
            .rejected
            .is_empty()
    );
    let mut c = cfg();
    c.starting_player = Some(P1);
    c.format.starting_hand_size = 1;
    c.format.deck.min_main = 1;
    c.format.deck.max_copies = 9;
    c.decks = vec![deck(&[("test.powder", 1)]), deck(&[(ID_LAND_GREEN, 8)])];
    let s = start(&mut e, c, 5);
    let mut g = Game { e, s };
    let mut seen = Vec::new();
    until(
        &mut g,
        |q| {
            if matches!(q.payload, P::ChooseOptionalTrigger { .. }) {
                seen.push((q.chooser, q.min, q.max));
                return Some(R::No);
            }
            None
        },
        |q| matches!(q.payload, P::PriorityAction { .. }),
    );
    seen.sort_unstable();
    let p2 = fineprint_base::ids::PlayerId::new(2);
    assert_eq!(seen, [(P1, 1, 1), (p2, 0, 0)]);
}

/// CR 614.12a. A choice as a card enters names the card, also when it enters from a library.
#[test]
fn req_api_001_entry_choice_from_a_library_names_its_card() {
    let envoy = card(
        "test.envoy",
        &["Creature"],
        Some((1, 1)),
        vec![
            json!({"kind":"REPLACEMENT","abilityId":"as","match":{"event":"ENTERS",
            "affected":{"ref":"SELF"}},"replaceWith":[{"op":"CHOOSE","store":"chosenType",
            "choice":{"chooser":you(),"kind":"CARD_TYPE",
                "candidates":{"ENUM":["Artifact","Land"]}}}]}),
        ],
    );
    let hand_creature = json!({"zones":["HAND"],"pred":"IS_CREATURE"});
    let top = json!({"zones":["LIBRARY"],"count":{"LITERAL":1},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"pred":"OWNED_BY","player":you()});
    let stow = spell(
        "test.stow",
        "Sorcery",
        "{0}",
        vec![does(json!([
            {"op":"MOVE","objects":hand_creature,"toZone":"LIBRARY","position":"TOP"}
        ]))],
    );
    let call = spell(
        "test.call",
        "Sorcery",
        "{0}",
        vec![does(
            json!([{"op":"MOVE","objects":top,"toZone":"BATTLEFIELD"}]),
        )],
    );
    let mut g = Game::new(vec![stow, call, envoy]);
    g.cast("test.stow");
    begin(&mut g, "test.call", "NORMAL");
    let req = until(
        &mut g,
        |_| None,
        |q| matches!(q.payload, P::ChooseOptionOrValue { .. }),
    );
    // The owner saw the card before it went to the library, so the question names it.
    assert!(req.reason.source.is_some(), "{req:?}");
    let v = g.view();
    assert!(v.to_string().contains("test.envoy"), "{v}");
}

/// CR 701.62a. Manifest dread asks for one of the two cards that were looked at.
#[test]
fn req_dsl_014_manifest_dread_asks_for_a_card() {
    let keyword: KeywordInstanceAST = serde_json::from_value(
        json!({"kind":"KEYWORD","keyword":"MANIFEST_DREAD","abilityId":"k"}),
    )
    .unwrap();
    let dread = expand_action(&keyword).unwrap();
    let mut effect = vec![
        json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},
        "toZone":"LIBRARY","position":"TOP"}),
    ];
    effect.extend(dread.iter().map(|i| json!(i)));
    let call = spell("test.dread", "Sorcery", "{0}", vec![does(json!(effect))]);
    let one = card("test.one", &["Creature"], Some((1, 1)), vec![]);
    let two = card("test.two", &["Creature"], Some((3, 3)), vec![]);
    let mut g = Game::new(vec![call, one, two]);
    begin(&mut g, "test.dread", "NORMAL");
    let req = until(
        &mut g,
        |_| None,
        |q| {
            matches!(
                q.payload,
                P::SelectObjectsFromZone { .. } | P::ChooseModes { .. }
            )
        },
    );
    let P::SelectObjectsFromZone { candidates } = &req.payload else {
        panic!("{:?}", req.payload)
    };
    assert_eq!(candidates.len(), 2);
    let picked = candidates[1];
    send(
        &mut g,
        &req,
        R::SubmitObjectSelection {
            objects: vec![picked],
        },
    );
    g.idle();
    assert_eq!(g.battlefield().len(), 1);
    let v = g.view();
    // The other card and the sorcery.
    assert_eq!(
        v["zones"]["graveyards"]["PLAYER_1"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{v}"
    );
}
