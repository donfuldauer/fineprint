// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A printed replacement ability with a limited number of uses (`shield`) is refused at
//! registration, does nothing in a match that lets the card in, and has no part in loop
//! detection. Limited replacements that don't come from a printed ability are as before
//! (REQ-ING-007, REQ-ING-008, REQ-DSL-009, REQ-LOOP-001; issue #451; CR 604.2, 614.3).
//! Black-box: public engine API and DSL JSON only; synthetic cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::api::{GameOver, GameOverReason};
use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::mana::ManaCostDSL;
use support::*;

/// Ids that occur in a fault only when it names them.
const OWN: &str = "zq_own";
const INNER: &str = "zq_inner";
const BODY: &str = "test.body";
const HIT: &str = "test.hit";
const DRAW: &str = "test.draw";
const HOLDER: &str = "test.holder";
const REASON: &str = "a printed replacement can't have a limited number of uses";

// ---------------------------------------------------------------------------------------------
// Abilities.

/// Every form of the member.
fn shields() -> [Value; 5] {
    [
        json!({"uses": 1}),
        json!({"uses": 2}),
        json!({"uses": 40}),
        json!({"uses": "COUNTER_BACKED"}),
        json!({"uses": "COUNTER_BACKED", "counterKind": "charge"}),
    ]
}
fn with_shield(ability: &Value, shield: &Value) -> Value {
    let mut a = ability.clone();
    a["shield"] = shield.clone();
    a
}
fn instead(instructions: Value) -> Value {
    json!([{"op": "INSTEAD", "instructions": instructions}])
}
fn skip() -> Value {
    json!([{"op": "SKIP"}])
}
fn set(fields: Value) -> Value {
    json!([{"op": "MODIFY_EVENT", "set": fields}])
}
/// "If you would draw a card, gain 1 life instead."
fn no_draws(id: &str) -> Value {
    replacing(id, "DRAWN", you(), instead(json!([gain(1)])))
}
/// "If this would be put into a graveyard, `instructions` instead."
fn stays(id: &str, instructions: Value) -> Value {
    let mut r = replacing(id, "ZONE_CHANGE", itself(), instead(instructions));
    r["match"]["filters"] = json!({"from": "ANY", "to": "GRAVEYARD"});
    r
}
/// "This enters `ops`."
fn self_entry(id: &str, ops: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "ENTERS", "affected": itself()}, "replaceWith": ops})
}
/// "This enters with two charge counters."
fn charged(id: &str) -> Value {
    self_entry(id, set(json!({"counterKind": "charge", "counterCount": 2})))
}
/// "`affected` enter `ops`."
fn entry_of(id: &str, affected: Value, ops: Value) -> Value {
    replacing(id, "ENTERS", affected, ops)
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn life() -> Value {
    json!({"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}})
}
fn life_below(n: i64) -> Value {
    json!({"pred": "COMPARE", "cmp": "LT", "lhs": life(), "rhs": lit(n)})
}
/// Replacement abilities of many forms, each accepted without a `shield`.
fn forms(id: &str) -> Vec<(&'static str, Value)> {
    let mut while_low = no_draws(id);
    while_low["condition"] = life_below(50);
    let mut optional = no_draws(id);
    optional["optional"] = json!(true);
    let mut own = charged(id);
    own["isSelfReplacement"] = json!(true);
    vec![
        ("draw", no_draws(id)),
        ("skip a draw", replacing(id, "DRAWN", you(), skip())),
        ("graveyard", stays(id, json!([gain(1)]))),
        ("conditional", while_low),
        ("optional", optional),
        ("own entry", charged(id)),
        ("self-replacement", own),
        (
            "entry of others",
            entry_of(
                id,
                of_type("Creature"),
                set(json!({"counterKind": "charge", "counterCount": 1})),
            ),
        ),
        (
            "counters",
            replacing(id, "COUNTERS_PUT", anything(), set(json!({"multiply": 2}))),
        ),
    ]
}

// ---------------------------------------------------------------------------------------------
// Places of an ability.

fn static_grant(modification: Value) -> Value {
    fixed(
        OWN,
        json!([{"type": "CHAR", "layer": "6", "affected": creatures(),
            "modification": modification}]),
    )
}
fn adds(ability: &Value) -> Value {
    json!({"op": "ADD_ABILITY", "ability": ability})
}
fn grant(ability: &Value) -> Value {
    change("6", creatures(), adds(ability))
}
fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})
}
fn act(id: &str, effect: Value) -> Value {
    activated(id, json!([mana("{0}")]), effect)
}
fn on_entering(id: &str, effect: Value) -> Value {
    triggered(id, json!({"kind": "ENTERS", "subject": itself()}), effect)
}
type Around = fn(&Value) -> Value;
/// Every way in which an ability with the id [`OWN`] holds another one.
const AROUND: [(&str, Around); 13] = [
    ("static", |a| static_grant(adds(a))),
    ("static, one of several", |a| {
        static_grant(
            json!({"op": "ADD_ABILITIES", "abilities": [act("zq_plain", json!([gain(1)])), a]}),
        )
    }),
    ("spell", |a| spell(json!([grant(a)]))),
    ("activated", |a| act(OWN, json!([grant(a)]))),
    ("triggered", |a| {
        on_entering(OWN, json!([gain(1), grant(a)]))
    }),
    ("replacement", |a| {
        replacing(OWN, "DRAWN", you(), instead(json!([grant(a)])))
    }),
    ("mode", |a| {
        let mut s = spell(json!([]));
        s["modes"] = json!({"min": 1, "max": 1, "modes": [
            {"id": "zq_a", "effect": [gain(1)]}, {"id": "zq_b", "effect": [grant(a)]}]});
        s
    }),
    ("branch not taken", |a| {
        spell(json!([{"op": "IF", "cond": always(false), "then": [grant(a)]}]))
    }),
    ("else not taken", |a| {
        spell(json!([{"op": "IF", "cond": always(true), "then": [gain(1)], "else": [grant(a)]}]))
    }),
    ("delayed", |a| {
        act(
            OWN,
            json!([{"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [grant(a)],
                "trigger": {"mode": "EVENT",
                    "event": {"kind": "ENTERS", "subject": of_type("Artifact")}}}]),
        )
    }),
    ("reflexive", |a| {
        act(
            OWN,
            json!([{"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain(1)], "effect": [grant(a)]}]),
        )
    }),
    ("granted twice", |a| {
        static_grant(adds(&on_entering("zq_middle", json!([grant(a)]))))
    }),
    ("keyword parameter", |a| {
        keyword(OWN, "BACKUP", json!({"n": 1, "ability": a}))
    }),
];

/// A card with these abilities; the first decides its card type.
fn built(abilities: Value) -> CardDefinitionDSL {
    let kind = match abilities[0]["kind"].as_str() {
        Some("SPELL") => "Sorcery",
        Some("KEYWORD") => "Creature",
        _ => "Artifact",
    };
    card(THING, kind, &[], "{0}", abilities)
}
/// An artifact with these abilities on its second face. `functionsIn` names the zones in which
/// the front face has the ability, so it is left to its default.
fn second_face(kind: FaceKind, layout: LayoutBehavior, abilities: Value) -> CardDefinitionDSL {
    let mut abilities = abilities;
    for a in abilities.as_array_mut().unwrap() {
        a.as_object_mut().unwrap().remove("functionsIn");
    }
    let mut d = thing(json!([]));
    let mut back = d.faces[0].clone();
    back.face_kind = kind;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities = serde_json::from_value(abilities).unwrap();
    d.faces.push(back);
    d.layout = layout;
    d.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// 1. Registration.

fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, faults) = register(std::slice::from_ref(d));
    let status = engine.card_definition(&d.card_def_id).unwrap();
    (status.support_status, faults)
}
#[track_caller]
fn accepted(d: &CardDefinitionDSL) {
    assert_eq!(judged(d), (SupportStatus::AutoParsed, vec![]));
}
fn fault(id: &str) -> String {
    format!("REPLACEMENT ability {id}: {REASON}")
}
/// UNSUPPORTED, with one fault that contains every one of `parts`.
#[track_caller]
fn refused(d: &CardDefinitionDSL, parts: &[&str]) {
    let (status, faults) = judged(d);
    assert!(
        status == SupportStatus::Unsupported
            && faults.iter().any(|f| parts.iter().all(|p| f.contains(p))),
        "wanted UNSUPPORTED and {parts:?}, got {status:?} {faults:?}"
    );
}
/// Overrides `old` with `change`. Gives the reason of a refusal, which changes nothing.
#[track_caller]
fn overridden(old: &CardDefinitionDSL, change: Change) -> Result<(), String> {
    let (mut engine, _) = register(std::slice::from_ref(old));
    let before = engine.card_definition(&old.card_def_id).cloned().unwrap();
    let faults = json!(engine.get_card_support_report());
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: old.card_def_id.clone(),
        rules_text_hash: old.source.rules_text_hash.clone(),
        override_source: None,
        change,
        tests: vec![],
    }]);
    let count = (report.accepted.len(), report.rejected.len());
    if count == (1, 0) {
        return Ok(());
    }
    assert_eq!(count, (0, 1), "{report:?}");
    assert_eq!(engine.card_definition(&old.card_def_id), Some(&before));
    assert_eq!(json!(engine.get_card_support_report()), faults);
    Err(report.rejected[0].reason.to_string())
}
fn whole(d: &CardDefinitionDSL) -> Change {
    Change::Definition(Box::new(d.clone()))
}
/// `good` is accepted, also as an override; `bad` has a fault with all `parts` and is refused as
/// an override of `good`, for that reason.
#[track_caller]
fn only_bad(good: &CardDefinitionDSL, bad: &CardDefinitionDSL, parts: &[&str]) {
    accepted(good);
    assert_eq!(overridden(good, whole(good)), Ok(()), "the control");
    refused(bad, parts);
    let why = overridden(good, whole(bad)).expect_err("the override is accepted");
    assert!(why.contains(REASON), "refused for another reason: {why}");
}
/// `ability` without the member and with each form of it.
fn each_shield(ability: &Value, name: &str) -> Vec<(String, (Value, Value))> {
    let all = shields().map(|s| {
        let bad = with_shield(ability, &s);
        (format!("{name}, {s}"), (ability.clone(), bad))
    });
    all.to_vec()
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009 (CR 604.2, 614.3): a printed replacement of every form,
/// with every form of the member.
#[test]
fn req_ing_008_printed_shield_is_refused() {
    let cases = forms(OWN)
        .into_iter()
        .flat_map(|(name, a)| each_shield(&a, name));
    each_case(cases, |(good, bad)| {
        only_bad(&built(json!([good])), &built(json!([bad])), &[&fault(OWN)]);
    });
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009: an override of only the one ability is refused too.
#[test]
fn req_ing_007_override_of_one_ability_is_refused() {
    each_case(each_shield(&no_draws(OWN), "draw"), |(good, bad)| {
        let old = built(json!([good]));
        let one = |a: &Value| {
            let ability = serde_json::from_value(a.clone()).unwrap();
            Change::Ability(Selector::Id(OWN.into()), Box::new(ability))
        };
        assert_eq!(overridden(&old, one(&good)), Ok(()), "the control");
        let why = overridden(&old, one(&bad)).expect_err("accepted");
        assert!(why.contains(REASON), "{why}");
    });
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009: an override that takes the member away repairs the
/// definition.
#[test]
fn req_ing_007_override_without_the_member_is_accepted() {
    let good = built(json!([no_draws(OWN)]));
    for s in shields() {
        let bad = built(json!([with_shield(&no_draws(OWN), &s)]));
        assert_eq!(overridden(&bad, whole(&good)), Ok(()), "{s}");
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009: every face is checked.
#[test]
fn req_ing_008_shield_on_a_second_face_is_refused() {
    let faces = [
        (FaceKind::Back, LayoutBehavior::DfcNonmodal),
        (FaceKind::Back, LayoutBehavior::DfcModal),
    ];
    for (kind, layout) in faces {
        let on = |a: &Value| second_face(kind, layout, json!([a]));
        let cases = each_shield(&no_draws(OWN), &format!("{layout:?}"));
        each_case(cases, |(good, bad)| {
            only_bad(&on(&good), &on(&bad), &[&fault(OWN)]);
        });
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009: an ability within another one, wherever it stands. The
/// fault names both.
#[test]
fn req_ing_008_granted_shield_is_refused() {
    let mut cases = vec![];
    for (how, around) in AROUND {
        for (name, (good, bad)) in each_shield(&no_draws(INNER), how) {
            cases.push((name, (around(&good), around(&bad))));
        }
    }
    each_case(cases, |(good, bad)| {
        let (good, bad) = (built(json!([good])), built(json!([bad])));
        only_bad(&good, &bad, &[OWN, &fault(INNER)]);
    });
}

/// REQ-ING-008, REQ-DSL-009: a granted ability on a second face.
#[test]
fn req_ing_008_shield_granted_by_a_second_face_is_refused() {
    let on = |a: &Value| {
        let grants = static_grant(adds(a));
        second_face(FaceKind::Back, LayoutBehavior::DfcNonmodal, json!([grants]))
    };
    each_case(each_shield(&no_draws(INNER), "back"), |(good, bad)| {
        only_bad(&on(&good), &on(&bad), &[OWN, &fault(INNER)]);
    });
}

/// REQ-ING-008, REQ-DSL-009: the parameter of a keyword that is the printed ability itself.
#[test]
fn req_ing_008_shield_in_a_keyword_that_is_the_ability_is_refused() {
    let on = |a: &Value| built(json!([keyword(OWN, "SOLVED", json!({"ability": a}))]));
    each_case(each_shield(&no_draws(INNER), "solved"), |(good, bad)| {
        only_bad(&on(&good), &on(&bad), &[OWN, REASON]);
    });
}

/// REQ-ING-008, REQ-DSL-009: other abilities don't hide the faulty one, before or after it, and
/// no fault names them. Of two faulty abilities, the first is named.
#[test]
fn req_ing_008_the_fault_names_the_faulty_ability_of_several() {
    let bad = with_shield(&no_draws(OWN), &json!({"uses": 1}));
    let other = no_draws("zq_other");
    for abilities in [json!([bad, other]), json!([other, bad])] {
        let d = built(abilities);
        refused(&d, &[&fault(OWN)]);
        let (_, faults) = judged(&d);
        assert!(faults.iter().all(|f| !f.contains("zq_other")), "{faults:?}");
    }
    let second = with_shield(&other, &json!({"uses": "COUNTER_BACKED"}));
    refused(&built(json!([bad, second])), &[&fault(OWN)]);
    refused(&built(json!([second, bad])), &[&fault("zq_other")]);
}

/// REQ-ING-008, REQ-DSL-009: the abilities of an inline token are phrases; an ability with the
/// member in the place of one is not accepted, wherever the token is made.
#[test]
fn req_ing_008_inline_token_with_a_shield_is_refused() {
    let token = |a: Value| {
        json!({"op": "CREATE_TOKEN", "count": lit(1),
            "inline": {"cardTypes": ["Artifact"], "abilities": [a]}})
    };
    for s in shields() {
        let bad = with_shield(&no_draws(INNER), &s);
        for ability in [
            spell(json!([token(bad.clone())])),
            on_entering(OWN, json!([token(bad.clone())])),
        ] {
            refused(&built(json!([ability])), &[OWN]);
        }
    }
}

/// REQ-ING-008, REQ-DSL-009: what only looks like the member is no fault: shield counters in
/// every place, a prevention shield, and an event with a filter named "shield".
#[test]
fn req_ing_008_near_misses_are_accepted() {
    let on_counter = triggered(
        OWN,
        json!({"kind": "COUNTERS_PUT", "subject": itself(), "filters": {"kind": "shield"}}),
        json!([gain(1)]),
    );
    let guarded = self_entry(
        OWN,
        set(json!({"counterKind": "shield", "counterCount": 1})),
    );
    let mut more = replacing(OWN, "COUNTERS_PUT", anything(), set(json!({"multiply": 2})));
    more["match"]["filters"] = json!({"kind": "shield"});
    let mut held = no_draws(OWN);
    held["condition"] = json!({"pred": "COMPARE", "cmp": "GE", "rhs": lit(1),
        "lhs": {"ATTR": {"ref": "SELF", "attr": {"COUNTERS": "shield"}}}});
    // The members of an ability as the filters of an event, and as the parameters of a native.
    let alike = json!({"kind": "REPLACEMENT", "abilityId": INNER, "shield": 1});
    let filtered = triggered(
        OWN,
        json!({"kind": "COUNTERS_PUT", "subject": itself(), "filters": alike}),
        json!([gain(1)]),
    );
    let mut params = with_shield(&no_draws(INNER), &json!({"uses": 1}));
    params["mana"] = json!("{G}");
    let native = json!({"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
        "params": params});
    let cases = [
        ("filters of an event", filtered),
        ("parameters of a native", act(OWN, json!([native]))),
        ("counter event", on_counter),
        ("entry with a shield counter", guarded),
        ("more shield counters", more),
        ("while it has a shield counter", held),
        (
            "puts a shield counter",
            on_entering(OWN, json!([put_on_self("shield", lit(1))])),
        ),
        ("prevention", spell(json!([prevent_next(2)]))),
        ("the word as an id", no_draws("shield")),
        ("uses as an id", no_draws("COUNTER_BACKED")),
    ];
    each_case(cases.map(|(n, a)| (n.to_owned(), a)), |a| {
        accepted(&built(json!([a])));
    });
}

/// REQ-ING-008: `validateDeck` rejects a deck with the card under the default policy, and names
/// it; without the member the deck is valid.
#[test]
fn req_ing_008_a_deck_with_the_card_is_rejected() {
    let mut format = cfg().format;
    format.deck.min_main = 1;
    format.deck.max_copies = 100;
    format.deck.max_main = Some(100);
    format.card_policy.on_unsupported = PolicyAction::Reject;
    let valid = |a: Value| {
        let (engine, _) = register(&[built(json!([a]))]);
        let r = engine.validate_deck(&deck(&[(THING, 20)]), &format);
        assert!(r.valid || format!("{r:?}").contains(THING), "{r:?}");
        r.valid
    };
    assert!(valid(no_draws(OWN)));
    for s in shields() {
        assert!(!valid(with_shield(&no_draws(OWN), &s)), "{s}");
    }
}

// ---------------------------------------------------------------------------------------------
// 2. Play under Warn.

fn hand(l: &Live) -> usize {
    l.t.count("hands", FILLER)
}
fn set_counter(l: &mut Live, object: ObjectId, kind: &str, amount: i64) {
    let kind = kind.into();
    l.arrange(SandboxCommand::MutatePermanent {
        object,
        mutations: vec![PermanentMutation::SetCounter { kind, amount }],
    });
}
fn counters(l: &Live, id: &str, kind: &str) -> i64 {
    l.permanent(id)["counters"][kind].as_i64().unwrap_or(0)
}
#[track_caller]
fn no_faults(l: &Live) {
    assert_eq!(l.faults, Vec::<String>::new());
}
fn draws(n: i64) -> CardDefinitionDSL {
    ritual(DRAW, json!([draw(lit(n))]))
}

/// What three draws gave with `abilities` on an artifact with three charge and three shield
/// counters: life gained, cards drawn, counters left.
fn three_draws(abilities: Value, at_once: bool) -> (i64, usize, i64, i64) {
    let mut l = open(&[
        card(THING, "Artifact", &[], "{0}", abilities),
        draws(if at_once { 3 } else { 1 }),
    ]);
    l.play(THING);
    let it = found(&l.t, "battlefield", THING);
    set_counter(&mut l, it, "charge", 3);
    set_counter(&mut l, it, "shield", 3);
    let (life, cards) = (l.life().0, hand(&l));
    for _ in 0..if at_once { 1 } else { 3 } {
        l.play(DRAW);
    }
    no_faults(&l);
    let left = |kind| counters(&l, THING, kind);
    let seen = (
        l.life().0 - life,
        hand(&l) - cards,
        left("charge"),
        left("shield"),
    );
    l.goes_on();
    seen
}

/// REQ-ING-008 (CR 604.2): "gain 1 life instead" with the member: three draws are three ordinary
/// draws, no counter is removed and no fault is reported. Without it, no card is drawn.
#[test]
fn req_ing_008_three_draws_are_ordinary_draws() {
    let a = no_draws(OWN);
    for at_once in [false, true] {
        let control = three_draws(json!([a]), at_once);
        assert_eq!(control, (3, 0, 3, 3), "the control");
        let mut all = shields().to_vec();
        all.push(json!({"uses": "COUNTER_BACKED", "counterKind": "shield"}));
        for s in all {
            let got = three_draws(json!([with_shield(&a, &s)]), at_once);
            assert_eq!(got, (0, 3, 3, 3), "{s}");
        }
    }
}

/// REQ-ING-008: only the ability with the member is left out; the others of the same card work,
/// in either order.
#[test]
fn req_ing_008_the_other_abilities_of_the_card_work() {
    let first = with_shield(&no_draws(OWN), &json!({"uses": 1}));
    let mut five = no_draws("zq_other");
    five["replaceWith"] = instead(json!([gain(5)]));
    for all in [json!([first, five]), json!([five, first])] {
        assert_eq!(three_draws(all, false), (15, 0, 3, 3));
    }
}

/// REQ-ING-008: an optional replacement with the member asks nothing.
#[test]
fn req_ing_008_an_optional_replacement_is_not_offered() {
    let mut a = no_draws(OWN);
    a["optional"] = json!(true);
    let asked = |a: Value| {
        let mut l = open(&[thing(json!([a])), draws(1)]);
        l.play(THING);
        l.begin(DRAW);
        let asked = l.resolve().len();
        no_faults(&l);
        (asked, l.life().0)
    };
    assert_eq!(asked(a.clone()), (1, 21));
    for s in shields() {
        assert_eq!(asked(with_shield(&a, &s)), (0, 20), "{s}");
    }
}

/// REQ-ING-008 (CR 122.1): a doubler of counters with the member doubles nothing.
#[test]
fn req_ing_008_a_modification_does_nothing() {
    let twice = replacing(OWN, "COUNTERS_PUT", anything(), set(json!({"multiply": 2})));
    let put = |a: Value| {
        let mut l = open(&[
            thing(json!([a])),
            bear(BODY, json!([])),
            ritual(
                HIT,
                json!([{"op": "PUT_COUNTERS", "objects": creatures(), "kind": "charge",
                    "count": lit(3)}]),
            ),
        ]);
        for id in [THING, BODY, HIT] {
            l.play(id);
        }
        no_faults(&l);
        counters(&l, BODY, "charge")
    };
    assert_eq!(put(twice.clone()), 6);
    for s in shields() {
        assert_eq!(put(with_shield(&twice, &s)), 3, "{s}");
    }
}

/// REQ-ING-008, REQ-API-002: a match restored from a save goes on in the same way.
#[test]
fn req_ing_008_a_restored_match_draws_too() {
    for s in shields() {
        let mut l = open(&[thing(json!([with_shield(&no_draws(OWN), &s)])), draws(3)]);
        l.play(THING);
        l.begin(DRAW);
        let mut again = l.restored();
        let mut ends = [&mut l, &mut again].map(|l| {
            let cards = hand(l);
            l.resolve();
            no_faults(l);
            (l.life().0, hand(l) - cards, l.hash())
        });
        assert_eq!((ends[0].0, ends[0].1), (20, 3), "{s}");
        ends.sort();
        assert_eq!(ends[0], ends[1], "{s}");
    }
}

/// How the permanent under test comes to the battlefield.
#[derive(Clone, Copy, Debug)]
enum Way {
    Cast,
    Moved,
    Token,
    Copy,
}
/// The permanents of the definition `BODY` (or its copy) that entered by `way`, with whether a
/// question was asked meanwhile.
fn entered(way: Way, abilities: &Value) -> (Value, usize) {
    let mut body = card(BODY, "Artifact", &[], "{0}", abilities.clone());
    let effect = match way {
        Way::Cast => json!([gain(1)]),
        Way::Moved => json!([{"op": "MOVE", "toZone": "BATTLEFIELD", "objects": {
            "zones": ["GRAVEYARD"], "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}}]),
        Way::Token => json!([{"op": "CREATE_TOKEN", "tokenDef": BODY, "count": lit(1)}]),
        Way::Copy => json!([{"op": "CREATE_COPY_TOKEN", "of": of_type("Artifact")}]),
    };
    let mut maker = ritual(HIT, effect);
    if matches!(way, Way::Token) {
        body.layout = LayoutBehavior::Token;
        body = body.seal().unwrap();
        maker.related_tokens = Some(vec![BODY.into()]);
        maker = maker.seal().unwrap();
    }
    let mut l = open(&[body, maker]);
    let asked = match way {
        Way::Cast => {
            l.begin(BODY);
            l.resolve()
        }
        Way::Moved => {
            put(&mut l.t, BODY, ZoneId::Graveyard(P1), P1);
            l.begin(HIT);
            l.resolve()
        }
        Way::Token => {
            l.begin(HIT);
            l.resolve()
        }
        Way::Copy => {
            l.play(BODY);
            l.begin(HIT);
            l.resolve()
        }
    };
    no_faults(&l);
    let v = l.t.view();
    let all = v["zones"]["battlefield"].as_array().unwrap();
    assert_eq!(all.len(), if matches!(way, Way::Copy) { 2 } else { 1 });
    (all.last().unwrap().clone(), asked.len())
}

/// REQ-ING-008 (CR 604.2, 614.1c, 614.12): "this enters with two counters", "this enters tapped"
/// and "as this enters, choose a creature type" do nothing with the member, whether the permanent
/// is cast, moved, or created as a token or as a token copy.
#[test]
fn req_ing_008_own_entry_abilities_do_nothing() {
    let choose = json!([{"op": "CHOOSE", "store": "chosenType",
        "choice": {"chooser": you(), "kind": "CREATURE_TYPE"}}]);
    let entries = [
        charged(OWN),
        self_entry(OWN, set(json!({"tapped": true}))),
        self_entry(OWN, choose),
    ];
    let seen = |way, a: Value| {
        let (o, asked) = entered(way, &json!([a]));
        let charge = o["counters"]["charge"].as_i64().unwrap_or(0);
        (charge, o["status"]["tapped"] == true, asked)
    };
    let done = [(2, false, 0), (0, true, 0), (0, false, 1)];
    let mut cases = vec![];
    for way in [Way::Cast, Way::Moved, Way::Token, Way::Copy] {
        for (a, done) in entries.iter().zip(done) {
            cases.push((format!("{way:?} {done:?}"), (way, a.clone(), done)));
        }
    }
    each_case(cases, |(way, a, done)| {
        assert_eq!(seen(way, a.clone()), done, "the control");
        for s in shields() {
            assert_eq!(seen(way, with_shield(&a, &s)), (0, false, 0), "{s}");
        }
    });
}

/// REQ-ING-008, REQ-DSL-009 (CR 604.2, 614.1c): the entry ability of a land that is a second face
/// does nothing with the member.
#[test]
fn req_ing_008_entry_abilities_of_a_second_face_do_nothing() {
    let seen = |a: Value| {
        let mut d = second_face(FaceKind::Back, LayoutBehavior::DfcModal, json!([a]));
        d.faces[0].mana_cost = Some(ManaCostDSL::parse("{99}").unwrap());
        d.faces[1].card_types = vec!["Land".into()];
        let mut l = open(&[d.seal().unwrap()]);
        l.play(THING);
        no_faults(&l);
        assert_eq!(
            l.permanent(THING)["evaluatedCharacteristics"]["name"],
            "test.back"
        );
        counters(&l, THING, "charge")
    };
    assert_eq!(seen(charged(OWN)), 2, "the control");
    for s in shields() {
        assert_eq!(seen(with_shield(&charged(OWN), &s)), 0, "{s}");
    }
}

/// REQ-ING-008 (CR 614.1c, 614.12): the entry ability of another permanent does nothing with the
/// member, for a cast creature and for a token.
#[test]
fn req_ing_008_entry_abilities_for_others_do_nothing() {
    let a = entry_of(
        OWN,
        of_type("Creature"),
        set(json!({"counterKind": "charge", "counterCount": 1})),
    );
    let seen = |a: Value| {
        let mut l = open(&[
            thing(json!([a])),
            bear(BODY, json!([])),
            ritual(HIT, json!([bodies(lit(1))])),
        ]);
        for id in [THING, BODY, HIT] {
            l.play(id);
        }
        no_faults(&l);
        let v = l.t.view();
        let all = v["zones"]["battlefield"].as_array().unwrap().clone();
        assert_eq!(all.len(), 3);
        all[1..]
            .iter()
            .map(|o| o["counters"]["charge"].as_i64().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    assert_eq!(seen(a.clone()), [1, 1]);
    for s in shields() {
        assert_eq!(seen(with_shield(&a, &s)), [0, 0], "{s}");
    }
}

/// REQ-ING-008 (CR 614.12, 616.1c, 707.5): a permanent that enters as a copy gets the copied entry
/// abilities, and the one with the member does nothing. "Creatures enter as a copy of this" with
/// the member does nothing either.
#[test]
fn req_ing_008_copied_entry_abilities_do_nothing() {
    let mut mold = entry_of(
        "zq_mold",
        of_type("Creature"),
        set(json!({"copyFrom": "SOURCE"})),
    );
    mold["tierHint"] = json!("COPY_ETB");
    let seen = |abilities: Value| {
        let mut l = open(&[thing(abilities), bear(BODY, json!([]))]);
        l.play(THING);
        l.play(BODY);
        no_faults(&l);
        let v = l.t.view();
        let all = v["zones"]["battlefield"].as_array().unwrap();
        assert_eq!(all.len(), 2);
        let copied = all[1]["evaluatedCharacteristics"]["name"] == THING;
        (copied, all[1]["counters"]["charge"].as_i64().unwrap_or(0))
    };
    let own = charged(OWN);
    assert_eq!(seen(json!([mold, own])), (true, 2), "the control");
    for s in shields() {
        assert_eq!(seen(json!([mold, with_shield(&own, &s)])), (true, 0), "{s}");
        assert_eq!(
            seen(json!([with_shield(&mold, &s), own])),
            (false, 0),
            "{s}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Chains of state-based actions.

fn body(abilities: Value) -> CardDefinitionDSL {
    bear(BODY, abilities)
}
/// A free sorcery that deals 2 damage to each creature: lethal for a 2/2 (CR 704.5g).
fn two_damage() -> CardDefinitionDSL {
    ritual(HIT, json!([damage(creatures(), lit(2))]))
}
/// Player 1 has `n` 2/2 creatures with `abilities` and `others`, and deals the damage. Gives how
/// the match ended, if it did; a pause fails.
fn chain(abilities: Value, n: usize, others: &[CardDefinitionDSL]) -> (Live, Option<GameOver>) {
    let mut cards = vec![body(abilities), two_damage()];
    cards.extend_from_slice(others);
    let mut l = open(&cards);
    for o in others {
        field(&mut l.t, &o.card_def_id);
    }
    for _ in 0..n {
        field(&mut l.t, BODY);
    }
    let over = strike(&mut l);
    (l, over)
}
/// Casts the sorcery and resolves everything.
fn strike(l: &mut Live) -> Option<GameOver> {
    l.begin(HIT);
    for _ in 0..100 {
        if has_priority(&l.t) && stack(&l.t) == 0 {
            return None;
        }
        let a = if has_priority(&l.t) {
            R::PassPriority
        } else {
            reply(&l.t.request(), true)
        };
        let r = l.send(a);
        if r.game_over.is_some() {
            return r.game_over;
        }
    }
    panic!("no end")
}
fn draw_game() -> Option<GameOver> {
    Some(GameOver {
        winners: vec![],
        losers: vec![],
        reason: GameOverReason::Draw,
    })
}

/// REQ-LOOP-001 (CR 104.4b, 604.2, 704.5g): "gain 0" and "gain 1 life instead" with the member:
/// one creature and two of them die at once, with no draw and no pause, and gain nothing.
#[test]
fn req_loop_001_creatures_with_the_member_die() {
    let mut cases = vec![];
    for s in shields() {
        for amount in [0, 1] {
            for n in [1, 2] {
                cases.push((
                    format!("gain {amount}, {s}, {n} creatures"),
                    (s.clone(), amount, n),
                ));
            }
        }
    }
    each_case(cases, |(s, amount, n)| {
        let a = with_shield(&stays(OWN, json!([gain(amount)])), &s);
        let (mut l, over) = chain(json!([a]), n, &[]);
        assert_eq!(over, None);
        no_faults(&l);
        let zones = ["battlefield", "graveyards"].map(|z| l.t.count(z, BODY));
        assert_eq!((zones, l.life()), ([0, n], (20, 20)));
        l.goes_on();
    });
}

/// REQ-LOOP-001 (CR 104.4b): without the member both chains stay a draw, with one creature and
/// with two.
#[test]
fn req_loop_001_without_the_member_the_chain_is_a_draw() {
    for amount in [0, 1] {
        for n in [1, 2] {
            let (l, over) = chain(json!([stays(OWN, json!([gain(amount)]))]), n, &[]);
            assert_eq!(over, draw_game(), "gain {amount}, {n} creatures");
            no_faults(&l);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 5. The member elsewhere on the battlefield.

/// REQ-LOOP-001 (CR 104.4b, 604.2): a chain in which the life total grows is a draw, also while a
/// permanent of either player has an ability with the member: with no reference to life, with a
/// condition or with instructions that read it, or for the same event.
#[test]
fn req_loop_001_the_member_elsewhere_does_not_prevent_the_draw() {
    let reads =
        json!([{"op": "IF", "cond": life_below(500), "then": [gain(1)], "else": [loses(lit(1))]}]);
    let mut low = no_draws(OWN);
    low["condition"] = life_below(500);
    let mut low_grave = stays(OWN, json!([gain(1)]));
    low_grave["condition"] = life_below(500);
    let mut of_creatures = stays(OWN, json!([gain(1)]));
    of_creatures["match"]["affected"] = creatures();
    of_creatures["condition"] = life_below(30);
    let holders = [
        ("plain", no_draws(OWN)),
        ("same event", stays(OWN, json!([gain(1)]))),
        ("condition", low),
        ("condition, same event", low_grave),
        ("for the creature itself", of_creatures),
        (
            "instructions",
            replacing(OWN, "DRAWN", you(), instead(reads.clone())),
        ),
        ("instructions, same event", stays(OWN, reads)),
        (
            "amount",
            replacing(OWN, "DRAWN", you(), instead(json!([gains(life())]))),
        ),
    ];
    let mut cases = vec![];
    for (name, a) in holders {
        for s in shields() {
            for owner in [P1, P2] {
                cases.push((
                    format!("{name}, {s}, {owner:?}"),
                    (with_shield(&a, &s), owner),
                ));
            }
        }
    }
    each_case(cases, |(a, owner)| {
        let holder = card(HOLDER, "Artifact", &[], "{0}", json!([a]));
        let mut l = open(&[
            body(json!([stays("stay", json!([gain(1)]))])),
            two_damage(),
            holder,
        ]);
        put(&mut l.t, HOLDER, ZoneId::Battlefield, owner);
        field(&mut l.t, BODY);
        assert_eq!(strike(&mut l), draw_game());
        no_faults(&l);
        // Soon after the chain began, not at a bound that the holder reads.
        assert!((20..=30).contains(&l.life().0), "life {}", l.life().0);
    });
}

// ---------------------------------------------------------------------------------------------
// 4. Limited replacements that are not printed.

fn prevent_next(n: i64) -> Value {
    json!({"op": "PREVENT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "recipients": you(), "amount": lit(n)})
}
/// An injected replacement takes a group of players, not a reference to one; only player 1 draws.
fn players() -> Value {
    json!({"players": "ALL_PLAYERS"})
}
fn inject(l: &mut Live, node: Value, source: Option<ObjectId>) {
    l.arrange(SandboxCommand::InjectReplacementEffect {
        node,
        controller: P1,
        source,
    });
}
/// Cards beside the subject: none, or a permanent with a printed ability that has the member.
fn beside() -> [Vec<CardDefinitionDSL>; 2] {
    let a = with_shield(&no_draws("zq_printed"), &json!({"uses": 1}));
    [
        vec![],
        vec![card(HOLDER, "Artifact", &[], "{0}", json!([a]))],
    ]
}
/// [`open`] with `cards` and `others`, of which `others` are on the battlefield.
fn arranged(cards: &[CardDefinitionDSL], others: &[CardDefinitionDSL]) -> Live {
    let mut all = cards.to_vec();
    all.extend_from_slice(others);
    let mut l = open(&all);
    for o in others {
        field(&mut l.t, &o.card_def_id);
    }
    l
}

/// REQ-DSL-009, REQ-LOOP-001 (CR 614.3): an injected "skip that draw" with two uses skips two of
/// three draws.
#[test]
fn req_dsl_009_injected_uses_are_counted() {
    for others in beside() {
        for uses in [1, 2] {
            let mut l = arranged(&[draws(1)], &others);
            let node = with_shield(
                &replacing("zq_injected", "DRAWN", players(), skip()),
                &json!({"uses": uses}),
            );
            inject(&mut l, node, None);
            let start = hand(&l);
            let drawn: Vec<_> = (0..3)
                .map(|_| {
                    l.play(DRAW);
                    hand(&l) - start
                })
                .collect();
            let want: Vec<_> = (1..=3_usize).map(|n| n.saturating_sub(uses)).collect();
            assert_eq!(drawn, want, "uses {uses}");
            no_faults(&l);
        }
    }
}

/// REQ-DSL-009 (CR 614.3): an injected replacement backed by counters removes one each time and
/// ends with them. Its source may itself have a printed ability with the member, which removes
/// none.
#[test]
fn req_dsl_009_injected_counter_backed_uses_remove_counters() {
    let backed = json!({"uses": "COUNTER_BACKED", "counterKind": "charge"});
    let skips = replacing("zq_injected", "DRAWN", players(), skip());
    for own in [json!([]), json!([with_shield(&no_draws(OWN), &backed)])] {
        let mut l = arranged(&[draws(1)], &[thing(own)]);
        let it = found(&l.t, "battlefield", THING);
        set_counter(&mut l, it, "charge", 2);
        inject(&mut l, with_shield(&skips, &backed), Some(it));
        let start = hand(&l);
        let seen: Vec<_> = (0..3)
            .map(|_| {
                l.play(DRAW);
                (hand(&l) - start, counters(&l, THING, "charge"))
            })
            .collect();
        assert_eq!(seen, [(0, 1), (0, 0), (1, 0)]);
        assert_eq!(l.life().0, 20);
        no_faults(&l);
    }
}

/// REQ-LOOP-001, REQ-DSL-009 (CR 104.4b, 614.3): a chain of state-based actions uses up injected
/// uses, or the counters behind them, and then the creature dies. It is no draw.
#[test]
fn req_loop_001_injected_uses_end_a_chain() {
    for others in beside() {
        for backed in [false, true] {
            let artifact = card(THING, "Artifact", &[], "{0}", json!([]));
            let mut l = arranged(&[body(json!([])), two_damage(), artifact], &others);
            let it = field(&mut l.t, THING);
            field(&mut l.t, BODY);
            set_counter(&mut l, it, "charge", 40);
            let mut node = stays("zq_injected", json!([gain(1)]));
            node["replaceWith"] = skip();
            node["match"]["affected"] = creatures();
            node["match"]["filters"] = json!({"to": "GRAVEYARD"});
            node["shield"] = match backed {
                true => json!({"uses": "COUNTER_BACKED", "counterKind": "charge"}),
                false => json!({"uses": 40}),
            };
            inject(&mut l, node, backed.then_some(it));
            assert_eq!(strike(&mut l), None, "backed: {backed}");
            no_faults(&l);
            assert_eq!(l.t.count("graveyards", BODY), 1);
            let left = if backed { 0 } else { 40 };
            assert_eq!(counters(&l, THING, "charge"), left, "backed: {backed}");
        }
    }
}

/// REQ-ING-008 (CR 701.19a): regeneration from a resolving spell saves the creature once.
#[test]
fn req_ing_008_regeneration_is_unchanged() {
    const REGROW: &str = "test.regrow";
    const KILL: &str = "test.kill";
    for others in beside() {
        let mut l = arranged(
            &[
                body(json!([])),
                ritual(
                    REGROW,
                    json!([{"op": "REGENERATE", "objects": creatures()}]),
                ),
                ritual(KILL, json!([{"op": "DESTROY", "objects": creatures()}])),
            ],
            &others,
        );
        field(&mut l.t, BODY);
        l.play(REGROW);
        l.play(KILL);
        assert_eq!(l.permanent(BODY)["status"]["tapped"], true);
        l.play(KILL);
        assert_eq!(l.t.count("graveyards", BODY), 1);
        no_faults(&l);
    }
}

/// REQ-ING-008 (CR 615.7): "prevent the next 3 damage" prevents three in all.
#[test]
fn req_ing_008_prevention_is_unchanged() {
    const WARD: &str = "test.ward";
    for others in beside() {
        let mut l = arranged(
            &[
                ritual(WARD, json!([prevent_next(3)])),
                ritual(HIT, json!([damage(you(), lit(2))])),
            ],
            &others,
        );
        l.play(WARD);
        let lives = [(); 3].map(|()| {
            l.play(HIT);
            l.life().0
        });
        assert_eq!(lives, [20, 19, 17]);
        no_faults(&l);
    }
}

/// REQ-ING-008 (CR 122.1c): each shield counter saves the creature once, from destruction and
/// from damage.
#[test]
fn req_ing_008_shield_counters_are_unchanged() {
    const GUARD: &str = "test.guard";
    for others in beside() {
        for harm in [
            json!({"op": "DESTROY", "objects": creatures()}),
            damage(creatures(), lit(2)),
        ] {
            let guard = json!([{"op": "PUT_COUNTERS", "objects": creatures(), "kind": "shield",
                "count": lit(2)}]);
            let cards = [
                body(json!([])),
                ritual(GUARD, guard),
                ritual(HIT, json!([harm])),
            ];
            let mut l = arranged(&cards, &others);
            field(&mut l.t, BODY);
            l.play(GUARD);
            for left in [1, 0] {
                l.play(HIT);
                assert_eq!(counters(&l, BODY, "shield"), left, "{harm}");
            }
            l.play(HIT);
            assert_eq!(l.t.count("graveyards", BODY), 1, "{harm}");
            no_faults(&l);
        }
    }
}
