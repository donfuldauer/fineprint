// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The cards of a melded permanent that leaves (REQ-OBJ-002, REQ-EVENT-002, CR 731.3a, 603.6c), a
//! companion that was not cast (REQ-ZONE-001, CR 702.139a), the links of a source that has left
//! (REQ-CORE-003, CR 607.2a) and a source exiled by its own effect (REQ-DSL-002, CR 610.3).
#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_dsl::mana::ManaCostDSL;
use live::hand::support::def;
use live::*;

const ONE: &str = "test.pair_one";
const TWO: &str = "test.pair_two";
const JAIL: &str = "test.jail";
const BEAR: &str = "test.bear";

fn me() -> Value {
    json!({"ref": "SELF"})
}
fn bound(v: &str) -> Value {
    json!({"ref": "BOUND", "var": v})
}
fn mv(o: Value, to: &str) -> Value {
    json!({"op": "MOVE", "objects": o, "toZone": to})
}
fn follow(b: &str, body: Vec<Value>) -> Value {
    json!({"op": "FOLLOW_MOVE", "bind": b, "body": body})
}
fn until(o: Value) -> Value {
    json!({"op": "EXILE_UNTIL", "objects": o, "duration": {"kind": "WHILE_SOURCE_ON_BATTLEFIELD"}})
}
fn kill(kind: &str) -> Value {
    json!([{"op": "DESTROY", "objects": of_type(kind)}])
}
fn pair(one_own: Value, two_own: Value) -> Vec<CardDefinitionDSL> {
    [
        (
            include_str!("../../../tests/fixtures/cards/layouts/pair_one.json"),
            one_own,
        ),
        (
            include_str!("../../../tests/fixtures/cards/layouts/pair_two.json"),
            two_own,
        ),
    ]
    .into_iter()
    .map(|(s, own)| {
        let mut d = def(s);
        d.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        for f in &mut d.faces {
            f.abilities.clear();
        }
        d.faces[0].abilities = serde_json::from_value(own).unwrap();
        d.seal().unwrap()
    })
    .collect()
}
fn table(more: Vec<Value>, mut cards: Vec<CardDefinitionDSL>) -> Table {
    let fuse = follow(
        "$m",
        vec![
            mv(of_type("Creature"), "EXILE"),
            json!({"op": "MELD", "objects": bound("$m")}),
        ],
    );
    let mut b = vec![
        button("fuse", json!([fuse])),
        button("kill", kill("Creature")),
        button("open", kill("Enchantment")),
    ];
    b.extend(more);
    cards.push(card(
        JAIL,
        "Enchantment",
        &[],
        "{0}",
        json!([triggered(
            "jail",
            on_event("ENTERS", me()),
            json!([until(of_type("Creature"))])
        )]),
    ));
    let mut t = staged_with(2, b, cards);
    if t.count("hands", ONE) > 0 {
        t.act(ONE, None);
        t.act(TWO, None);
    }
    t
}
fn at(t: &Table, zone: &str) -> (usize, usize) {
    (t.count(zone, ONE), t.count(zone, TWO))
}

fn jailed(melded: bool) {
    let mut t = table(vec![], pair(json!([]), json!([])));
    if melded {
        press(&mut t, "fuse", &[]);
        assert_eq!(at(&t, "battlefield"), (1, 0), "melded");
    }
    t.act(JAIL, None);
    assert_eq!(at(&t, "exile"), (1, 1), "both cards exiled");
    press(&mut t, "open", &[]);
    assert_eq!(
        (at(&t, "battlefield"), at(&t, "exile")),
        ((1, 1), (0, 0)),
        "both return"
    );
}
#[test]
fn two_exiled_permanents_return() {
    jailed(false)
}
#[test]
fn both_cards_of_an_exiled_melded_permanent_return() {
    jailed(true)
}

fn blink(melded: bool) {
    let b = button(
        "blink",
        json!([follow(
            "$x",
            vec![
                mv(of_type("Creature"), "EXILE"),
                mv(bound("$x"), "BATTLEFIELD")
            ]
        )]),
    );
    let mut t = table(vec![b], pair(json!([]), json!([])));
    if melded {
        press(&mut t, "fuse", &[]);
    }
    press(&mut t, "blink", &[]);
    assert_eq!(
        (at(&t, "battlefield"), at(&t, "exile")),
        ((1, 1), (0, 0)),
        "both return"
    );
}
#[test]
fn two_permanents_are_exiled_and_returned() {
    blink(false)
}
#[test]
fn both_cards_of_a_melded_permanent_are_exiled_and_returned() {
    blink(true)
}

