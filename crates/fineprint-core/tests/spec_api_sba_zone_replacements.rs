// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Zone-change replacement effects apply to the moves state-based actions make, as they do to the
//! same moves made by an effect (REQ-SBA-001, REQ-EVENT-001, REQ-API-001, REQ-CORE-001,
//! REQ-TEST-001; CR 614.1, 400.6, 704.3). Black-box: written from the brief of issue #408, with
//! synthetic cards in live matches.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_core::format::preset;
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{bytes, config_with, deck, respond, scripted_answer, start};
use hand::*;
use serde_json::{Value, json};

const BODY: &str = "test.body";
const PLAIN: &str = "test.plain";
const SOURCE: &str = "test.source";
const RUN: &str = "test.run";
const FILLER: &str = "test.filler";

// ---------------------------------------------------------------------------------------------
// Card pieces.

fn lit(n: i64) -> Value {
    json!({"LITERAL": n})
}
fn itself() -> Value {
    json!({"ref": "SELF"})
}
fn any_creature() -> Value {
    json!({"pred": "IS_CREATURE"})
}
fn another_creature() -> Value {
    json!({"op": "AND", "conditions": [{"pred": "IS_CREATURE"},
        {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}}]})
}
/// "If `affected` would be put into a graveyard, `with` instead."
fn replaces(id: &str, affected: Value, with: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id, "match": {"event": "ZONE_CHANGE",
        "affected": affected, "filters": {"to": "GRAVEYARD"}}, "replaceWith": [with]})
}
fn modify(zone: &str) -> Value {
    json!({"op": "MODIFY_EVENT", "set": {"to": zone}})
}
fn instead(instructions: Value) -> Value {
    json!({"op": "INSTEAD", "instructions": instructions})
}
fn move_self(zone: &str) -> Value {
    json!({"op": "MOVE", "objects": itself(), "toZone": zone})
}
fn draw_one() -> Value {
    json!({"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": lit(1)})
}
/// The two printed forms of "exile it instead" for the object itself.
fn exile_forms() -> [Value; 2] {
    [instead(json!([move_self("EXILE")])), modify("EXILE")]
}
fn keyword(name: &str) -> Value {
    json!({"kind": "KEYWORD", "abilityId": name.to_lowercase(), "keyword": name})
}
/// "Whenever `subject` does `event`, you gain `life` life."
fn gains(id: &str, event: &str, subject: Value, life: i64) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id,
        "trigger": {"mode": "EVENT", "event": {"kind": event, "subject": subject}},
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": lit(life)}]})
}
/// A free 2/2.
fn creature(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[], "{0}", abilities)
}
fn permanent(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, kind, &[], "{0}", abilities)
}
fn filler() -> CardDefinitionDSL {
    card(FILLER, "Creature", &[], "{9}", json!([]))
}

// ---------------------------------------------------------------------------------------------
// Ways to kill every creature.

