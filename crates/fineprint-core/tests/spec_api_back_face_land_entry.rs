// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A modal double-faced card whose back face is played as a land enters by the back face's entry
//! rules, never the front's (issue #445; CR 712.9, 712.6a, 712.6e, 614.12, 614.1c, 614.1d;
//! REQ-OBJ-002, REQ-EVENT-001, REQ-ING-008, REQ-ING-010, REQ-CORE-001).
//! Black-box, public match API; synthetic cards only. The single-faced land with the identical
//! face is the oracle wherever the expected value depends on a rule of the keyword itself.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use support::*;

/// The card under test, as the double-faced card and as its single-faced oracle.
const LAND: &str = "test.land";
const FRONT: &str = "test.front_face";
const BACK: &str = "test.back_face";

const FODDER: &str = "test.fodder";
const ELF: &str = "test.elf_card";
const GOLEM: &str = "test.golem_card";
const WATCHER: &str = "test.watcher";
const PING: &str = "test.ping";

// ---------------------------------------------------------------------------------------------
// Cards.

/// A face with these card types and subtypes; a creature face is a 2/2. It has no mana cost.
fn face(name: &str, types: &[&str], subtypes: &[&str], abilities: Value) -> CardDefinitionDSL {
    let kind = if types.contains(&"Creature") {
        "Creature"
    } else {
        "Artifact"
    };
    let mut d = card(LAND, kind, subtypes, "{0}", abilities);
    d.faces[0].name = name.into();
    d.faces[0].card_types = types.iter().map(|t| (*t).into()).collect();
    if types.contains(&"Land") {
        d.faces[0].mana_cost = None;
    }
    d.seal().unwrap()
}

/// One modal double-faced card with the faces of `front` and `back`.
fn modal(front: &CardDefinitionDSL, back: &CardDefinitionDSL) -> CardDefinitionDSL {
    let mut out = front.clone();
    let mut b = back.faces[0].clone();
    b.face_kind = FaceKind::Back;
    out.layout = LayoutBehavior::DfcModal;
    out.faces.push(b);
    out.seal().unwrap()
}

fn entry(id: &str, ops: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "ENTERS", "affected": itself()}, "replaceWith": ops})
}
fn set_tapped() -> Value {
    json!({"op": "MODIFY_EVENT", "set": {"tapped": true}})
}
fn tapped_rule() -> Value {
    entry("in", json!([set_tapped()]))
}
fn counter_rule() -> Value {
    entry(
        "with",
        json!([{"op": "MODIFY_EVENT", "set": {"counterKind": "charge", "counterCount": 2}}]),
    )
}
fn chooser_rule() -> Value {
    entry(
        "chooser",
        json!([{"op": "CHOOSE", "choice": {"chooser": you(), "kind": "CREATURE_TYPE"},
            "store": "chosenType"}]),
    )
}

#[derive(Clone, Copy, Debug)]
enum Rule {
    Plain,
    Tapped,
    Counters,
}