/// Life gained as the creatures are destroyed.
fn buried(melded: bool) -> i64 {
    let creature = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}});
    let w = triggered(
        "grave",
        on_event("PUT_INTO_GRAVEYARD", creature),
        json!([gain(1)]),
    );
    let mut t = table(vec![w], pair(json!([]), json!([])));
    if melded {
        press(&mut t, "fuse", &[]);
    }
    let before = t.life(1);
    press(&mut t, "kill", &[]);
    assert_eq!(at(&t, "graveyards"), (1, 1));
    t.life(1) - before
}
#[test]
fn each_creature_is_put_into_the_graveyard() {
    assert_eq!(buried(false), 2)
}
/// It leaves the battlefield, and dies, only once.
#[test]
fn a_melded_creature_dies_once() {
    let creature = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}});
    let w = ["DIES", "LEAVES_BATTLEFIELD"]
        .map(|k| triggered(k, on_event(k, creature.clone()), json!([gain(1)])));
    let mut t = table(w.to_vec(), pair(json!([]), json!([])));
    press(&mut t, "fuse", &[]);
    let before = t.life(1);
    press(&mut t, "kill", &[]);
    assert_eq!(t.life(1) - before, 2);
}
#[test]
fn each_card_of_a_melded_creature_is_put_into_the_graveyard() {
    assert_eq!(buried(true), 2)
}

fn own_trigger(melded: bool) -> i64 {
    let own = |n| {
        json!([{"kind": "TRIGGERED", "abilityId": "own", "functionsIn": ["GRAVEYARD"],
        "trigger": on_event("PUT_INTO_GRAVEYARD", me()), "effect": [gain(n)]}])
    };
    let mut t = table(vec![], pair(own(1), own(10)));
    if melded {
        press(&mut t, "fuse", &[]);
    }
    let before = t.life(1);
    press(&mut t, "kill", &[]);
    t.life(1) - before
}
#[test]
fn two_creatures_have_their_own_graveyard_triggers() {
    assert_eq!(own_trigger(false), 11)
}
#[test]
fn both_cards_of_a_melded_creature_have_their_own_graveyard_triggers() {
    assert_eq!(own_trigger(true), 11)
}

