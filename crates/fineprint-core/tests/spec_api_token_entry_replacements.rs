// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Created tokens enter with every applicable entry replacement carried out (REQ-EVENT-001,
//! REQ-EVENT-002, REQ-SUB-001, REQ-DSL-010, REQ-OBJ-002, REQ-CORE-001, REQ-CORE-006,
//! REQ-LAYER-005, REQ-TEST-001; CR 614.1c, 614.12, 616.1, 707.5), through the public API.

#[path = "spec_api_siege_defeat_support.rs"]
mod support;
// Decks that differ by seat, and definitions that are in no deck.
#[allow(clippy::duplicate_mod)]
#[path = "spec_api_support.rs"]
mod base;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{
    AllowedValues, ChoicePayload, ChoiceResponse as R, ChoiceTarget, ChoiceValue,
    PendingChoiceRequest,
};
use fineprint_core::events::GameEvent;
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use serde_json::{Value, json};
use support::*;

const P3: PlayerId = PlayerId::new(3);
const YOU: &str = "PLAYER_1";
const THEM: &str = "PLAYER_2";
const THIRD: &str = "PLAYER_3";
const BODY: &str = "test.body";
const FILLER: &str = "test.filler";

// ---------------------------------------------------------------------------------------------
// Cards.

fn set(fields: Value) -> Value {
    json!({"op": "MODIFY_EVENT", "set": fields})
}
fn counters(kind: &str, n: i64) -> Value {
    set(json!({"counterKind": kind, "counterCount": n}))
}
/// "This enters `ops`."
fn self_entry(id: &str, ops: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "ENTERS", "affected": itself()}, "replaceWith": ops})
}
/// "This enters with `n` charge counters."
fn charged(n: i64) -> Value {
    self_entry("charged", json!([counters("charge", n)]))
}
/// "As this enters, choose a creature type."
fn chooser() -> Value {
    self_entry(
        "chooser",
        json!([{"op": "CHOOSE", "choice": {"chooser": you(), "kind": "CREATURE_TYPE"},
            "store": "chosenType"}]),
    )
}
/// The permanents with `word` as a card type or a subtype.
fn with(pred: &str, word: &str) -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": pred, "value": {"name": word}})
}
/// "`affected` permanents enter `ops`", with these filters.
fn others_entry(id: &str, affected: Value, filters: Value, ops: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id, "functionsIn": ["BATTLEFIELD"],
        "match": {"event": "ENTERS", "affected": affected, "filters": filters},
        "replaceWith": ops})
}
/// "Creatures you control enter with an additional +1/+1 counter."
fn anthem() -> Value {
    others_entry(
        "anthem",
        of_type("Creature"),
        json!({"controller": "CONTROLLER"}),
        json!([counters("+1/+1", 1)]),
    )
}
/// "`affected` permanents enter under your control."
fn steal(affected: Value) -> Value {
    let mut a = others_entry(
        "steal",
        affected,
        json!({}),
        json!([set(json!({"controller": "CONTROLLER"}))]),
    );
    a["tierHint"] = json!("CONTROL_ETB");
    a
}
/// "Creatures enter as a copy of this", with these filters.
fn mold(filters: Value) -> Value {
    let mut a = others_entry(
        "mold",
        of_type("Creature"),
        filters,
        json!([set(json!({"copyFrom": "SOURCE"}))]),
    );
    a["tierHint"] = json!("COPY_ETB");
    a
}
/// "Counters are put on permanents twice."
fn doubler() -> CardDefinitionDSL {
    free(
        "test.doubler",
        "Enchantment",
        json!([{"kind": "REPLACEMENT", "abilityId": "double", "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "COUNTERS_PUT", "affected": {"pred": "IS_CARD_OR_TOKEN"},
                "filters": {}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"multiply": 2}}]}]),
    )
}
fn free(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, kind, &[], "{0}", abilities)
}
fn creature(abilities: Value) -> CardDefinitionDSL {
    free(BODY, "Creature", abilities)
}
/// The console as an enchantment, so that no copied card type includes it. An ability whose
/// effect uses a target targets a player.
fn desk(abilities: &[(&str, Value)]) -> CardDefinitionDSL {
    let mut c = console(abilities);
    let mut all = json!(c.faces[0].abilities);
    for a in all.as_array_mut().unwrap() {
        if a["effect"].to_string().contains("TARGET") {
            a["targets"] = json!([{"slot": 0, "min": 1, "max": 1,
                "selector": {"pred": "IS_PLAYER"}}]);
        }
    }
    c.faces[0].abilities = serde_json::from_value(all).unwrap();
    c.faces[0].card_types = vec!["Enchantment".into()];
    c.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// Effects.

/// "For each nontoken permanent of card type `kind`, create a token that's a copy of it."
fn copy_of(kind: &str) -> Value {
    json!([{"op": "CREATE_COPY_TOKEN", "of": {"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [{"pred": "HAS_CARD_TYPE", "value": {"name": kind}},
            {"op": "NOT", "condition": {"pred": "IS_TOKEN"}}]}}])
}
fn copy_creatures() -> (&'static str, Value) {
    ("copy", copy_of("Creature"))
}
/// "Create `n` `id` tokens under `player`'s control."
fn make(id: &str, n: i64, player: Value) -> Value {
    json!([{"op": "CREATE_TOKEN", "tokenDef": id, "count": lit(n), "controller": player}])
}
/// "Put the `kind` cards of target player onto the battlefield under that player's control."
fn theirs(kind: &str) -> Value {
    let player = json!({"ref": "TARGET", "slot": 0});
    json!([{"op": "MOVE", "toZone": "BATTLEFIELD", "underControlOf": player,
        "objects": {"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
            {"pred": "HAS_CARD_TYPE", "value": {"name": kind}},
            {"pred": "OWNED_BY", "player": player}]}}])
}