impl Rule {
    fn abilities(self) -> Value {
        match self {
            Rule::Plain => json!([]),
            Rule::Tapped => json!([tapped_rule()]),
            Rule::Counters => json!([counter_rule()]),
        }
    }
    fn expected(self) -> (bool, i64) {
        match self {
            Rule::Plain => (false, 0),
            Rule::Tapped => (true, 0),
            Rule::Counters => (false, 2),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The match.

/// How the questions of an entry are answered.
#[derive(Clone, Copy, Debug)]
struct Policy {
    /// The answer to a yes or no question.
    yes: bool,
    /// Which value of an option question, counted from the first.
    option: u64,
}
const YES: Policy = Policy {
    yes: true,
    option: 0,
};
const NO: Policy = Policy {
    yes: false,
    option: 0,
};
fn option(n: u64) -> Policy {
    Policy {
        yes: true,
        option: n,
    }
}

/// Every object selection takes as many as it may.
fn answer(q: &PendingChoiceRequest, p: Policy) -> R {
    match &q.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => {
            let max = usize::try_from(q.max).unwrap_or(usize::MAX);
            R::SubmitObjectSelection {
                objects: candidates.iter().copied().take(max).collect(),
            }
        }
        ChoicePayload::ChooseOptionOrValue { allowed, .. } => R::SubmitChoiceValue {
            value: match allowed {
                AllowedValues::Range => {
                    let n = i64::try_from(q.min + p.option).unwrap();
                    ChoiceValue::Number(n.min(i64::try_from(q.max).unwrap()))
                }
                AllowedValues::Texts(all) => {
                    let i = usize::try_from(p.option).unwrap().min(all.len() - 1);
                    ChoiceValue::Text(all[i].clone())
                }
            },
        },
        _ => reply(q, p.yes),
    }
}

/// Registers the cards and arranges player 1's first main phase; the definitions must be good.
#[track_caller]
fn match_of(cards: &[CardDefinitionDSL]) -> Live {
    let (engine, faults) = register(cards);
    assert_eq!(faults, Vec::<String>::new(), "registration");
    seated(engine, 2, 20)
}

/// Who was asked what, and by which rule.
fn asked(q: &PendingChoiceRequest) -> String {
    format!("{:?} {} {:?}", q.chooser, q.reason.cr, q.payload)
}

/// Puts the land into player 1's hand.
fn draw_land(l: &mut Live) -> ObjectId {
    in_hand(&mut l.t, LAND)
}

/// Takes the offered land play of the face `face_index` (CR 712.9).
#[track_caller]
fn take_face(l: &mut Live, it: ObjectId, face_index: u32) {
    let play = actions(&l.t).into_iter().find(
        |a| matches!(a, R::PlayLand { object, face_index: f } if *object == it && *f == face_index),
    );
    let play = play.unwrap_or_else(|| panic!("face {face_index}: {:?}", actions(&l.t)));
    l.send(play);
}

/// Answers until player 1 has priority with an empty stack; gives the questions.
#[track_caller]
fn settle_entry(l: &mut Live, p: Policy) -> Vec<String> {
    let mut all = vec![];
    for _ in 0..40 {
        if has_priority(&l.t) {
            if stack(&l.t) == 0 {
                return all;
            }
            l.send(R::PassPriority);
        } else {
            let q = l.t.request();
            all.push(asked(&q));
            l.send(answer(&q, p));
        }
    }
    panic!("endless questions: {all:?}");
}

/// What the entry left behind.
#[derive(Debug, PartialEq)]
struct Entered {
    status: Value,
    counters: Value,
    characteristics: Value,
    designations: Value,
    questions: Vec<String>,
    day_night: Value,
    life: (i64, i64),
    /// Other permanents and graveyard cards: what a devouring entry takes.
    others: (usize, usize),
}

impl Entered {
    fn tapped(&self) -> bool {
        self.status["tapped"] == true
    }
    fn count(&self, kind: &str) -> i64 {
        self.counters[kind].as_i64().unwrap_or(0)
    }
    fn all_counters(&self) -> i64 {
        self.counters
            .as_object()
            .map_or(0, |m| m.values().filter_map(Value::as_i64).sum())
    }
}

/// The members are null if the land is gone again (a Saga after its final chapter).
fn snapshot(l: &Live, questions: Vec<String>) -> Entered {
    let on_field = l.t.objects("battlefield", LAND);
    let o = on_field.first().cloned().unwrap_or_default();
    let v = l.t.view();
    Entered {
        status: o["status"].clone(),
        counters: o["counters"].clone(),
        characteristics: o["evaluatedCharacteristics"].clone(),
        designations: o["designations"].clone(),
        questions,
        day_night: v["turnInfo"]["dayNight"].clone(),
        life: l.life(),
        others: (
            v["zones"]["battlefield"].as_array().unwrap().len(),
            l.t.objects("graveyards", FODDER).len(),
        ),
    }
}

type Setup = fn(&mut Live);
fn no_setup(_: &mut Live) {}

/// Plays `face_index` of the card `LAND` of `cards` after `setup`.
#[track_caller]
fn play_after(cards: &[CardDefinitionDSL], setup: Setup, face_index: u32, p: Policy) -> Entered {
    let mut l = match_of(cards);
    setup(&mut l);
    let it = draw_land(&mut l);
    take_face(&mut l, it, face_index);
    let questions = settle_entry(&mut l, p);
    snapshot(&l, questions)
}
#[track_caller]
fn play(land: CardDefinitionDSL, face_index: u32) -> Entered {
    play_after(&[land], no_setup, face_index, YES)
}

// ---------------------------------------------------------------------------------------------
// 1. The table.

/// REQ-OBJ-002, REQ-EVENT-001; CR 712.9, 712.6e, 614.12, 614.1c, 614.1d: whichever face of two
/// land faces is played, its entry rules apply and the other face's do not.
#[test]
fn req_obj_002_the_played_land_face_supplies_the_entry_rules() {
    use Rule::{Counters, Plain, Tapped};
    let rows = [
        (Plain, Tapped),
        (Tapped, Plain),
        (Plain, Counters),
        (Counters, Plain),
        (Tapped, Counters),
    ];
    let cases = rows.into_iter().flat_map(|(front, back)| {
        [(1_u32, back), (0, front)].map(|(f, expected)| {
            (
                format!("{front:?} / {back:?}, face {f}"),
                (front, back, f, expected),
            )
        })
    });
    each_case(cases, |(front, back, f, expected)| {
        let land = modal(
            &face(FRONT, &["Land"], &["Gate"], front.abilities()),
            &face(BACK, &["Land"], &["Cave"], back.abilities()),
        );
        let got = play(land, f);
        assert_eq!((got.tapped(), got.count("charge")), expected.expected());
    });
}

// ---------------------------------------------------------------------------------------------
// 2. Single-faced lands and spell // land cards.

/// REQ-OBJ-002, REQ-EVENT-001; CR 614.1c, 614.1d: a single-faced land keeps its entry rules.
#[test]
fn req_obj_002_a_single_faced_land_is_unchanged() {
    for rule in [Rule::Plain, Rule::Tapped, Rule::Counters] {
        let got = play(face(BACK, &["Land"], &["Cave"], rule.abilities()), 0);
        assert_eq!(
            (got.tapped(), got.count("charge")),
            rule.expected(),
            "{rule:?}"
        );
    }
}

/// REQ-OBJ-002, REQ-EVENT-001; CR 712.9, 712.6e: a spell // land card played as its land face has
/// the land face's entry rules, and none of the spell face's.
#[test]
fn req_obj_002_a_spell_land_card_played_as_its_land_face() {
    let spell = face(
        FRONT,
        &["Sorcery"],
        &[],
        json!([{"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}]),
    );
    let creature = face(FRONT, &["Creature"], &["Golem"], json!([counter_rule()]));
    let mut costly = creature.clone();
    costly.faces[0].mana_cost = Some(ManaCostDSL::parse("{9}").unwrap());
    let costly = costly.seal().unwrap();
    for (name, front) in [("sorcery", spell), ("creature with counters", costly)] {
        for rule in [Rule::Plain, Rule::Tapped, Rule::Counters] {
            let back = face(BACK, &["Land"], &["Cave"], rule.abilities());
            let got = play(modal(&front, &back), 1);
            assert_eq!(
                (got.tapped(), got.count("charge")),
                rule.expected(),
                "{name} // {rule:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Generated entry keywords.

fn kw(name: &str, params: Value) -> Value {
    keyword("kw", name, params)
}

const CREATURE_LAND: &[&str] = &["Creature", "Land"];

/// One generated keyword on a land.
struct Kw {
    name: &'static str,
    params: Value,
    types: &'static [&'static str],
    subtypes: &'static [&'static str],
    more: Vec<Value>,
    setup: Setup,
    policies: Vec<Policy>,
    /// Whether the keyword visibly changes a land's entry with the first policy.
    visible: bool,
}

fn on_land(name: &'static str, params: Value) -> Kw {
    Kw {
        name,
        params,
        types: CREATURE_LAND,
        subtypes: &["Elf"],
        more: vec![],
        setup: no_setup,
        policies: vec![YES],
        visible: true,
    }
}

fn ping_foe(l: &mut Live) {
    l.play(PING);
}
fn a_creature_to_devour(l: &mut Live) {
    field(&mut l.t, FODDER);
}
fn creature_cards_in_hand(l: &mut Live) {
    in_hand(&mut l.t, ELF);
    in_hand(&mut l.t, GOLEM);
}

fn chapters(n: u64) -> Vec<Value> {
    (1..=n)
        .map(|n| {
            json!({"kind": "TRIGGERED", "abilityId": format!("c{n}"),
                "trigger": {"mode": "EVENT", "event": {"kind": "COUNTERS_PUT",
                    "subject": itself(), "filters": {"chapter": n}}},
                "effect": [gain(i64::try_from(n).unwrap())]})
        })
        .collect()
}

/// The keywords of the brief.
fn keywords() -> Vec<Kw> {
    let n = json!({"n": 2});
    let mut read_ahead = on_land("READ_AHEAD", Value::Null);
    read_ahead.types = &["Enchantment", "Land"];
    read_ahead.subtypes = &["Saga"];
    read_ahead.more = chapters(3);
    read_ahead.policies = vec![option(0), option(1), option(2)];
    vec![
        on_land("MODULAR", n.clone()),
        on_land("FADING", n.clone()),
        on_land("VANISHING", n.clone()),
        on_land("GRAFT", n.clone()),
        Kw {
            setup: ping_foe,
            ..on_land("BLOODTHIRST", n.clone())
        },
        // No mana is spent to play a land: nothing to see, only the comparison counts.
        Kw {
            visible: false,
            ..on_land("SUNBURST", Value::Null)
        },
        Kw {
            policies: vec![YES, NO],
            ..on_land("UNLEASH", Value::Null)
        },
        Kw {
            setup: creature_cards_in_hand,
            ..on_land("AMPLIFY", n.clone())
        },
        Kw {
            setup: a_creature_to_devour,
            ..on_land("DEVOUR", n.clone())
        },
        Kw {
            policies: vec![YES, NO],
            ..on_land("TRIBUTE", n.clone())
        },
        Kw {
            policies: vec![option(0), option(1), NO],
            ..on_land("RIOT", Value::Null)
        },
        // A land has no X.
        Kw {
            visible: false,
            ..on_land("RAVENOUS", Value::Null)
        },
        read_ahead,
        // The keyword expands to no ability.
        Kw {
            visible: false,
            ..on_land("REMADE", Value::Null)
        },
        on_land("DAYBOUND_AND_NIGHTBOUND", Value::Null),
    ]
}

impl Kw {
    fn abilities(&self) -> Value {
        let mut all = vec![kw(self.name, self.params.clone())];
        all.extend(self.more.clone());
        json!(all)
    }
    fn keyword_face(&self, name: &str) -> CardDefinitionDSL {
        face(name, self.types, self.subtypes, self.abilities())
    }
    /// The face without the keyword.
    fn bare_face(&self, name: &str) -> CardDefinitionDSL {
        face(name, self.types, self.subtypes, json!(self.more))
    }
    /// The card under test and every card the setups use.
    fn cards(&self, land: CardDefinitionDSL) -> Vec<CardDefinitionDSL> {
        vec![
            land,
            card(FODDER, "Creature", &[], "{0}", json!([])),
            card(ELF, "Creature", &["Elf"], "{9}", json!([])),
            card(GOLEM, "Creature", &["Golem"], "{9}", json!([])),
            ritual(PING, json!([damage(foes(), lit(1))])),
        ]
    }
    fn play(&self, land: CardDefinitionDSL, face_index: u32, p: Policy) -> Entered {
        play_after(&self.cards(land), self.setup, face_index, p)
    }
}

/// A front face of another card type and subtype than any back face here.
fn other_front(abilities: Value) -> CardDefinitionDSL {
    face(
        FRONT,
        &["Artifact", "Creature", "Land"],
        &["Golem"],
        abilities,
    )
}

/// REQ-EVENT-001, REQ-OBJ-002; CR 712.9, 712.6e, 614.12: a back-face land with a generated entry
/// keyword enters as the single-faced land with the identical face does.
#[test]
fn req_event_001_a_back_face_keyword_enters_as_on_a_single_faced_land() {
    let cases = keywords().into_iter().map(|k| (k.name.to_owned(), k));
    each_case(cases, |k| {
        let mut bare = k.cards(k.bare_face(BACK));
        let bare_land = bare.remove(0);
        for (i, p) in k.policies.iter().enumerate() {
            let oracle = k.play(k.keyword_face(BACK), 0, *p);
            let got = k.play(modal(&other_front(json!([])), &k.keyword_face(BACK)), 1, *p);
            assert_eq!(got, oracle, "{p:?}");
            if i == 0 && k.visible {
                // The oracle is not vacuous: the keyword shows.
                let without = k.play(bare_land.clone(), 0, *p);
                assert!(
                    (
                        &oracle.status,
                        &oracle.counters,
                        &oracle.day_night,
                        &oracle.questions
                    ) != (
                        &without.status,
                        &without.counters,
                        &without.day_night,
                        &without.questions
                    ),
                    "nothing to see: {oracle:?}"
                );
            }
        }
    });
}

/// REQ-EVENT-001, REQ-OBJ-002; CR 712.9, 712.6a, 712.6e: the same keyword on the front face does
/// not apply when the plain back face is played.
#[test]
fn req_event_001_a_front_face_keyword_does_not_reach_the_back_face() {
    let cases = keywords().into_iter().map(|k| (k.name.to_owned(), k));
    each_case(cases, |k| {
        let mut front_types = vec!["Artifact"];
        front_types.extend(k.types);
        let creature = k.types.contains(&"Creature");
        let mut front_subtypes = vec![if creature { "Golem" } else { "Gate" }];
        front_subtypes.extend(k.subtypes);
        let front = face(FRONT, &front_types, &front_subtypes, k.abilities());
        let back = face(BACK, &["Land"], &["Cave"], json!([]));
        for p in &k.policies {
            let oracle = k.play(back.clone(), 0, *p);
            let got = k.play(modal(&front, &back), 1, *p);
            assert_eq!(got, oracle, "{p:?}");
            assert!(!got.tapped() && got.all_counters() == 0, "{got:?}");
            assert!(got.questions.is_empty(), "{got:?}");
        }
    });
}

/// REQ-EVENT-001; CR 702.155b, 715.3b, 715.2d: read ahead on a played back face offers the back
/// face's chapter numbers, not the front's.
#[test]
fn req_event_001_read_ahead_counts_the_chapters_of_the_played_face() {
    let saga = |name: &str, n: u64| {
        let mut all = vec![kw("READ_AHEAD", Value::Null)];
        all.extend(chapters(n));
        face(name, &["Enchantment", "Land"], &["Saga"], json!(all))
    };
    for (front, back, f) in [(5, 3, 1_u32), (2, 4, 1), (5, 3, 0)] {
        let mut l = match_of(&[modal(&saga(FRONT, front), &saga(BACK, back))]);
        let it = draw_land(&mut l);
        take_face(&mut l, it, f);
        let q = l.t.request();
        assert_eq!(q.choice_type, ChoiceType::ChooseOptionOrValue, "{q:?}");
        let last = if f == 0 { front } else { back };
        assert_eq!(
            (q.min, q.max),
            (1, u64::from(u32::try_from(last).unwrap())),
            "{f}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 4. Conditions, optional rules and choices.

/// "This enters tapped if you control no artifact" (`wanted` = 0) or "... exactly one".
fn conditional(wanted: i64) -> Value {
    let mut r = tapped_rule();
    r["condition"] = json!({"pred": "COMPARE", "cmp": "EQ",
        "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "pred": "HAS_CARD_TYPE",
            "value": {"name": "Artifact"}}},
        "rhs": lit(wanted)});
    r
}

fn plain_front() -> CardDefinitionDSL {
    face(FRONT, &["Land"], &["Gate"], json!([]))
}

/// REQ-EVENT-001, REQ-OBJ-002; CR 614.12, 614.1d: the condition of the back face's entry rule is
/// read, true and false, and the front face's condition is not.
#[test]
fn req_event_001_entry_conditions_of_the_back_face() {
    // The board has no artifact: the first condition holds, the second does not.
    for (wanted, tapped) in [(0, true), (1, false)] {
        let back = face(BACK, &["Land"], &["Cave"], json!([conditional(wanted)]));
        let got = play(modal(&plain_front(), &back), 1);
        assert_eq!(got.tapped(), tapped, "back, {wanted}");
        let front = face(FRONT, &["Land"], &["Gate"], json!([conditional(wanted)]));
        let back = face(BACK, &["Land"], &["Cave"], json!([]));
        let got = play(modal(&front, &back), 1);
        assert!(!got.tapped(), "front, {wanted}");
    }
}

/// REQ-EVENT-001, REQ-OBJ-002; CR 614.12, 614.12a, 614.1d: an optional entry rule of the back
/// face is offered, and accepting or declining it decides.
#[test]
fn req_event_001_an_optional_entry_rule_of_the_back_face() {
    let mut may_tap = tapped_rule();
    may_tap["optional"] = json!(true);
    let optional = face(BACK, &["Land"], &["Cave"], json!([may_tap]));
    for p in [YES, NO] {
        let got = play_after(&[modal(&plain_front(), &optional)], no_setup, 1, p);
        assert_eq!(got.questions.len(), 1, "{got:?}");
        assert_eq!(got.tapped(), p.yes);
        let oracle = play_after(std::slice::from_ref(&optional), no_setup, 0, p);
        assert_eq!(got, oracle);
    }
}

/// REQ-EVENT-001, REQ-OBJ-002; CR 614.12a: the as-enters choice of the back face is asked; the
/// front face's is not.
#[test]
fn req_event_001_an_as_enters_choice_of_the_back_face() {
    let choosing = face(BACK, &["Land"], &["Cave"], json!([chooser_rule()]));
    let oracle = play(choosing.clone(), 0);
    assert_eq!(oracle.questions.len(), 1, "{oracle:?}");
    assert_eq!(play(modal(&plain_front(), &choosing), 1), oracle);
    let front = face(FRONT, &["Land"], &["Gate"], json!([chooser_rule()]));
    let back = face(BACK, &["Land"], &["Cave"], json!([]));
    let got = play(modal(&front, &back), 1);
    assert_eq!(got.questions, Vec::<String>::new());
}

// ---------------------------------------------------------------------------------------------
// 5. Another permanent's rules.

/// "Permanents matching `affected` enter tapped."
fn watcher(affected: Value) -> CardDefinitionDSL {
    card(
        WATCHER,
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind": "REPLACEMENT", "abilityId": "w", "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "ENTERS", "affected": affected}, "replaceWith": [set_tapped()]}]),
    )
}
fn a_watcher(l: &mut Live) {
    field(&mut l.t, WATCHER);
}

/// REQ-EVENT-001; CR 614.12, 712.6e: another permanent's entry rule applies to the played back
/// face, judged by the back face's characteristics.
#[test]
fn req_event_001_another_permanents_entry_rule_reads_the_back_face() {
    let has = |pred: &str, word: &str| json!({"zones": ["BATTLEFIELD"], "pred": pred, "value": {"name": word}});
    let front = face(FRONT, &["Artifact", "Land"], &["Gate"], json!([]));
    let back = face(
        BACK,
        &["Creature", "Land"],
        &["Elf"],
        json!([counter_rule()]),
    );
    let cases = [
        (has("HAS_CARD_TYPE", "Land"), true),
        (has("HAS_SUBTYPE", "Elf"), true),
        (has("HAS_CARD_TYPE", "Creature"), true),
        (has("HAS_SUBTYPE", "Gate"), false),
        (has("HAS_CARD_TYPE", "Artifact"), false),
    ];
    for (affected, tapped) in cases {
        let cards = [modal(&front, &back), watcher(affected.clone())];
        let got = play_after(&cards, a_watcher, 1, YES);
        assert_eq!(got.tapped(), tapped, "{affected}");
        assert_eq!(got.count("charge"), 2, "{affected}: its own rule too");
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Registration.

/// Entry rules that cannot be carried out: a counter number that is read from nothing, and a
/// choice whose values cannot be listed.
fn broken_rules() -> Vec<(&'static str, Value)> {
    vec![
        (
            "count",
            entry(
                "in",
                json!([{"op": "MODIFY_EVENT",
                    "set": {"counterKind": "charge", "counterCountFrom": "NOPE"}}]),
            ),
        ),
        (
            "choice",
            entry(
                "chooser",
                json!([{"op": "CHOOSE", "store": "k",
                    "choice": {"chooser": you(), "kind": "YES_NO"}}]),
            ),
        ),
    ]
}

/// REQ-ING-008, REQ-ING-010: a broken entry rule is refused on a single-faced land, on the front
/// face and on the back face alike; two good faces, and a good face on the back, are accepted.
#[test]
fn req_ing_008_and_010_broken_entry_rules_are_refused_on_either_face() {
    let land = |name: &str, rule: Value| face(name, &["Land"], &["Cave"], json!([rule]));
    let good = || land(FRONT, tapped_rule());
    let faults = |d: CardDefinitionDSL| register(&[d]).1;
    each_case(
        broken_rules().into_iter().map(|(n, r)| (n.to_owned(), r)),
        |rule| {
            assert!(!faults(land(BACK, rule.clone())).is_empty(), "single-faced");
            let front = modal(&land(FRONT, rule.clone()), &land(BACK, tapped_rule()));
            assert!(!faults(front).is_empty(), "front face");
            let back = modal(&good(), &land(BACK, rule));
            assert!(!faults(back).is_empty(), "back face");
        },
    );
    for rule in [
        tapped_rule(),
        counter_rule(),
        chooser_rule(),
        conditional(0),
    ] {
        let both = modal(&good(), &land(BACK, rule.clone()));
        assert_eq!(faults(both), Vec::<String>::new(), "{rule}");
        assert_eq!(
            faults(land(BACK, rule.clone())),
            Vec::<String>::new(),
            "{rule}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 7. Save, restore and determinism.

/// Plays the back face up to its first question or priority.
fn begun(rules: Value) -> Live {
    let back = face(BACK, &["Land"], &["Cave"], rules);
    let mut l = match_of(&[modal(&plain_front(), &back)]);
    let it = draw_land(&mut l);
    take_face(&mut l, it, 1);
    l
}

#[track_caller]
fn same_state(a: &Live, b: &Live) {
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.t.view(), b.t.view());
    assert_eq!(a.t.request(), b.t.request());
}

/// REQ-CORE-001, REQ-OBJ-002; CR 712.6e: a back-face play survives save and restore, also while
/// an entry choice is pending, and the same seed and answers give the same hash twice.
#[test]
fn req_core_001_a_back_face_play_survives_save_restore_and_repeats() {
    let rules = || json!([chooser_rule(), counter_rule(), tapped_rule()]);
    let mut a = begun(rules());
    assert!(!has_priority(&a.t), "an entry choice is pending");
    let mut b = a.restored();
    same_state(&a, &b);
    let qa = settle_entry(&mut a, option(1));
    let qb = settle_entry(&mut b, option(1));
    assert_eq!(qa, qb);
    same_state(&a, &b);
    let got = snapshot(&a, qa);
    assert!(got.tapped() && got.count("charge") == 2, "{got:?}");
    same_state(&a, &a.restored());

    let mut c = begun(rules());
    settle_entry(&mut c, option(1));
    same_state(&a, &c);
}