fn companion_offered(t: &Table) -> bool {
    match t.request().payload {
        ChoicePayload::PriorityAction { actions, .. } => actions
            .iter()
            .any(|a| matches!(a, R::SpecialAction { kind, .. } if kind == "COMPANION")),
        _ => panic!("no priority"),
    }
}
#[test]
fn a_companion_that_was_not_chosen_stays_the_companion() {
    not_cast(false, true)
}
#[test]
fn a_companion_that_was_not_cast_stays_the_companion() {
    not_cast(true, true)
}
#[test]
fn a_sideboard_card_that_was_not_cast_is_still_available() {
    not_cast(true, false)
}
fn not_cast(pick: bool, companion: bool) {
    const PAL: &str = "test.pal";
    let pal = card(
        PAL,
        "Creature",
        &[],
        "{2}",
        json!([
        {"kind": "KEYWORD", "abilityId": "pal", "keyword": "COMPANION",
         "params": {"condition": "test.condition.even_mana_values"}},
        {"kind": "STATIC", "abilityId": "extra", "functionsIn": ["STACK"], "effects": [
            {"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE", "keyword": "EXTRA", "optional": false,
             "objects": me(), "cost": [{"cost": "PAY_MANA", "mana": "{1}"}]}]}]),
    );
    let ramp = native("native.mana.add", json!({"mana": "{C}{C}{C}{C}"}));
    let cards = vec![
        console(vec![
            button("ramp", json!([ramp])),
            button("wish", json!([native("native.outside.cast", json!({}))])),
        ]),
        pal,
    ];
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut c = cfg();
    c.format.banlist_ref = None;
    c.format.deck.min_main = 1;
    c.format.deck.max_copies = 100;
    c.format.deck.max_main = Some(100);
    c.format.deck.max_sideboard = 10;
    c.format.starting_hand_size = 3;
    c.starting_player = Some(P1);
    let mut d = deck(&[(CONSOLE, 14)]);
    d.sideboard = deck(&[(PAL, 1)]).main;
    c.decks = vec![d, deck(&[(CONSOLE, 14)])];
    let session = start(&mut engine, c, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    let ChoicePayload::PregameAction { eligible } = t.request().payload else {
        panic!("{:?}", t.request())
    };
    t.answer(R::SubmitPregame {
        objects: if companion { eligible } else { vec![] },
    });
    t.advance_to(1, "MAIN");
    t.act(CONSOLE, None);
    press(&mut t, "ramp", &[]);
    assert_eq!(companion_offered(&t), companion, "setup: offered before");
    open_action(&mut t, "wish");
    let mut picked = false;
    for _ in 0..30 {
        let q = t.request();
        match &q.payload {
            ChoicePayload::PriorityAction { .. } if t.stack_len() == 0 => break,
            ChoicePayload::PayManaAndCosts { .. } => t.answer(R::CancelAndRollback),
            ChoicePayload::ChooseOptionOrValue {
                allowed: fineprint_core::choice::AllowedValues::Texts(x),
                ..
            } => {
                let v = if pick && !picked { x.last() } else { x.first() }
                    .unwrap()
                    .clone();
                picked = true;
                t.answer(R::SubmitChoiceValue {
                    value: fineprint_core::choice::ChoiceValue::Text(v),
                });
            }
            _ => t.answer(q.default_on_timeout.clone()),
        }
    }
    assert_eq!(
        (t.count("battlefield", PAL), t.count("exile", PAL)),
        (0, 0),
        "not cast"
    );
    if companion {
        assert!(companion_offered(&t), "the companion action is gone");
    }
    open_action(&mut t, "wish");
    for _ in 0..5 {
        if let ChoicePayload::ChooseOptionOrValue {
            allowed: fineprint_core::choice::AllowedValues::Texts(x),
            ..
        } = t.request().payload
        {
            assert!(x.iter().any(|x| x.contains(PAL)), "{x:?}");
            return;
        }
        t.step();
    }
    panic!("the card is no longer outside the game");
}

fn linked(second: bool) {
    const BOX: &str = "test.box";
    let top = json!({"zones": ["LIBRARY"], "count": lit(1),
        "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}, "pred": "OWNED_BY", "player": you()});
    let store = |k: &str| {
        follow(
            "$x",
            vec![
                mv(top.clone(), "EXILE"),
                json!({"op": "REMEMBER", "key": k, "into": "LINKED", "objects": bound("$x")}),
            ],
        )
    };
    let mut go = vec![];
    if second {
        go.push(store("b"));
    }
    go.push(mv(json!({"ref": "LINKED", "linkId": "a"}), "HAND"));
    let b = card(
        BOX,
        "Artifact",
        &[],
        "{0}",
        json!([
        triggered("in", on_event("ENTERS", me()), json!([store("a")])),
        {"kind": "ACTIVATED", "abilityId": "crack", "effect": go,
         "cost": [{"cost": "SACRIFICE", "selector": me(), "count": lit(1)}]}]),
    );
    let mut t = staged_with(2, vec![], vec![b]);
    t.act(BOX, None);
    let v = t.view();
    let exiled = v["zones"]["exile"].as_array().unwrap().len();
    assert_eq!(exiled, 1, "setup");
    let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().len();
    press(&mut t, "crack", &[]);
    let v = t.view();
    assert_eq!(
        (
            v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().len(),
            v["zones"]["exile"].as_array().unwrap().len()
        ),
        (hand + 1, usize::from(second))
    );
}
#[test]
fn a_link_is_read_after_the_source_left() {
    linked(false)
}
#[test]
fn a_new_link_of_a_departed_source_keeps_the_earlier_one() {
    linked(true)
}

fn own_exile(own: bool) {
    const HOLE: &str = "test.hole";
    let hole = card(
        HOLE,
        if own { "Creature" } else { "Artifact" },
        &[],
        "{0}",
        json!([button("swallow", json!([until(of_type("Creature"))]))]),
    );
    let bear = card(BEAR, "Creature", &[], "{0}", json!([]));
    let mut t = staged_with(2, vec![button("open", kill("Artifact"))], vec![hole, bear]);
    t.act(BEAR, None);
    t.act(HOLE, None);
    press(&mut t, "swallow", &[]);
    if !own {
        assert_eq!(t.count("exile", BEAR), 1, "setup");
        press(&mut t, "open", &[]);
    }
    assert_eq!(
        (t.count("battlefield", BEAR), t.count("exile", BEAR)),
        (1, 0),
        "bear is back"
    );
    if own {
        assert_eq!(t.count("battlefield", HOLE), 1);
    }
}
#[test]
fn the_return_waits_for_the_source_to_leave() {
    own_exile(false)
}
#[test]
fn a_source_exiled_by_its_own_effect_returns_everything() {
    own_exile(true)
}