// ---------------------------------------------------------------------------------------------
// The match.

/// Player 1's first main phase. Each seat's deck holds one of each of its cards, filled up with
/// blank lands; player 1 holds its whole deck. The `unlisted` definitions are in no deck.
fn game(decks: &[Vec<CardDefinitionDSL>], unlisted: Vec<CardDefinitionDSL>) -> Table {
    game_seeded(decks, unlisted, 7)
}
fn game_seeded(
    decks: &[Vec<CardDefinitionDSL>],
    unlisted: Vec<CardDefinitionDSL>,
    seed: u64,
) -> Table {
    let mut engine = RulesEngine::new();
    let mut defs = unlisted;
    defs.push(card(FILLER, "Land", &[], "", json!([])));
    for c in decks.iter().flatten() {
        if defs.iter().all(|d| d.card_def_id != c.card_def_id) {
            defs.push(c.clone());
        }
    }
    let report = engine.register_card_definitions(defs);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults: Vec<_> = engine
        .get_card_support_report()
        .into_iter()
        .flat_map(|r| r.faults)
        .collect();
    assert!(faults.is_empty(), "{faults:?}");
    let mut config = if decks.len() == 2 {
        base::cfg()
    } else {
        let format = fineprint_core::format::preset("multiplayer").unwrap();
        base::config_with(format, vec![])
    };
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.starting_player = Some(P1);
    let size = decks.iter().map(Vec::len).max().unwrap() as u32 + 1;
    // With three seats the first player draws on turn one.
    config.format.starting_hand_size = size - u32::from(decks.len() > 2);
    config.decks = decks
        .iter()
        .map(|cards| {
            let mut list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 1)).collect();
            list.push((FILLER, size - cards.len() as u32));
            base::deck(&list)
        })
        .collect();
    let session = base::start(&mut engine, config, seed);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    t
}

/// A two-player match in which player 1 has cast the console and then each of `cast`.
fn start(mine: Vec<CardDefinitionDSL>, theirs: Vec<CardDefinitionDSL>, cast: &[&str]) -> Table {
    let mut t = game(&[mine, theirs], vec![]);
    t.act(CONSOLE, None);
    for id in cast {
        t.act(id, None);
    }
    t
}

/// What a console ability did.
struct Ran {
    /// The questions asked while the ability resolved, other than priority.
    asked: Vec<PendingChoiceRequest>,
    events: Vec<GameEvent>,
    /// The new permanents, by ascending object id.
    new: Vec<Value>,
}
impl Ran {
    fn taps(&self) -> usize {
        let tap = |e: &&GameEvent| matches!(e, GameEvent::Tap { .. } | GameEvent::Untap { .. });
        self.events.iter().filter(tap).count()
    }
    /// The one permanent that entered.
    fn one(&self) -> &Value {
        assert_eq!(self.new.len(), 1, "one new permanent: {:?}", self.new);
        &self.new[0]
    }
}

fn number(o: &Value) -> u64 {
    let id = o["objectId"].as_str().unwrap();
    id.trim_start_matches("OBJ_").parse().unwrap()
}
fn board(t: &Table) -> Vec<Value> {
    let v = t.view()["zones"]["battlefield"].clone();
    let mut all = v.as_array().unwrap().clone();
    all.sort_by_key(number);
    all
}
/// The one permanent with this definition.
fn permanent(t: &Table, id: &str) -> Value {
    let mut all = board(t);
    all.retain(|o| o["cardDefId"] == id);
    assert_eq!(all.len(), 1, "one {id}: {all:?}");
    all.remove(0)
}

/// Activates a console ability and resolves everything, with `answer` for the questions it knows.
fn run_with(
    t: &mut Table,
    ability: &str,
    mut answer: impl FnMut(&PendingChoiceRequest) -> Option<R>,
) -> Ran {
    let before = board(t);
    let (mut asked, mut events) = (vec![], vec![]);
    begin(t, ability, P2);
    for step in 0.. {
        assert!(step < 100, "endless: {asked:?}");
        let q = t.request();
        let a = if has_priority(t) {
            if stack(t).is_empty() {
                break;
            }
            R::PassPriority
        } else {
            let a = answer(&q).unwrap_or_else(|| sensible(&q, true));
            asked.push(q);
            a
        };
        let done = submit(t, a);
        events.extend(done.events.iter().map(|e| e.instance.event().clone()));
    }
    let mut new = board(t);
    new.retain(|o| before.iter().all(|b| b["objectId"] != o["objectId"]));
    Ran { asked, events, new }
}
fn run(t: &mut Table, ability: &str) -> Ran {
    run_with(t, ability, |_| None)
}
/// Puts a console ability of player 1 on the stack, targeting `player` if it has a target.
fn begin(t: &mut Table, ability: &str, player: PlayerId) {
    assert_eq!(t.request().chooser, P1);
    let console = number(&permanent(t, CONSOLE));
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    let action = actions.into_iter().find(|a| {
        matches!(a, R::Activate { object, ability_id }
            if object.get() == console && ability_id == ability)
    });
    submit(t, action.unwrap_or_else(|| panic!("{ability} not offered")));
    while !has_priority(t) {
        let q = t.request();
        let answer = match &q.payload {
            ChoicePayload::ChooseTargets { .. } => R::SelectTargets {
                targets: vec![vec![ChoiceTarget::Player(player)]],
            },
            _ => sensible(&q, true),
        };
        submit(t, answer);
    }
}
/// `player`'s cards enter with a console ability made of [`theirs`]; gives the one that did.
fn bring(t: &mut Table, ability: &str, player: PlayerId) -> Value {
    let before = board(t);
    begin(t, ability, player);
    settle(t, true);
    let mut new = board(t);
    new.retain(|o| before.iter().all(|b| b["objectId"] != o["objectId"]));
    assert_eq!(new.len(), 1, "{new:?}");
    assert_eq!(new[0]["controllerId"], format!("PLAYER_{}", player.get()));
    new.remove(0)
}