fn creatures() -> Value {
    of_type("Creature")
}
fn hit(n: i64) -> Value {
    json!([{"op": "DEAL_DAMAGE", "source": itself(), "recipients": creatures(),
        "amount": lit(n)}])
}
fn shrink() -> Value {
    json!([{"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "7c", "affected": creatures(),
            "modification": {"op": "MODIFY_PT", "power": -2, "toughness": -2}}]}])
}
fn destroy() -> Value {
    json!([{"op": "DESTROY", "objects": creatures()}])
}
fn run(effect: Value, extra: &[Value]) -> CardDefinitionDSL {
    sorcery(RUN, Value::Null, effect, extra)
}
/// Lethal damage (CR 704.5g).
fn lethal() -> CardDefinitionDSL {
    run(hit(2), &[])
}
/// 1 damage to each 2/2 from a source with deathtouch (CR 704.5h).
fn deathtouch() -> CardDefinitionDSL {
    run(hit(1), &[keyword("DEATHTOUCH")])
}
/// Toughness 0 (CR 704.5f).
fn zero_toughness() -> CardDefinitionDSL {
    run(shrink(), &[])
}
/// The state-based deaths, by name.
fn deaths() -> [(&'static str, CardDefinitionDSL); 3] {
    [
        ("lethal damage", lethal()),
        ("deathtouch", deathtouch()),
        ("0 toughness", zero_toughness()),
    ]
}

// ---------------------------------------------------------------------------------------------
// Driving a match.

/// Player 1 has every card but `library` fillers in hand; both players have the same deck.
fn deal(cards: &[(CardDefinitionDSL, u32)], library: u32) -> Table {
    let mut all = cards.to_vec();
    if library == 0 {
        return Table::new(&all, 2, 0);
    }
    all.push((filler(), library));
    (1..400)
        .map(|seed| Table::seeded(&all, 2, library, seed))
        .find(|t| t.count("hands", FILLER) == 0)
        .expect("a deal with every card in hand")
}

/// Casts each of `cards` in order and resolves it.
fn cast_all(t: &mut Table, cards: &[&str]) {
    for c in cards {
        t.act(c, None);
    }
    t.asked.clear();
}

/// A table on which player 1 has cast `on_board` in that order.
fn board(cards: &[CardDefinitionDSL], on_board: &[&str]) -> Table {
    let cards: Vec<_> = cards
        .iter()
        .map(|c| {
            let n = on_board.iter().filter(|id| **id == c.card_def_id).count();
            (c.clone(), u32::try_from(n.max(1)).unwrap())
        })
        .collect();
    let mut t = deal(&cards, 0);
    cast_all(&mut t, on_board);
    t
}

/// Who was offered a replacement effect, in order (CR 616.1).
fn choosers(t: &Table) -> Vec<PlayerId> {
    t.asked
        .iter()
        .filter(|(_, cr, p)| {
            cr == "CR 616.1" || matches!(p, ChoicePayload::ChooseReplacementEffect { .. })
        })
        .map(|(p, ..)| *p)
        .collect()
}

/// Whether the match waits for player 1 with an empty stack.
fn idle(t: &Table) -> bool {
    let q = t.request();
    q.chooser == P1
        && matches!(q.payload, ChoicePayload::PriorityAction { .. })
        && t.view()["zones"]["stack"] == json!([])
}

/// Runs to the next choice between replacement effects, or until the stack is empty.
/// Whether there is such a choice.
fn next_choice(t: &mut Table) -> bool {
    for _ in 0..80 {
        if matches!(
            t.request().payload,
            ChoicePayload::ChooseReplacementEffect { .. }
        ) {
            return true;
        }
        if idle(t) {
            return false;
        }
        t.step();
    }
    panic!("no end: {:?}", t.request());
}

/// Casts [`RUN`] and answers the choices between replacement effects with `picks`, then with the
/// first effect. Returns who chose, and among how many effects.
fn run_with(t: &mut Table, picks: &[u32]) -> Vec<(PlayerId, usize)> {
    t.asked.clear();
    t.begin(RUN, None);
    let mut asked = vec![];
    while next_choice(t) {
        let q = t.request();
        let ChoicePayload::ChooseReplacementEffect { effects, .. } = &q.payload else {
            unreachable!()
        };
        let index = picks.get(asked.len()).copied().unwrap_or(0);
        asked.push((q.chooser, effects.len()));
        t.answer(R::SelectReplacement { index });
        assert!(asked.len() < 20, "endless replacement choices");
    }
    asked
}

/// How many `card`s are on the battlefield, in the graveyard and in exile.
fn zones(t: &Table, card: &str) -> [usize; 3] {
    ["battlefield", "graveyards", "exile"].map(|z| t.count(z, card))
}
const STAYS: [usize; 3] = [1, 0, 0];
const DIED: [usize; 3] = [0, 1, 0];
const EXILED: [usize; 3] = [0, 0, 1];

// ---------------------------------------------------------------------------------------------
// 1 and 8. One creature.

/// REQ-SBA-001, REQ-EVENT-001; CR 614.1, 400.6, 614.6, 704.5f, 704.5g, 704.5h: "exile it instead"
/// applies to every state-based death, in both printed forms, and as it does to an effect. One
/// mandatory effect needs no choice.
#[test]
fn req_sba_001_self_exile_replaces_each_state_based_death() {
    for form in exile_forms() {
        for (what, kill) in deaths() {
            let body = creature(BODY, json!([replaces("r", itself(), form.clone())]));
            let mut t = board(&[body, kill], &[BODY]);
            t.act(RUN, None);
            assert_eq!(zones(&t, BODY), EXILED, "{what}: {form}");
            assert_eq!(choosers(&t), [], "{what}: {form}");
        }
    }
}

/// REQ-EVENT-001, REQ-CORE-001; CR 614.1, 701.8a. Control: the same replacement of a destruction
/// by an effect.
#[test]
fn req_event_001_self_exile_replaces_an_effects_destruction() {
    for form in exile_forms() {
        let body = creature(BODY, json!([replaces("r", itself(), form.clone())]));
        let mut t = board(&[body, run(destroy(), &[])], &[BODY]);
        t.act(RUN, None);
        assert_eq!(zones(&t, BODY), EXILED, "{form}");
        assert_eq!(choosers(&t), [], "{form}");
    }
}

/// REQ-EVENT-001, REQ-CORE-001; CR 700.4, 704.5f, 704.5g, 704.5h. Control: without a replacement
/// the creature dies, and nobody is asked anything about replacements.
#[test]
fn req_event_001_without_a_replacement_the_creature_dies() {
    let mut kills = deaths().to_vec();
    kills.push(("destroy", run(destroy(), &[])));
    for (what, kill) in kills {
        let mut t = board(&[creature(BODY, json!([])), kill], &[BODY]);
        t.act(RUN, None);
        assert_eq!(zones(&t, BODY), DIED, "{what}");
        assert_eq!(choosers(&t), [], "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// 2. The other state-based moves.

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5j, 614.1: a permanent the legend rule puts into the
/// graveyard is exiled instead, also when it takes several at once.
#[test]
fn req_sba_001_legend_rule_moves_are_replaced() {
    for form in exile_forms() {
        for copies in [2, 3] {
            for redirected in [false, true] {
                let abilities = if redirected {
                    json!([replaces("r", itself(), form.clone())])
                } else {
                    json!([])
                };
                let mut legend = creature(BODY, abilities);
                legend.faces[0].supertypes = vec!["Legendary".into()];
                let legend = legend.seal().unwrap();
                let all = json!([{"op": "MOVE", "toZone": "BATTLEFIELD", "objects":
                    {"zones": ["HAND"], "op": "AND", "conditions": [
                        {"pred": "HAS_SUPERTYPE", "value": {"name": "Legendary"}},
                        {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}]}}]);
                let mut t = deal(&[(legend, copies), (run(all, &[]), 1)], 0);
                t.act(RUN, None);
                let lost = copies as usize - 1;
                let expected = if redirected {
                    [1, 0, lost]
                } else {
                    [1, lost, 0]
                };
                assert_eq!(zones(&t, BODY), expected, "{copies} copies, {form}");
                assert_eq!(choosers(&t), []);
            }
        }
    }
}

/// `make` builds a noncreature permanent with the given abilities, played on `first`; `effect`
/// then makes a state-based action put it into the graveyard.
fn assert_redirected(
    make: &dyn Fn(Vec<Value>) -> CardDefinitionDSL,
    first: &[&str],
    effect: &Value,
) {
    let run_one = |abilities: Vec<Value>| {
        let cards = [
            make(abilities),
            creature(PLAIN, json!([])),
            run(effect.clone(), &[]),
        ];
        let mut played = first.to_vec();
        played.push(BODY);
        let mut t = board(&cards, &played);
        t.act(RUN, None);
        zones(&t, BODY)
    };
    assert_eq!(run_one(vec![]), DIED, "control");
    for form in exile_forms() {
        assert_eq!(
            run_one(vec![replaces("r", itself(), form.clone())]),
            EXILED,
            "{form}"
        );
    }
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5m, 614.1: an Aura attached to nothing.
#[test]
fn req_sba_001_unattached_aura_move_is_replaced() {
    let aura = |mut abilities: Vec<Value>| {
        abilities.push(
            json!({"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
            "params": {"what": "CREATURE"}}),
        );
        card(BODY, "Enchantment", &["Aura"], "{0}", json!(abilities))
    };
    assert_redirected(&aura, &[PLAIN], &destroy());
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5i, 614.1: loyalty 0.
#[test]
fn req_sba_001_zero_loyalty_move_is_replaced() {
    let luminary = |abilities: Vec<Value>| {
        let mut c = permanent(BODY, "Luminary", json!(abilities));
        c.faces[0].loyalty = Some(2);
        c.seal().unwrap()
    };
    let burn = json!([{"op": "DEAL_DAMAGE", "source": itself(),
        "recipients": of_type("Luminary"), "amount": lit(2)}]);
    assert_redirected(&luminary, &[], &burn);
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5s, 701.21a, 614.1: a completed Saga is sacrificed.
#[test]
fn req_sba_001_completed_saga_move_is_replaced() {
    let run_one = |mut abilities: Vec<Value>| {
        abilities.push(
            json!({"kind": "TRIGGERED", "abilityId": "c1", "trigger": {"mode": "EVENT",
            "event": {"kind": "COUNTERS_PUT", "subject": itself(), "filters": {"chapter": 1}}},
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": lit(1)}]}),
        );
        let saga = card(BODY, "Enchantment", &["Saga"], "{0}", json!(abilities));
        let t = board(&[saga], &[BODY]);
        assert_eq!(t.life(1), 21, "the chapter resolved");
        zones(&t, BODY)
    };
    assert_eq!(run_one(vec![]), DIED, "control");
    for form in exile_forms() {
        let r = replaces("r", itself(), form.clone());
        assert_eq!(run_one(vec![r]), EXILED, "{form}");
    }
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5k, 614.1: the older of two world permanents.
#[test]
fn req_sba_001_world_rule_move_is_replaced() {
    let world = |id: &str, abilities: Value| {
        let mut c = permanent(id, "Enchantment", abilities);
        c.faces[0].supertypes = vec!["World".into()];
        c.seal().unwrap()
    };
    let mut cases = vec![(json!([]), DIED)];
    cases.extend(exile_forms().map(|f| (json!([replaces("r", itself(), f)]), EXILED)));
    for (abilities, expected) in cases {
        let cards = [world(BODY, abilities), world(PLAIN, json!([]))];
        let t = board(&cards, &[BODY, PLAIN]);
        assert_eq!(zones(&t, BODY), expected);
        assert_eq!(zones(&t, PLAIN), STAYS);
    }
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5v, 614.1: a battle with defense 0.
#[test]
fn req_sba_001_zero_defense_move_is_replaced() {
    let battle = |abilities: Vec<Value>| {
        let mut c = permanent(BODY, "Battle", json!(abilities));
        c.faces[0].defense = Some(2);
        c.seal().unwrap()
    };
    let burn = json!([{"op": "DEAL_DAMAGE", "source": itself(),
        "recipients": of_type("Battle"), "amount": lit(2)}]);
    assert_redirected(&battle, &[], &burn);
}

// ---------------------------------------------------------------------------------------------
// 3. Replacement effects of other permanents.

/// REQ-EVENT-001, REQ-SBA-001, REQ-TEST-001; CR 614.4, 604.2: the source of the effect
/// dies in the same event. Its effect still applies to the others, and to the source itself only
/// if its text covers it, whichever entered first.
#[test]
fn req_event_001_a_dying_source_still_redirects_the_others() {
    for (what, kill) in deaths() {
        for (affected, source) in [(any_creature(), EXILED), (another_creature(), DIED)] {
            for order in [[SOURCE, PLAIN], [PLAIN, SOURCE]] {
                let cards = [
                    creature(
                        SOURCE,
                        json!([replaces("r", affected.clone(), modify("EXILE"))]),
                    ),
                    creature(PLAIN, json!([])),
                    kill.clone(),
                ];
                let mut t = board(&cards, &order);
                t.act(RUN, None);
                assert_eq!(zones(&t, PLAIN), EXILED, "{what}, {affected}, {order:?}");
                assert_eq!(zones(&t, SOURCE), source, "{what}, {affected}, {order:?}");
                assert_eq!(choosers(&t), []);
            }
        }
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 614.1: a source that stays on the battlefield redirects every
/// creature that dies.
#[test]
fn req_event_001_a_surviving_source_redirects_every_death() {
    for (what, kill) in deaths() {
        let redirect = json!([replaces("r", any_creature(), modify("EXILE"))]);
        let cards = [
            permanent(SOURCE, "Artifact", redirect),
            creature(PLAIN, json!([])),
            kill,
        ];
        let mut t = board(&cards, &[PLAIN, SOURCE, PLAIN]);
        t.act(RUN, None);
        assert_eq!(zones(&t, PLAIN), [0, 0, 2], "{what}");
        assert_eq!(zones(&t, SOURCE), STAYS, "{what}");
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 614.4, 604.2: two sources that each cover the other and not
/// themselves are both exiled, as is a third creature that both cover.
#[test]
fn req_event_001_two_dying_sources_redirect_each_other() {
    for (what, kill) in deaths() {
        let cards = [
            creature(
                SOURCE,
                json!([replaces("r", another_creature(), modify("EXILE"))]),
            ),
            creature(PLAIN, json!([])),
            kill,
        ];
        let mut t = board(&cards, &[SOURCE, PLAIN, SOURCE]);
        run_with(&mut t, &[]);
        assert_eq!(zones(&t, SOURCE), [0, 0, 2], "{what}");
        assert_eq!(zones(&t, PLAIN), EXILED, "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// 4. One simultaneous event.

/// Triggers whose life totals tell them apart: another creature leaves (1) or dies (10), this
/// one leaves (100) or dies (1000).
fn witness() -> Vec<Value> {
    vec![
        gains("other_leaves", "LEAVES_BATTLEFIELD", another_creature(), 1),
        gains("other_dies", "DIES", another_creature(), 10),
        gains("self_leaves", "LEAVES_BATTLEFIELD", itself(), 100),
        gains("self_dies", "DIES", itself(), 1000),
    ]
}

/// REQ-SBA-001, REQ-TEST-001; CR 704.3, 603.6c, 603.10a, 700.4: of two creatures that leave
/// together, each sees the other leave. The exiled one did not die and still sees the other die.
#[test]
fn req_sba_001_deaths_and_exiles_are_one_event() {
    for (what, kill) in deaths() {
        for form in exile_forms() {
            for order in [[BODY, PLAIN], [PLAIN, BODY]] {
                let mut abilities = witness();
                abilities.push(replaces("r", itself(), form.clone()));
                let cards = [
                    creature(BODY, json!(abilities)),
                    creature(PLAIN, json!(witness())),
                    kill.clone(),
                ];
                let mut t = board(&cards, &order);
                t.act(RUN, None);
                let case = format!("{what}, {form}, {order:?}");
                assert_eq!(zones(&t, BODY), EXILED, "{case}");
                assert_eq!(zones(&t, PLAIN), DIED, "{case}");
                // BODY: 1 + 10 + 100. PLAIN: 1 + 100 + 1000.
                assert_eq!(t.life(1), 20 + 111 + 1101, "{case}");
            }
        }
    }
}

/// REQ-SBA-001; CR 704.3, 603.10a. Control: two creatures that die together see each other die.
#[test]
fn req_sba_001_deaths_without_a_redirect_are_one_event() {
    for (what, kill) in deaths() {
        let mut t = board(&[creature(PLAIN, json!(witness())), kill], &[PLAIN, PLAIN]);
        t.act(RUN, None);
        assert_eq!(zones(&t, PLAIN), [0, 2, 0], "{what}");
        assert_eq!(t.life(1), 20 + 2 * 1111, "{what}");
    }
}

/// REQ-SBA-001, REQ-TEST-001; CR 704.3, 614.4, 603.10a: a board wipe with the redirecting
/// creature in it exiles all, and each creature sees every other leave and none die.
#[test]
fn req_sba_001_wipe_with_a_dying_redirect_keeps_the_look_back() {
    for (what, kill) in deaths() {
        for order in [
            [SOURCE, PLAIN, PLAIN],
            [PLAIN, SOURCE, PLAIN],
            [PLAIN, PLAIN, SOURCE],
        ] {
            let mut abilities = witness();
            abilities.push(replaces("r", any_creature(), modify("EXILE")));
            let cards = [
                creature(SOURCE, json!(abilities)),
                creature(PLAIN, json!(witness())),
                kill.clone(),
            ];
            let mut t = board(&cards, &order);
            t.act(RUN, None);
            assert_eq!(zones(&t, SOURCE), EXILED, "{what}, {order:?}");
            assert_eq!(zones(&t, PLAIN), [0, 0, 2], "{what}, {order:?}");
            assert_eq!(t.life(1), 20 + 3 * 102, "{what}, {order:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Choices between replacement effects.

/// Two effects for one death: into exile, or into the owner's hand.
fn torn(id: &str, subtypes: &[&str]) -> CardDefinitionDSL {
    let abilities = json!([
        replaces("exile", itself(), modify("EXILE")),
        replaces("hand", itself(), modify("HAND"))
    ]);
    card(id, "Creature", subtypes, "{0}", abilities)
}

/// Where the one card `id` went: `"exile"` or `"hands"`.
fn went(t: &Table, id: &str) -> &'static str {
    let found: Vec<_> = ["battlefield", "graveyards", "exile", "hands"]
        .into_iter()
        .filter(|z| t.count(z, id) > 0)
        .collect();
    assert_eq!(found.len(), 1, "{id}: {found:?}");
    found[0]
}

/// REQ-EVENT-001, REQ-SBA-001; CR 616.1, 616.1e, 616.1f, 614.5: the controller chooses between
/// two effects, each answer has its own result, and the other effect no longer applies.
#[test]
fn req_event_001_two_replacements_of_one_death_are_a_choice() {
    let mut kills = deaths().to_vec();
    kills.push(("destroy", run(destroy(), &[])));
    for (what, kill) in kills {
        let mut results = [0, 1].map(|pick| {
            let mut t = board(&[torn(BODY, &[]), kill.clone()], &[BODY]);
            assert_eq!(run_with(&mut t, &[pick]), [(P1, 2)], "{what}");
            went(&t, BODY)
        });
        results.sort_unstable();
        assert_eq!(results, ["exile", "hands"], "{what}");
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 616.1: one player with two dying creatures chooses for each.
#[test]
fn req_event_001_one_player_chooses_for_each_creature() {
    for (what, kill) in deaths() {
        let mut results = vec![];
        for picks in [[0, 0], [0, 1], [1, 0], [1, 1]] {
            let cards = [torn(BODY, &[]), torn(PLAIN, &[]), kill.clone()];
            let mut t = board(&cards, &[BODY, PLAIN]);
            assert_eq!(run_with(&mut t, &picks), [(P1, 2), (P1, 2)], "{what}");
            results.push((went(&t, BODY), went(&t, PLAIN)));
        }
        results.sort_unstable();
        let all = [
            ("exile", "exile"),
            ("exile", "hands"),
            ("hands", "exile"),
            ("hands", "hands"),
        ];
        assert_eq!(results, all, "{what}");
    }
}

/// Player 1 controls [`BODY`] and player 2 [`PLAIN`], both owned by player 1 and both [`torn`].
/// `kill`, an instant, is ready to be cast by player 1 in a turn of `active`.
fn two_controllers(mut kill: CardDefinitionDSL, active: PlayerId, order: [&str; 2]) -> Table {
    kill.faces[0].card_types = vec!["Instant".into()];
    let give = json!([{"op": "GAIN_CONTROL", "player": {"ref": "EACH_OPPONENT"},
        "duration": {"kind": "PERMANENT"}, "objects": {"zones": ["BATTLEFIELD"],
            "pred": "HAS_SUBTYPE", "value": {"name": "Fish"}}}]);
    let cards = [
        (torn(BODY, &[]), 1),
        (torn(PLAIN, &["Fish"]), 1),
        (sorcery("test.give", Value::Null, give, &[]), 1),
        (kill.seal().unwrap(), 1),
    ];
    let mut t = deal(&cards, 2);
    cast_all(&mut t, &order);
    cast_all(&mut t, &["test.give"]);
    if active == P2 {
        t.advance_to(2, "MAIN");
        while !idle(&t) {
            t.step();
        }
        assert_eq!(t.view()["turnInfo"]["turnNumber"], 2);
    }
    let holder = |id: &str| t.objects("battlefield", id)[0]["controllerId"].clone();
    assert_eq!(
        [holder(BODY), holder(PLAIN)],
        ["PLAYER_1", "PLAYER_2"],
        "control"
    );
    t
}

/// REQ-EVENT-001, REQ-SBA-001; CR 616.1, 101.4: the controllers (not the owner) of two creatures
/// that die together choose in APNAP order, whichever creature is older.
#[test]
fn req_event_001_choices_of_two_players_are_in_apnap_order() {
    for (what, kill) in deaths() {
        for (active, other) in [(P1, P2), (P2, P1)] {
            for order in [[BODY, PLAIN], [PLAIN, BODY]] {
                let case = format!("{what}, {active:?} active, {order:?}");
                let results = [[0, 1], [1, 0]].map(|picks| {
                    let mut t = two_controllers(kill.clone(), active, order);
                    let asked = run_with(&mut t, &picks);
                    assert_eq!(asked, [(active, 2), (other, 2)], "{case}");
                    (went(&t, BODY), went(&t, PLAIN))
                });
                // Different answers, so different zones, and swapped answers swap them.
                assert_ne!(results[0].0, results[0].1, "{case}");
                assert_eq!(results[1], (results[0].1, results[0].0), "{case}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Tokens, optional effects, extra actions.

/// REQ-EVENT-001, REQ-SBA-001; CR 111.6, 700.4, 704.5d: a token is exiled instead of dying and
/// then ceases to exist.
#[test]
fn req_event_001_a_token_is_exiled_and_ceases_to_exist() {
    for (what, kill) in deaths() {
        for redirected in [false, true] {
            let mut abilities = vec![
                gains("leaves", "LEAVES_BATTLEFIELD", any_creature(), 1),
                gains("dies", "DIES", any_creature(), 10),
            ];
            if redirected {
                abilities.push(replaces("r", any_creature(), modify("EXILE")));
            }
            let make = json!([{"op": "CREATE_TOKEN", "controller": {"ref": "CONTROLLER"},
                "count": lit(1), "inline": {"cardTypes": ["Creature"], "subtypes": ["Fish"],
                    "colors": ["blue"], "power": 2, "toughness": 2}}]);
            let cards = [
                permanent(SOURCE, "Artifact", json!(abilities)),
                sorcery("test.make", Value::Null, make, &[]),
                kill.clone(),
            ];
            let mut t = board(&cards, &[SOURCE, "test.make"]);
            let on_field = |t: &Table| t.view()["zones"]["battlefield"].as_array().unwrap().len();
            assert_eq!(on_field(&t), 2);
            t.act(RUN, None);
            assert_eq!(on_field(&t), 1, "{what}");
            assert_eq!(t.view()["zones"]["exile"], json!([]), "{what}");
            // It left either way, but died only without the redirect.
            let gained = if redirected { 1 } else { 11 };
            assert_eq!(t.life(1), 20 + gained, "{what}");
        }
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 616.1, 614.6: "you may exile it instead" is offered once to the
/// controller, who may decline.
#[test]
fn req_event_001_an_optional_replacement_may_be_declined() {
    for (what, kill) in deaths() {
        for form in exile_forms() {
            for accept in [true, false] {
                let mut r = replaces("r", itself(), form.clone());
                r["optional"] = json!(true);
                let mut t = board(&[creature(BODY, json!([r])), kill.clone()], &[BODY]);
                t.accept = accept;
                t.act(RUN, None);
                let expected = if accept { EXILED } else { DIED };
                assert_eq!(zones(&t, BODY), expected, "{what}, {form}, {accept}");
                assert_eq!(choosers(&t), [P1], "{what}, {form}, {accept}");
            }
        }
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 614.6, 704.7: "exile it and draw a card instead" draws one card
/// for each creature, even when lethal damage and deathtouch both call for its destruction.
#[test]
fn req_event_001_an_extra_action_happens_once() {
    let mut kills = deaths().to_vec();
    kills.push((
        "lethal damage and deathtouch",
        run(hit(2), &[keyword("DEATHTOUCH")]),
    ));
    kills.push(("destroy", run(destroy(), &[])));
    for (what, kill) in kills {
        for bodies in [1, 2] {
            let form = instead(json!([move_self("EXILE"), draw_one()]));
            let body = creature(BODY, json!([replaces("r", itself(), form)]));
            let cards = [
                (body, bodies),
                (creature(PLAIN, json!([])), 1),
                (kill.clone(), 1),
            ];
            let mut t = deal(&cards, 3);
            for _ in 0..bodies {
                cast_all(&mut t, &[BODY]);
            }
            cast_all(&mut t, &[PLAIN]);
            t.act(RUN, None);
            let bodies = bodies as usize;
            assert_eq!(zones(&t, BODY), [0, 0, bodies], "{what}");
            assert_eq!(zones(&t, PLAIN), DIED, "{what}");
            assert_eq!(t.count("hands", FILLER), bodies, "{what}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 7. Destruction replacements together with an exile redirect.

const REGROW: &str = "test.regrow";
const UMBRA: &str = "test.umbra";

/// [`BODY`] exiles itself in `form`; `saver` is played on it; then `kill`, with `pick` as every
/// answer to a choice of replacement effects.
fn saved(form: &Value, saver: &str, kill: CardDefinitionDSL, pick: u32) -> Table {
    let regrow = json!([{"op": "REGENERATE", "objects": creatures()}]);
    let umbra = json!([
        {"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
            "params": {"what": "CREATURE"}},
        keyword("UMBRA_ARMOR")
    ]);
    let cards = [
        creature(BODY, json!([replaces("r", itself(), form.clone())])),
        sorcery(REGROW, Value::Null, regrow, &[]),
        card(UMBRA, "Enchantment", &["Aura"], "{0}", umbra),
        kill,
    ];
    let mut t = board(&cards, &[BODY, saver]);
    run_with(&mut t, &[pick; 8]);
    t
}

/// REQ-EVENT-001, REQ-SBA-001; CR 616.1g, 701.8a, 701.8c, 704.5g, 704.5h: the move is part of the
/// destruction, so what replaces the destruction comes first and the creature stays.
#[test]
fn req_event_001_regeneration_and_umbra_armor_precede_the_redirect() {
    for form in exile_forms() {
        for saver in [REGROW, UMBRA] {
            for (what, kill) in [("lethal damage", lethal()), ("deathtouch", deathtouch())] {
                for pick in [0, 1] {
                    let t = saved(&form, saver, kill.clone(), pick);
                    let case = format!("{what}, {saver}, {form}, {pick}");
                    assert_eq!(zones(&t, BODY), STAYS, "{case}");
                    if saver == UMBRA {
                        assert_eq!(zones(&t, UMBRA), DIED, "{case}");
                    } else {
                        let tapped = &t.objects("battlefield", BODY)[0]["status"]["tapped"];
                        assert_eq!(tapped, true, "{case}");
                    }
                }
            }
        }
    }
}

/// REQ-EVENT-001; CR 616.1g, 701.8a. Control: umbra armor comes first for an effect too.
#[test]
fn req_event_001_umbra_armor_precedes_a_modified_move_of_an_effect() {
    for pick in [0, 1] {
        let t = saved(&modify("EXILE"), UMBRA, run(destroy(), &[]), pick);
        assert_eq!(zones(&t, BODY), STAYS, "{pick}");
        assert_eq!(zones(&t, UMBRA), DIED, "{pick}");
    }
}

/// REQ-EVENT-001; CR 616.1g, 701.8a, 701.8c. The other pairs for a destruction by an effect.
#[test]
fn req_event_001_destruction_replacements_precede_the_redirect_of_an_effect() {
    let [body, modified] = exile_forms();
    for (form, saver) in [(&modified, REGROW), (&body, REGROW), (&body, UMBRA)] {
        for pick in [0, 1] {
            let t = saved(form, saver, run(destroy(), &[]), pick);
            assert_eq!(zones(&t, BODY), STAYS, "{saver}, {form}, {pick}");
        }
    }
}

/// REQ-EVENT-001, REQ-SBA-001; CR 704.5f: 0 toughness is no destruction. Neither regeneration nor
/// umbra armor helps, and the creature is exiled.
#[test]
fn req_event_001_zero_toughness_is_exiled_despite_regeneration() {
    for form in exile_forms() {
        for saver in [REGROW, UMBRA] {
            for pick in [0, 1] {
                let t = saved(&form, saver, zero_toughness(), pick);
                assert_eq!(zones(&t, BODY), EXILED, "{saver}, {form}, {pick}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 9. Save, restore and determinism at the pending choice.

/// REQ-API-001, REQ-CORE-001; CR 616.1: a match saved at a pending replacement choice goes on as
/// the original does, in the same engine and in another. Equal answers give equal bytes.
#[test]
fn req_api_001_a_pending_choice_survives_save_and_restore() {
    for picks in [[0, 0], [0, 1], [1, 0], [1, 1]] {
        // `restore_at`: the choice at which the match is replaced by its restored copy.
        let play = |restore_at: Option<usize>, fresh: bool| {
            let mut leaves = vec![gains("leaves", "LEAVES_BATTLEFIELD", any_creature(), 1)];
            leaves.push(gains("dies", "DIES", any_creature(), 10));
            let cards = [
                permanent(SOURCE, "Artifact", json!(leaves)),
                torn(BODY, &[]),
                torn(PLAIN, &[]),
                lethal(),
            ];
            let mut t = board(&cards, &[SOURCE, BODY, PLAIN]);
            t.begin(RUN, None);
            let mut asked = 0;
            while next_choice(&mut t) {
                if restore_at == Some(asked) {
                    let saved = bytes(&t.engine, t.session);
                    let question = t.request();
                    if fresh {
                        t.engine = RulesEngine::new();
                    }
                    t.session = t.engine.deserialize_state(&saved).expect("restores");
                    assert_eq!(t.request(), question);
                    assert_eq!(bytes(&t.engine, t.session), saved);
                }
                t.answer(R::SelectReplacement {
                    index: picks[asked],
                });
                asked += 1;
            }
            assert_eq!(asked, 2);
            assert_eq!(t.life(1), 22, "each creature left once and none died");
            let zones = (went(&t, BODY), went(&t, PLAIN));
            // The id of the restored session differs.
            let mut view = t.view();
            view["matchId"] = Value::Null;
            (zones, view, bytes(&t.engine, t.session))
        };
        let original = play(None, false);
        assert_eq!(play(None, false), original, "deterministic");
        for at in [0, 1] {
            for fresh in [false, true] {
                assert_eq!(play(Some(at), fresh), original, "{picks:?}, {at}, {fresh}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 10. Combat and a leader.

/// REQ-SBA-001, REQ-EVENT-001; CR 704.5g, 614.1, 603.10a: two creatures kill each other in
/// combat. The one with the replacement is exiled, attacking or blocking.
#[test]
fn req_sba_001_combat_damage_deaths_are_replaced() {
    for form in exile_forms() {
        for redirect_attacks in [true, false] {
            let redirect = replaces("r", itself(), form.clone());
            let mut attacker = vec![keyword("HASTE")];
            let mut blocker = vec![];
            if redirect_attacks {
                attacker.push(redirect);
            } else {
                blocker.push(redirect);
            }
            let give = json!([{"op": "GAIN_CONTROL", "player": {"ref": "EACH_OPPONENT"},
                "duration": {"kind": "PERMANENT"}, "objects": creatures()}]);
            let cards = [
                creature(BODY, json!(attacker)),
                creature(PLAIN, json!(blocker)),
                sorcery("test.give", Value::Null, give, &[]),
            ];
            let mut t = board(&cards, &[PLAIN, "test.give", BODY]);
            let mut fought = false;
            for _ in 0..60 {
                match t.request().payload {
                    ChoicePayload::DeclareAttackers { attackers, .. } if !fought => {
                        let attacks = vec![(attackers[0].0, ChoiceTarget::Player(P2))];
                        t.answer(R::SubmitAttackers { attacks });
                    }
                    ChoicePayload::DeclareBlockers { blockers } if !fought => {
                        fought = true;
                        let blocks = vec![(blockers[0].0, blockers[0].1.clone())];
                        t.answer(R::SubmitBlockers { blocks });
                    }
                    _ if fought && t.count("battlefield", BODY) == 0 => break,
                    _ => t.step(),
                }
            }
            let (body, plain) = if redirect_attacks {
                (EXILED, DIED)
            } else {
                (DIED, EXILED)
            };
            assert!(fought);
            assert_eq!(zones(&t, BODY), body, "{form}");
            assert_eq!(zones(&t, PLAIN), plain, "{form}");
        }
    }
}

/// REQ-SBA-001, REQ-EVENT-001; CR 903.9a, 704.3: a leader's death is replaced by exile. Its owner
/// is asked afterwards, with the leader in exile, about the command zone.
#[test]
fn req_sba_001_a_leader_is_exiled_before_it_may_return() {
    for form in exile_forms() {
        for accept in [true, false] {
            let mut leader = creature(BODY, json!([replaces("r", itself(), form.clone())]));
            leader.faces[0].supertypes = vec!["Legendary".into()];
            let cards = vec![leader.seal().unwrap(), lethal()];
            let mut format = preset("leader").unwrap();
            format.banlist_ref = None;
            format.deck.max_copies = 100;
            let mut d = deck(&[(BODY, 1), (RUN, 99)]);
            d.command_zone = vec![BODY.into()];
            let mut config = config_with(format, vec![d; 2]);
            config.starting_player = Some(P1);
            let mut engine = RulesEngine::new();
            let report = engine.register_card_definitions(cards);
            assert!(report.rejected.is_empty(), "{report:?}");
            let session = start(&mut engine, config, 7);
            let mut t = Table {
                engine,
                session,
                asked: vec![],
                accept,
            };
            t.advance_to(1, "MAIN");
            cast_all(&mut t, &[BODY]);
            assert_eq!(t.count("battlefield", BODY), 1);
            t.begin(RUN, None);
            let mut questions = 0;
            while !idle(&t) {
                if t.request().validate(&R::Yes).is_ok() {
                    questions += 1;
                    assert_eq!(t.request().chooser, P1);
                    assert_eq!(
                        t.count("exile", BODY),
                        1,
                        "the return comes after the exile"
                    );
                }
                t.step();
            }
            assert_eq!(questions, 1, "{form}");
            assert_eq!(t.count("graveyards", BODY), 0);
            assert_eq!(t.count("exile", BODY), usize::from(!accept));
            // The other leader there is player 2's.
            let expected = 1 + usize::from(accept);
            assert_eq!(t.count("command", BODY), expected, "{form}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 11. A replaced state-based action that moves nothing.

/// REQ-SBA-001, REQ-EVENT-001; CR 704.3, 614.6: what happens instead ends the reason for the
/// state-based action. The creature survives and the match goes on.
#[test]
fn req_sba_001_an_instead_that_saves_the_creature_ends_the_check() {
    let heal = json!([{"op": "NATIVE_EFFECT", "id": "native.damage.remove_all", "version": 1,
        "params": {"objects": itself()}}]);
    let grow = json!([{"op": "PUT_COUNTERS", "objects": itself(), "kind": "+1/+1",
        "count": lit(1)}]);
    let cases = [
        (heal, lethal(), 0),
        (grow.clone(), lethal(), 1),
        (grow, zero_toughness(), 1),
    ];
    for (body, kill, counters) in cases {
        let r = replaces("r", itself(), instead(body.clone()));
        let cards = [creature(BODY, json!([r])), creature(PLAIN, json!([])), kill];
        let mut t = board(&cards, &[BODY, PLAIN]);
        t.act(RUN, None);
        assert_eq!(zones(&t, BODY), STAYS, "{body}");
        assert_eq!(zones(&t, PLAIN), DIED, "{body}");
        let grown = &t.objects("battlefield", BODY)[0]["counters"]["+1/+1"];
        assert_eq!(grown.as_i64().unwrap_or(0), counters, "{body}");
    }
}

/// REQ-SBA-001, REQ-EVENT-001; CR 704.3, 614.5, 104.4b: a mandatory replacement that changes
/// nothing repeats for ever, and the game is a draw. The engine neither hangs nor goes on.
#[test]
fn req_sba_001_an_endless_replaced_action_is_a_draw() {
    // Tapping the creature changes nothing from the second time on.
    let tap = json!([{"op": "TAP_OR_UNTAP", "objects": itself(), "action": "TAP"}]);
    for (what, kill) in [
        ("lethal damage", lethal()),
        ("0 toughness", zero_toughness()),
    ] {
        let r = replaces("r", itself(), instead(tap.clone()));
        let mut t = board(&[creature(BODY, json!([r])), kill], &[BODY]);
        t.begin(RUN, None);
        let mut over = None;
        for _ in 0..20 {
            let q = t.request();
            let answer = scripted_answer(&q);
            let step = respond(&mut t.engine, t.session, q.chooser, q.request_id, answer)
                .expect("the answer is legal");
            over = step.game_over;
            if over.is_some() {
                break;
            }
            assert!(!idle(&t), "the check ended with {what} unanswered");
        }
        let over = over.unwrap_or_else(|| panic!("the match goes on: {what}"));
        assert_eq!((over.winners, over.losers), (vec![], vec![]), "{what}");
    }
}