/// The creature types offered by an "as this enters, choose a creature type" question.
fn offered_types(q: &PendingChoiceRequest) -> Option<&Vec<String>> {
    match &q.payload {
        ChoicePayload::ChooseOptionOrValue {
            option_type,
            allowed: AllowedValues::Texts(all),
        } if option_type == "CREATURE_TYPE" => Some(all),
        _ => None,
    }
}
/// [`run`], answering the n-th creature type question with the (`first` + n)-th offered type.
/// Gives what happened and each question's player and answer.
fn run_naming(t: &mut Table, ability: &str, first: usize) -> (Ran, Vec<(PlayerId, String)>) {
    let mut named = vec![];
    let ran = run_with(t, ability, |q| {
        let word = offered_types(q)?[first + named.len()].clone();
        named.push((q.chooser, word.clone()));
        Some(R::SubmitChoiceValue {
            value: ChoiceValue::Text(word),
        })
    });
    (ran, named)
}
/// The creature type chosen for a permanent.
fn chosen(o: &Value) -> &str {
    let choice = &o["memory"]["chosenType"];
    choice["value"]
        .as_str()
        .unwrap_or_else(|| panic!("no choice: {o}"))
}
/// The replacement-order questions (CR 616.1).
fn orders(ran: &Ran) -> Vec<PlayerId> {
    ran.asked
        .iter()
        .filter(|q| matches!(q.payload, ChoicePayload::ChooseReplacementEffect { .. }))
        .map(|q| q.chooser)
        .collect()
}
fn name(o: &Value) -> &Value {
    &o["evaluatedCharacteristics"]["name"]
}

/// `def` as a token definition.
fn token_def(def: CardDefinitionDSL) -> CardDefinitionDSL {
    let mut def = def;
    def.layout = LayoutBehavior::Token;
    def.seal().unwrap()
}
/// The console, declaring that it makes `token`.
fn maker(token: &CardDefinitionDSL, abilities: &[(&str, Value)]) -> CardDefinitionDSL {
    let mut c = desk(abilities);
    c.related_tokens = Some(vec![token.card_def_id.clone()]);
    c.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// 1 and 2: printed "enters with counters".

/// REQ-SUB-001, REQ-EVENT-001. CR 707.5, 614.1c, 707.2: the copy of an artifact or a creature
/// enters with the printed two counters, whatever the original has left.
#[test]
fn req_sub_001_copy_token_enters_with_printed_counters() {
    for kind in ["Artifact", "Creature"] {
        let pull = json!([{"op": "REMOVE_COUNTERS", "objects": of_type(kind), "kind": "charge",
            "count": lit(1)}]);
        let cards = vec![
            free(BODY, kind, json!([charged(2)])),
            desk(&[("pull", pull), ("copy", copy_of(kind))]),
        ];
        let mut t = start(cards, vec![], &[BODY]);
        assert_eq!(permanent(&t, BODY)["counters"], json!({"charge": 2}));
        run(&mut t, "pull");
        let original = permanent(&t, BODY);
        assert_eq!(original["counters"], json!({"charge": 1}));
        let ran = run(&mut t, "copy");
        let token = ran.one();
        assert_eq!(token["counters"], json!({"charge": 2}), "{kind}: {token}");
        assert_eq!(name(token), BODY);
        assert!(ran.asked.is_empty(), "{:?}", ran.asked);
        assert!(board(&t).contains(&original), "the original is unchanged");
    }
}

/// REQ-SUB-001, REQ-DSL-010. CR 111.6, 614.1c: tokens of a catalog definition with the ability
/// each enter with the counters.
#[test]
fn req_dsl_010_catalog_token_enters_with_printed_counters() {
    for kind in ["Artifact", "Creature"] {
        let token = token_def(free("test.token", kind, json!([charged(2)])));
        let cards = vec![maker(&token, &[("make", make("test.token", 2, you()))])];
        let mut t = game(&[cards, vec![]], vec![token]);
        t.act(CONSOLE, None);
        let ran = run(&mut t, "make");
        assert_eq!(ran.new.len(), 2, "{:?}", ran.new);
        for o in &ran.new {
            assert_eq!(o["counters"], json!({"charge": 2}), "{kind}: {o}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 3: replacements of other permanents.

/// REQ-EVENT-001. CR 614.12, 614.1d: "creatures you control enter with an additional counter"
/// applies to your creature token and adds to its own counters; your artifact token and the
/// opponent's creature token get nothing from it.
#[test]
fn req_event_001_entry_counters_from_another_permanent() {
    let token = token_def(free("test.token", "Creature", json!([])));
    let cards = vec![
        free("test.law", "Enchantment", json!([anthem()])),
        creature(json!([charged(2)])),
        free("test.relic", "Artifact", json!([])),
        maker(
            &token,
            &[
                copy_creatures(),
                ("relic", copy_of("Artifact")),
                ("mine", make("test.token", 1, you())),
                ("yours", make("test.token", 1, opponent())),
            ],
        ),
    ];
    let mut t = game(&[cards, vec![]], vec![token]);
    for id in [CONSOLE, "test.relic", BODY, "test.law"] {
        t.act(id, None);
    }
    assert_eq!(permanent(&t, BODY)["counters"], json!({"charge": 2}));
    assert_eq!(
        run(&mut t, "copy").one()["counters"],
        json!({"+1/+1": 1, "charge": 2})
    );
    assert_eq!(run(&mut t, "relic").one()["counters"], json!({}));
    assert_eq!(run(&mut t, "mine").one()["counters"], json!({"+1/+1": 1}));
    let ran = run(&mut t, "yours");
    assert_eq!(ran.one()["controllerId"], THEM);
    assert_eq!(ran.one()["counters"], json!({}));
}

/// REQ-EVENT-001. CR 614.12: an opponent's "creatures you control enter with an additional
/// counter" does not affect your token, but affects a token created under that player's control.
#[test]
fn req_event_001_entry_counters_from_an_opponents_permanent() {
    let token = token_def(free("test.token", "Creature", json!([])));
    let cards = vec![maker(
        &token,
        &[
            ("law", theirs("Enchantment")),
            ("mine", make("test.token", 1, you())),
            ("yours", make("test.token", 1, opponent())),
        ],
    )];
    let law = free("test.law", "Enchantment", json!([anthem()]));
    let mut t = game(&[cards, vec![law]], vec![token]);
    t.act(CONSOLE, None);
    bring(&mut t, "law", P2);
    assert_eq!(run(&mut t, "mine").one()["counters"], json!({}));
    assert_eq!(run(&mut t, "yours").one()["counters"], json!({"+1/+1": 1}));
}

// ---------------------------------------------------------------------------------------------
// 4: "enters tapped".

/// "Whenever a permanent becomes tapped, you gain 100 life."
fn tap_watcher() -> CardDefinitionDSL {
    free(
        "test.watcher",
        "Enchantment",
        json!([{"kind": "TRIGGERED", "abilityId": "w", "trigger": {"mode": "EVENT",
            "event": {"kind": "TAPPED"}}, "effect": [gain(100)]}]),
    )
}

/// REQ-EVENT-001, REQ-EVENT-002. CR 614.1d, 110.5b, 603.2e: "enters tapped", printed or from
/// another permanent, works for a card and for a token copy, without a tap event or a "becomes
/// tapped" trigger.
#[test]
fn req_event_001_enters_tapped_is_not_becoming_tapped() {
    let tapped = json!([set(json!({"tapped": true}))]);
    let own = self_entry("tapped", tapped.clone());
    let law = |filters| others_entry("tapped", of_type("Creature"), filters, tapped.clone());
    let turn =
        |action| json!([{"op": "TAP_OR_UNTAP", "action": action, "objects": of_type("Creature")}]);
    for (body, rule, expected) in [
        (json!([own]), json!([]), true),
        (json!([]), json!([law(json!({}))]), true),
        (
            json!([]),
            json!([law(json!({"controller": "CONTROLLER"}))]),
            true,
        ),
        (json!([]), json!([]), false),
    ] {
        let case = format!("{body} {rule}");
        let cards = vec![
            tap_watcher(),
            free("test.law", "Enchantment", rule),
            creature(body),
            desk(&[
                ("put", json!([put_from_hand(you(), "Creature")])),
                ("untap", turn("UNTAP")),
                ("tap", turn("TAP")),
                copy_creatures(),
            ]),
        ];
        let mut t = start(cards, vec![], &["test.watcher", "test.law"]);
        let life = t.life(1);
        let ran = run(&mut t, "put");
        assert_eq!(ran.one()["status"]["tapped"], expected, "card: {case}");
        assert_eq!(ran.taps(), 0, "card: {:?}", ran.events);
        // Each activation costs 1 life.
        assert_eq!(t.life(1), life - 1, "card: {case}");
        run(&mut t, "untap");
        assert_eq!(permanent(&t, BODY)["status"]["tapped"], false);
        let ran = run(&mut t, "copy");
        assert_eq!(ran.one()["status"]["tapped"], expected, "token: {case}");
        assert_eq!(ran.taps(), 0, "token: {:?}", ran.events);
        assert_eq!(t.life(1), life - 3, "token: {case}");
        // The watcher and the event count do see a permanent that becomes tapped.
        let ran = run(&mut t, "tap");
        let became = if expected { 1 } else { 2 };
        assert_eq!(ran.taps(), became, "{case}: {:?}", ran.events);
        assert_eq!(t.life(1), life - 4 + 100 * became as i64, "{case}");
    }
}

// ---------------------------------------------------------------------------------------------
// 5: "as this enters, choose".

/// REQ-EVENT-001. CR 707.6, 614.12a: the choice of the original is not copied; the token's
/// controller chooses anew for each token, before any of them is on the battlefield.
#[test]
fn req_event_001_each_copy_token_makes_its_own_choice() {
    let cards = vec![creature(json!([chooser()])), desk(&[copy_creatures()])];
    let mut t = start(cards, vec![], &[BODY]);
    let first = chosen(&permanent(&t, BODY)).to_owned();
    let count = board(&t).len();
    let mut seen = vec![];
    for skip in [1, 2] {
        let before = count + skip - 1;
        let mut named = String::new();
        t.begin(CONSOLE, Some("copy"));
        let q = question(&mut t).expect("a choice for the token");
        assert_eq!(q.chooser, P1);
        assert_eq!(board(&t).len(), before, "chosen before it enters");
        let all = offered_types(&q).unwrap_or_else(|| panic!("{q:?}")).clone();
        for word in &all {
            if *word != first && !seen.contains(word) {
                named.clone_from(word);
                break;
            }
        }
        submit(
            &mut t,
            R::SubmitChoiceValue {
                value: ChoiceValue::Text(named.clone()),
            },
        );
        assert_eq!(settle(&mut t, true), [], "one choice for one token");
        assert_eq!(chosen(board(&t).last().unwrap()), named);
        seen.push(named);
    }
    let originals = board(&t).into_iter().filter(|o| o["cardDefId"] == BODY);
    assert!(originals.into_iter().any(|o| chosen(&o) == first));
}

/// REQ-EVENT-001. CR 101.4, 614.12a: several tokens of one controller created at once are chosen
/// for one by one, in creation order, under either player's control.
#[test]
fn req_event_001_simultaneous_tokens_choose_in_creation_order() {
    for (player, id, wire) in [(you(), P1, YOU), (opponent(), P2, THEM)] {
        let token = token_def(free("test.token", "Creature", json!([chooser()])));
        let cards = vec![maker(&token, &[("make", make("test.token", 3, player))])];
        let mut t = game(&[cards, vec![]], vec![token]);
        t.act(CONSOLE, None);
        let (ran, named) = run_naming(&mut t, "make", 0);
        assert_eq!(named.iter().map(|n| n.0).collect::<Vec<_>>(), [id; 3]);
        assert_eq!(ran.new.len(), 3, "{:?}", ran.new);
        for (o, (_, word)) in ran.new.iter().zip(&named) {
            assert_eq!(o["controllerId"], wire);
            assert_eq!(chosen(o), word, "{o}");
        }
    }
}

/// REQ-EVENT-001, REQ-TEST-001. CR 101.4, 616.1b, 614.12a: tokens created at once that enter under
/// three players' control are chosen for in turn order from the active player, whatever the
/// creation order, each by the player who will control it.
#[test]
fn req_event_001_choices_of_several_controllers_are_in_apnap_order() {
    let ids = ["test.a", "test.b", "test.c"];
    let (mut got, mut wanted) = (vec![], vec![]);
    // Player 2 takes the Fish and player 3 the Goblin; player 1 keeps the Elf.
    for (turn, subtypes, expected) in [
        (1, ["Fish", "Goblin", "Elf"], [P1, P2, P3]),
        (1, ["Goblin", "Fish", "Elf"], [P1, P2, P3]),
        (1, ["Elf", "Goblin", "Fish"], [P1, P2, P3]),
        (2, ["Elf", "Goblin", "Fish"], [P2, P3, P1]),
        (2, ["Fish", "Elf", "Goblin"], [P2, P3, P1]),
    ] {
        let mut mine: Vec<_> = ids
            .iter()
            .zip(subtypes)
            .map(|(id, s)| card(id, "Creature", &[s], "{0}", json!([chooser()])))
            .collect();
        mine.push(desk(&[("laws", theirs("Artifact")), copy_creatures()]));
        let law = |id, s| free(id, "Artifact", json!([steal(with("HAS_SUBTYPE", s))]));
        let decks = [
            mine,
            vec![law("test.net", "Fish")],
            vec![law("test.trap", "Goblin")],
        ];
        let mut t = game(&decks, vec![]);
        t.act(CONSOLE, None);
        for id in ids {
            t.act(id, None);
        }
        bring(&mut t, "laws", P2);
        bring(&mut t, "laws", P3);
        if turn > 1 {
            t.advance_to(turn, "MAIN");
            while t.request().chooser != P1 {
                submit(&mut t, R::PassPriority);
            }
        }
        let (ran, named) = run_naming(&mut t, "copy", 1);
        let players: Vec<_> = named.iter().map(|n| n.0).collect();
        got.push((turn, subtypes, players));
        wanted.push((turn, subtypes, expected.to_vec()));
        assert_eq!(ran.new.len(), 3, "{:?}", ran.new);
        for (o, subtype) in ran.new.iter().zip(subtypes) {
            let (player, wire) = match subtype {
                "Fish" => (P2, THEM),
                "Goblin" => (P3, THIRD),
                _ => (P1, YOU),
            };
            assert_eq!(o["controllerId"], wire, "{subtype}: {o}");
            assert_eq!(o["ownerId"], YOU, "{subtype}: {o}");
            let word = &named.iter().find(|n| n.0 == player).unwrap().1;
            assert_eq!(chosen(o), word, "{subtype}: {o}");
        }
    }
    assert_eq!(got, wanted, "turn, creation order, choosing players");
}

// ---------------------------------------------------------------------------------------------
// 6: simultaneous tokens.

/// REQ-EVENT-001. CR 614.12: a token's own "creatures you control enter with a counter" affects
/// neither itself nor a token created with it; it affects the tokens created later.
#[test]
fn req_event_001_simultaneous_tokens_do_not_affect_each_other() {
    let token = token_def(free("test.token", "Creature", json!([anthem()])));
    let cards = vec![maker(
        &token,
        &[
            ("one", make("test.token", 1, you())),
            ("two", make("test.token", 2, you())),
        ],
    )];
    let mut t = game(&[cards, vec![]], vec![token]);
    t.act(CONSOLE, None);
    let ran = run(&mut t, "two");
    assert_eq!(ran.new.len(), 2);
    for o in &ran.new {
        assert_eq!(o["counters"], json!({}), "{o}");
    }
    assert_eq!(run(&mut t, "one").one()["counters"], json!({"+1/+1": 2}));
    for o in &run(&mut t, "two").new {
        assert_eq!(o["counters"], json!({"+1/+1": 3}), "{o}");
    }
}

/// REQ-EVENT-001, REQ-SUB-001. CR 614.12, 707.5: copies made at once of two permanents with such an
/// ability are affected by the two originals only.
#[test]
fn req_event_001_simultaneous_copies_are_affected_by_the_originals_only() {
    let twin = |id| free(id, "Creature", json!([anthem()]));
    let cards = vec![twin("test.a"), twin("test.b"), desk(&[copy_creatures()])];
    let mut t = start(cards, vec![], &["test.a", "test.b"]);
    assert_eq!(permanent(&t, "test.a")["counters"], json!({}));
    assert_eq!(permanent(&t, "test.b")["counters"], json!({"+1/+1": 1}));
    let ran = run(&mut t, "copy");
    assert_eq!(ran.new.len(), 2);
    for o in &ran.new {
        assert_eq!(o["counters"], json!({"+1/+1": 2}), "{o}");
    }
}

/// REQ-EVENT-001. CR 614.13a, 702.82a: two devour tokens created at once are not offered to each
/// other, and each gets the counters for what was sacrificed for it.
#[test]
fn req_event_001_simultaneous_devour_tokens_do_not_see_each_other() {
    let token = token_def(free(
        "test.token",
        "Creature",
        json!([keyword("DEVOUR", json!({"n": 2}))]),
    ));
    let cards = vec![
        creature(json!([])),
        maker(&token, &[("make", make("test.token", 2, you()))]),
    ];
    let mut t = game(&[cards, vec![]], vec![token]);
    t.act(CONSOLE, None);
    t.act(BODY, None);
    let food = number(&permanent(&t, BODY));
    let mut offers: Vec<Vec<u64>> = vec![];
    let ran = run_with(&mut t, "make", |q| {
        let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload else {
            return None;
        };
        assert_eq!(q.chooser, P1);
        offers.push(candidates.iter().map(|o| o.get()).collect());
        let first = offers.len() == 1;
        Some(R::SubmitObjectSelection {
            objects: candidates.iter().take(first.into()).copied().collect(),
        })
    });
    assert_eq!(offers.first(), Some(&vec![food]), "{:?}", ran.asked);
    for offer in &offers {
        assert!(offer.iter().all(|o| *o == food), "{offers:?}");
    }
    assert_eq!(ran.new.len(), 2, "{:?}", ran.new);
    assert_eq!(ran.new[0]["counters"], json!({"+1/+1": 2}));
    assert_eq!(ran.new[1]["counters"], json!({}));
    assert_eq!(t.count("graveyards", BODY), 1);
}

// ---------------------------------------------------------------------------------------------
// 7: the zone an object enters from.

/// REQ-EVENT-001. CR 614.12, 701.7a: a replacement of entering from a zone does not apply to a
/// created token, whether it is the token's own or another permanent's.
#[test]
fn req_event_001_from_filter_does_not_apply_to_a_created_token() {
    for zone in ["HAND", "STACK", "GRAVEYARD", "LIBRARY", "EXILE"] {
        let ops = json!([counters("charge", 1)]);
        let mut own = self_entry("own", ops.clone());
        own["match"]["filters"] = json!({"from": zone});
        let law = others_entry("law", of_type("Creature"), json!({"from": zone}), ops);
        for (body, rule) in [(json!([own]), json!([])), (json!([]), json!([law]))] {
            let cards = vec![
                creature(body),
                free("test.law", "Enchantment", rule),
                desk(&[
                    ("put", json!([put_from_hand(you(), "Creature")])),
                    copy_creatures(),
                ]),
            ];
            let mut t = start(cards, vec![], &["test.law"]);
            // The card does enter from the hand.
            let expected = match zone {
                "HAND" => json!({"charge": 1}),
                _ => json!({}),
            };
            assert_eq!(run(&mut t, "put").one()["counters"], expected, "{zone}");
            assert_eq!(run(&mut t, "copy").one()["counters"], json!({}), "{zone}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 8 and 9: the number of counters.

/// REQ-SUB-001. CR 107.2, 107.3m, 707.2: "enters with X counters" uses the X of the spell for the
/// card and 0 for a token copy of it.
#[test]
fn req_sub_001_enters_with_x_counters_gives_a_token_none() {
    let ops = json!([set(
        json!({"counterKind": "charge", "counterCountFrom": "X"})
    )]);
    let cards = vec![
        card(BODY, "Creature", &[], "{X}", json!([self_entry("x", ops)])),
        rock("{C}{C}{C}"),
        desk(&[copy_creatures()]),
    ];
    let mut t = start(cards, vec![], &["test.rock"]);
    let hand = t.objects("hands", BODY);
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    let cast = actions
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { object, .. } if object.get() == number(&hand[0])));
    submit(&mut t, cast.expect("the spell is offered"));
    assert!(matches!(
        t.request().payload,
        ChoicePayload::ChooseCostsAndX {
            x_range: Some((0, 3)),
            ..
        }
    ));
    submit(
        &mut t,
        R::ConfigureCosts {
            alternative: None,
            additional: vec![],
            x: Some(3),
            symbol_options: vec![],
            harmonize: None,
        },
    );
    settle(&mut t, true);
    assert_eq!(permanent(&t, BODY)["counters"], json!({"charge": 3}));
    let ran = run(&mut t, "copy");
    let got = &ran.one()["counters"]["charge"];
    assert!(got.is_null() || got == 0, "{}", ran.one());
}

/// REQ-EVENT-001, REQ-SUB-001. CR 614.16, 122.6a: a counter doubler applies to the counters a
/// token enters with, printed or from another permanent.
#[test]
fn req_event_001_counter_doubler_applies_to_entry_counters() {
    let cards = vec![
        creature(json!([charged(2)])),
        free("test.law", "Enchantment", json!([anthem()])),
        doubler(),
        desk(&[copy_creatures()]),
    ];
    let mut t = start(cards, vec![], &[BODY, "test.doubler"]);
    assert_eq!(run(&mut t, "copy").one()["counters"], json!({"charge": 4}));
    t.act("test.law", None);
    let ran = run(&mut t, "copy");
    assert_eq!(ran.one()["counters"], json!({"+1/+1": 2, "charge": 4}));
}

// ---------------------------------------------------------------------------------------------
// 10: enters triggers.

/// REQ-EVENT-002. CR 603.6d, 614.1c, 707.5: an enters trigger, of the token itself or of another
/// permanent, sees the counters in its check, because they are part of the entry.
#[test]
fn req_event_002_enters_triggers_see_the_entry_counters() {
    let has = json!({"pred": "HAS_COUNTER", "kind": "charge", "cmp": "GE", "value": lit(2)});
    let mut subject = has.clone();
    subject["zones"] = json!(["BATTLEFIELD"]);
    let count = json!({"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [{"pred": "SAME_AS", "ref": "SELF"}, has]});
    let mut own = enters_gain(10);
    own["interveningIf"] = json!({"pred": "COMPARE", "cmp": "GE", "lhs": {"COUNT": count},
        "rhs": lit(1)});
    let watcher = json!([{"kind": "TRIGGERED", "abilityId": "w", "trigger": {"mode": "EVENT",
        "event": {"kind": "ENTERS", "subject": subject}}, "effect": [gain(100)]}]);
    let cards = vec![
        creature(json!([charged(2), own])),
        free("test.watcher", "Enchantment", watcher),
        desk(&[copy_creatures()]),
    ];
    let mut t = start(cards, vec![], &["test.watcher"]);
    let life = t.life(1);
    t.act(BODY, None);
    assert_eq!(t.life(1), life + 110, "the card");
    run(&mut t, "copy");
    assert_eq!(t.life(1), life + 220 - 1, "the token");
}

// ---------------------------------------------------------------------------------------------
// 11: control and copy replacements.

/// Runs `check` on a match in which player 1's `mine` has been cast and player 2's artifact and
/// enchantment have entered, in both timestamp orders of these two.
fn both_orders(
    mine: &[CardDefinitionDSL],
    artifact: Value,
    enchantment: Value,
    check: impl Fn(&mut Table, &str),
) {
    for order in [["Artifact", "Enchantment"], ["Enchantment", "Artifact"]] {
        let mut cards = mine.to_vec();
        cards.push(desk(&[
            ("Artifact", theirs("Artifact")),
            ("Enchantment", theirs("Enchantment")),
            copy_creatures(),
        ]));
        let opposing = vec![
            free("test.their_a", "Artifact", artifact.clone()),
            free("test.their_e", "Enchantment", enchantment.clone()),
        ];
        let cast: Vec<_> = mine.iter().map(|c| c.card_def_id.as_str()).collect();
        let mut t = start(cards, opposing, &cast);
        for kind in order {
            bring(&mut t, kind, P2);
        }
        check(&mut t, &format!("{order:?}"));
    }
}

/// REQ-EVENT-001, REQ-TEST-001. CR 616.1b, 616.1f, 614.12: a token that a replacement brings in
/// under another player's control is affected by that player's "creatures you control enter ..."
/// and not by its creator's; that player makes its choices; its owner does not change. Both
/// timestamp orders.
#[test]
fn req_event_001_token_enters_under_another_players_control() {
    let mine = [
        creature(json!([charged(2), chooser()])),
        free(
            "test.law",
            "Enchantment",
            json!([others_entry(
                "mine",
                of_type("Creature"),
                json!({"controller": "CONTROLLER"}),
                json!([counters("-1/-1", 1)])
            )]),
        ),
    ];
    both_orders(
        &mine,
        json!([steal(of_type("Creature"))]),
        json!([anthem()]),
        |t, case| {
            let (ran, named) = run_naming(t, "copy", 3);
            let token = ran.one();
            assert_eq!(token["controllerId"], THEM, "{case}: {token}");
            assert_eq!(token["ownerId"], YOU, "{case}: {token}");
            assert_eq!(
                token["counters"],
                json!({"+1/+1": 1, "charge": 2}),
                "{case}: {token}"
            );
            assert_eq!(named.len(), 1, "{case}: {:?}", ran.asked);
            assert_eq!(named[0].0, P2, "{case}");
            assert_eq!(chosen(token), named[0].1, "{case}");
            assert!(orders(&ran).iter().all(|p| *p == P2), "{case}");
        },
    );
}

/// REQ-EVENT-001, REQ-SUB-001. CR 616.1c, 616.1f, 707.5: a token that a replacement makes enter as
/// a copy has the entry abilities of what it copies: its counters and its choice.
#[test]
fn req_event_001_token_entering_as_a_copy_uses_the_copied_entry_abilities() {
    let cards = vec![
        creature(json!([counters_unused()])),
        free(
            "test.model",
            "Artifact",
            json!([mold(json!({})), charged(3), chooser()]),
        ),
        desk(&[copy_creatures()]),
    ];
    let mut t = start(cards, vec![], &[BODY, "test.model"]);
    let (ran, named) = run_naming(&mut t, "copy", 2);
    let token = ran.one();
    assert_eq!(name(token), "test.model", "{token}");
    assert_eq!(token["counters"], json!({"charge": 3}), "{token}");
    assert_eq!(named.len(), 1, "{:?}", ran.asked);
    assert_eq!(named[0].0, P1);
    assert_eq!(chosen(token), named[0].1);
    // Only the two copied abilities are left to order (CR 616.1e).
    let offers: Vec<_> = ran
        .asked
        .iter()
        .filter_map(|q| match &q.payload {
            ChoicePayload::ChooseReplacementEffect { effects, .. } => {
                Some((q.chooser, effects.len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(offers, [(P1, 2)]);
}
/// "This enters with a stun counter", lost by a permanent that enters as a copy of another
/// (CR 616.1c precedes 616.1e).
fn counters_unused() -> Value {
    self_entry("lost", json!([counters("stun", 1)]))
}

/// REQ-EVENT-001, REQ-TEST-001. CR 616.1b, 616.1c, 616.1f: the control replacement comes before the
/// copy replacements without a question, so the "creatures you control enter as a copy of this"
/// of the new controller applies and that of the creator does not. Both timestamp orders.
#[test]
fn req_test_001_control_tier_precedes_copy_tier_for_a_token() {
    let filters = json!({"controller": "CONTROLLER"});
    let mine = [
        creature(json!([])),
        free("test.model", "Artifact", json!([mold(filters.clone())])),
    ];
    both_orders(
        &mine,
        json!([mold(filters), charged(3)]),
        json!([steal(of_type("Creature"))]),
        |t, case| {
            let ran = run(t, "copy");
            let token = ran.one();
            assert_eq!(token["controllerId"], THEM, "{case}: {token}");
            assert_eq!(token["ownerId"], YOU, "{case}: {token}");
            assert_eq!(name(token), "test.their_a", "{case}: {token}");
            assert_eq!(token["counters"], json!({"charge": 3}), "{case}: {token}");
            assert_eq!(orders(&ran), [], "{case}: {:?}", ran.asked);
        },
    );
}

/// REQ-EVENT-001, REQ-TEST-001. CR 616.1, 616.1c, 616.1f: of two copy replacements the token's
/// controller chooses one; the token is then no creature, so the other no longer applies. Both
/// timestamp orders.
#[test]
fn req_event_001_controller_chooses_between_two_copy_replacements() {
    for order in [["test.a", "test.b"], ["test.b", "test.a"]] {
        let mut results = vec![];
        for index in [0, 1] {
            let cards = vec![
                creature(json!([])),
                free("test.a", "Artifact", json!([mold(json!({})), charged(1)])),
                free("test.b", "Artifact", json!([mold(json!({})), charged(2)])),
                desk(&[copy_creatures()]),
            ];
            let mut t = start(cards, vec![], &[BODY, order[0], order[1]]);
            let ran = run_with(&mut t, "copy", |q| {
                let choice = matches!(q.payload, ChoicePayload::ChooseReplacementEffect { .. });
                choice.then_some(R::SelectReplacement { index })
            });
            assert_eq!(orders(&ran), [P1], "{order:?}: {:?}", ran.asked);
            let token = ran.one();
            let shown = name(token).as_str().unwrap().to_owned();
            results.push((shown, token["counters"].clone()));
        }
        results.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = [
            ("test.a".to_owned(), json!({"charge": 1})),
            ("test.b".to_owned(), json!({"charge": 2})),
        ];
        assert_eq!(results, expected, "{order:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// 13: determinism.

/// REQ-CORE-001, REQ-CORE-006, REQ-LAYER-005. The same seed and answers give the same serialized
/// state after every step; the numbers below hold in the cached and the full-recompute mode.
#[test]
fn req_core_001_token_entry_replacements_are_deterministic() {
    let play = || {
        let decks = [
            vec![
                card(
                    "test.a",
                    "Creature",
                    &["Fish"],
                    "{0}",
                    json!([charged(2), chooser()]),
                ),
                card("test.b", "Creature", &["Elf"], "{0}", json!([chooser()])),
                free("test.law", "Enchantment", json!([anthem()])),
                doubler(),
                desk(&[("laws", theirs("Artifact")), copy_creatures()]),
            ],
            vec![free(
                "test.net",
                "Artifact",
                json!([steal(with("HAS_SUBTYPE", "Fish"))]),
            )],
        ];
        let mut t = game_seeded(&decks, vec![], 41);
        for id in [CONSOLE, "test.a", "test.b", "test.law", "test.doubler"] {
            t.act(id, None);
        }
        let mut states = vec![];
        bring(&mut t, "laws", P2);
        for first in [1, 4] {
            let (ran, named) = run_naming(&mut t, "copy", first);
            let got: Vec<_> = ran
                .new
                .iter()
                .map(|o| (o["controllerId"].clone(), o["counters"].clone()))
                .collect();
            assert_eq!(
                got,
                [
                    (json!(THEM), json!({"charge": 4})),
                    (json!(YOU), json!({"+1/+1": 2})),
                ]
            );
            states.push((base::bytes(&t.engine, t.session), t.view(), named));
        }
        states
    };
    assert_eq!(play(), play());
}
