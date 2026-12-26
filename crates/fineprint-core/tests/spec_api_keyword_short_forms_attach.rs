// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The short forms of EQUIP and ENCHANT behave in play like the long ones, printed and granted
//! (REQ-DSL-014, REQ-SBA-001; CR 702.5, 702.6, 704.5m, 704.5n; issue #450). Black-box: public
//! engine API and DSL JSON only; synthetic cards.

#[path = "spec_api_keyword_short_forms_support.rs"]
#[macro_use]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::{ChoiceTarget, ChoiceType};
use fineprint_core::events::{GameEvent, Outcome};
use fineprint_core::permanent::AttachTarget;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::leads::*;
use support::*;

/// How the probe gets the keyword.
#[derive(Clone, Copy, Debug)]
enum Route {
    Printed,
    /// A resolved effect with `ADD_KEYWORD`.
    Keyword,
    /// A resolved effect with `ADD_ABILITY`.
    Ability,
    /// A static ability with `ADD_KEYWORD`.
    Static,
}
use Route::*;

/// The name of an object.
fn named(t: &Table, id: ObjectId) -> String {
    let o = object(t, id);
    o["cardDefId"].as_str().unwrap_or("nothing").to_owned()
}
/// The definition of the permanent that `id` is attached to.
fn host(t: &Table, id: ObjectId) -> String {
    match object(t, id)["attachedTo"].as_str() {
        Some(o) => named(
            t,
            ObjectId::new(o.trim_start_matches("OBJ_").parse().unwrap()),
        ),
        None => "nothing".into(),
    }
}
/// The definitions of the legal targets in the pending question.
fn aims(t: &Table) -> Vec<String> {
    let mut out: Vec<String> = legal_targets(t)
        .concat()
        .iter()
        .map(|x| match x {
            ChoiceTarget::Object(o) => named(t, *o),
            other => format!("{other:?}"),
        })
        .collect();
    out.sort();
    out
}
/// Answers up to the question for targets, if there is one before the next priority.
fn to_targets(t: &mut Table) -> bool {
    while !has_priority(t) {
        if t.request().choice_type == ChoiceType::ChooseTargets {
            return true;
        }
        let q = t.request();
        submit(t, reply(&q, true));
    }
    false
}
/// "Each `kind` is a 5/5 creature in addition to its other types."
fn device(kind: &str) -> CardDefinitionDSL {
    let effects = json!([
        {"type": "CHAR", "layer": "4", "affected": of_type(kind),
            "modification": {"op": "ADD_TYPES", "cardTypes": ["Creature"]}},
        {"type": "CHAR", "layer": "7b", "affected": of_type(kind),
            "modification": {"op": "SET_BASE_PT", "power": 5, "toughness": 5}}]);
    let ability = fixed("wake", effects);
    card(DEVICE, "Artifact", &["Clue"], "{0}", json!([ability]))
}
fn destroy(affected: Value) -> Value {
    json!([{"op": "DESTROY", "objects": affected}])
}
/// A static or resolved grant of the keyword to `affected`: the granter and the effect of the
/// console's ability "grant".
fn grants(affected: Value, name: &str, params: &Value, route: Route) -> (CardDefinitionDSL, Value) {
    let modification = match route {
        Ability => add_ability(name, params),
        _ => add_keyword(name, params),
    };
    (
        granter(affected.clone(), modification.clone()),
        for_good(affected, modification),
    )
}
fn grant(t: &mut Table, console: ObjectId, route: Route) {
    match route {
        Printed => {}
        Static => {
            field(t, GRANTER);
        }
        Keyword | Ability => {
            activate(t, console, "grant");
            complete(t);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// EQUIP.

/// The equip abilities of the Equipment that are offered.
fn offers(t: &Table, gear: ObjectId) -> Vec<String> {
    actions(t)
        .into_iter()
        .filter_map(|a| match a {
            R::Activate { object, ability_id } if object == gear => Some(ability_id),
            _ => None,
        })
        .collect()
}

/// CR 702.6a, 702.6e: an Equipment with "equip {2}", a creature, a luminary, and a device that
/// makes luminaries creatures if `awake`.
fn equip(route: Route, awake: bool, params: &Value, hook: Hook) -> Vec<String> {
    let printed = match route {
        Printed => json!([keyword("k", "EQUIP", params.clone())]),
        _ => json!([]),
    };
    let equipment = within("BATTLEFIELD", of_subtype("Equipment"));
    let (granter, effect) = grants(equipment, "EQUIP", params, route);
    let mut luminary = card(LUMINARY, "Luminary", &[], "{0}", json!([]));
    luminary.faces[0].loyalty = Some(4);
    let mut t = open_game(vec![
        card(PROBE, "Artifact", &["Equipment"], "{0}", printed),
        granter,
        console(&[
            ("grant", effect),
            ("calm", destroy(within("BATTLEFIELD", of_subtype("Clue")))),
        ]),
        creature(BEAR, 2),
        luminary.seal().unwrap(),
        device("Luminary"),
    ]);
    // Cast, so that it enters with its loyalty.
    let planar = in_hand(&mut t, LUMINARY);
    cast(&mut t, planar, "NORMAL");
    complete(&mut t);
    field(&mut t, BEAR);
    if awake {
        field(&mut t, DEVICE);
    }
    let c = field(&mut t, CONSOLE);
    let gear = field(&mut t, PROBE);
    grant(&mut t, c, route);
    let mut log = vec![];
    for n in [1, 2] {
        pool(&mut t, units(n, &[]));
        note!(log, "with {n} mana: {} equip", offers(&t, gear).len());
    }
    hook(&mut t);
    let Some(id) = offers(&t, gear).first().cloned() else {
        return log;
    };
    activate(&mut t, gear, &id);
    if !to_targets(&mut t) {
        note!(log, "no targets");
        return log;
    }
    note!(log, "targets {:?}", aims(&t));
    hook(&mut t);
    let first = legal_targets(&t)[0][0];
    submit(
        &mut t,
        R::SelectTargets {
            targets: vec![vec![first]],
        },
    );
    finish(&mut t);
    note!(log, "stack {}, mana {}", stack(&t), mana_left(&t));
    hook(&mut t);
    let mut attached = 0;
    for _ in 0..20 {
        if stack(&t) == 0 && has_priority(&t) {
            break;
        }
        let q = t.request();
        let a = if has_priority(&t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        for e in submit(&mut t, a).events {
            if let GameEvent::Attach {
                attachment,
                target: AttachTarget::Permanent(_),
            } = e.instance.event()
                && *attachment == gear
                && matches!(e.outcome, Outcome::Attached { .. })
            {
                attached += 1;
            }
        }
    }
    note!(log, "attached {attached} time, now to {}", host(&t, gear));
    hook(&mut t);
    // CR 704.5n, 301.5: the Equipment stays on the battlefield without its creature.
    activate(&mut t, c, "calm");
    complete(&mut t);
    note!(
        log,
        "later: {} attached to {}",
        named(&t, gear),
        host(&t, gear)
    );
    // CR 702.6a, 307.5: only as a sorcery.
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    pool(&mut t, units(2, &[]));
    note!(log, "in the other turn: {} equip", offers(&t, gear).len());
    hook(&mut t);
    log
}

const CREATURE: [&str; 7] = [
    "with 1 mana: 0 equip",
    "with 2 mana: 1 equip",
    "targets [\"test.bear\"]",
    "stack 1, mana 0",
    "attached 1 time, now to test.bear",
    "later: test.probe attached to test.bear",
    "in the other turn: 0 equip",
];
const AWAKE: [&str; 7] = [
    "with 1 mana: 0 equip",
    "with 2 mana: 1 equip",
    "targets [\"test.luminary\"]",
    "stack 1, mana 0",
    "attached 1 time, now to test.luminary",
    "later: test.probe attached to nothing",
    "in the other turn: 0 equip",
];
const ASLEEP: [&str; 7] = [
    "with 1 mana: 0 equip",
    "with 2 mana: 1 equip",
    "targets [\"test.luminary\"]",
    "stack 1, mana 0",
    "attached 1 time, now to nothing",
    "later: test.probe attached to nothing",
    "in the other turn: 0 equip",
];

fn costs(cost: Value) -> Value {
    json!({ "cost": cost })
}
fn special(cost: Value) -> Value {
    json!({"cost": cost, "luminary": true})
}
fn equip_forms(route: Route) {
    assert_forms(
        &|p, h| equip(route, false, p, h),
        &costs(list("{2}")),
        &[costs(json!("{2}"))],
        &CREATURE,
    );
}
fn luminary_forms(route: Route) {
    for (awake, expected) in [(true, AWAKE), (false, ASLEEP)] {
        assert_forms(
            &|p, h| equip(route, awake, p, h),
            &special(list("{2}")),
            &[special(json!("{2}"))],
            &expected,
        );
    }
}

/// REQ-DSL-014, CR 702.6a, 301.5: a printed equip ability with its cost as a string is offered,
/// is paid for and attaches the Equipment to the creature.
#[test]
fn req_dsl_014_printed_equip() {
    equip_forms(Printed);
}
/// REQ-DSL-014, CR 702.6a, 113.1a: the same, granted by a resolved `ADD_KEYWORD`.
#[test]
fn req_dsl_014_equip_granted_by_a_resolved_keyword() {
    equip_forms(Keyword);
}
/// REQ-DSL-014, CR 702.6a, 113.1a: the same, granted by a resolved `ADD_ABILITY`.
#[test]
fn req_dsl_014_equip_granted_by_a_resolved_ability() {
    equip_forms(Ability);
}
/// REQ-DSL-014, CR 702.6a, 113.1a: the same, granted by a static ability.
#[test]
fn req_dsl_014_equip_granted_by_a_static_ability() {
    equip_forms(Static);
}

/// REQ-DSL-014, CR 702.6e, 704.5n: "equip luminary" with a string cost targets a luminary only
/// and attaches to it. It stays attached exactly as long as the luminary is a creature.
#[test]
fn req_dsl_014_printed_luminary_equip() {
    luminary_forms(Printed);
}
/// REQ-DSL-014, CR 702.6e, 113.1a, 704.5n: the same, granted by a resolved `ADD_KEYWORD`.
#[test]
fn req_dsl_014_luminary_equip_granted_by_a_resolved_keyword() {
    luminary_forms(Keyword);
}
/// REQ-DSL-014, CR 702.6e, 113.1a, 704.5n: the same, granted by a resolved `ADD_ABILITY`.
#[test]
fn req_dsl_014_luminary_equip_granted_by_a_resolved_ability() {
    luminary_forms(Ability);
}
/// REQ-DSL-014, CR 702.6e, 113.1a, 704.5n: the same, granted by a static ability.
#[test]
fn req_dsl_014_luminary_equip_granted_by_a_static_ability() {
    luminary_forms(Static);
}

/// REQ-DSL-014, CR 702.6d, 113.2c: the Equipment has a printed equip ability in one form and a
/// granted one in the other: both are offered, each for its own cost.
#[test]
fn req_dsl_014_equip_abilities_in_different_forms() {
    for (printed, granted) in [
        // The control.
        (list("{1}"), list("{3}")),
        (json!("{1}"), list("{3}")),
        (list("{1}"), json!("{3}")),
        (json!("{1}"), json!("{3}")),
    ] {
        let what = format!("{printed} and {granted}");
        let equipment = within("BATTLEFIELD", of_subtype("Equipment"));
        let ability = keyword("k", "EQUIP", costs(printed));
        let mut t = open_game(vec![
            card(PROBE, "Artifact", &["Equipment"], "{0}", json!([ability])),
            granter(equipment, add_keyword("EQUIP", &costs(granted))),
            creature(BEAR, 2),
        ]);
        field(&mut t, BEAR);
        field(&mut t, GRANTER);
        let gear = field(&mut t, PROBE);
        for (n, offered) in [(0, 0), (1, 1), (2, 1), (3, 2)] {
            pool(&mut t, units(n, &[]));
            assert_eq!(offers(&t, gear).len(), offered, "{what}: {n} mana");
        }
        let mut left = vec![];
        for id in offers(&t, gear) {
            pool(&mut t, units(3, &[]));
            activate(&mut t, gear, &id);
            complete(&mut t);
            assert_eq!(host(&t, gear), BEAR, "{what}");
            left.push(mana_left(&t));
        }
        left.sort_unstable();
        assert_eq!(left, [0, 2], "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// ENCHANT.

fn what() -> Value {
    json!({"what": "CREATURE"})
}
fn selector() -> Value {
    json!({"object": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}})
}
fn aura(params: Value) -> CardDefinitionDSL {
    let enchant = keyword("k", "ENCHANT", params);
    card(PROBE, "Enchantment", &["Aura"], "{0}", json!([enchant]))
}
/// Player 1 with a land, a creature, an artifact and the device that makes lands creatures; the
/// Aura is in hand.
fn garden(cards: Vec<CardDefinitionDSL>) -> (Table, ObjectId, ObjectId) {
    let mut all = vec![
        card(LAND, "Land", &[], "", json!([])),
        creature(BEAR, 2),
        device("Land"),
    ];
    all.extend(cards);
    let mut t = open_game(all);
    let land = field(&mut t, LAND);
    field(&mut t, BEAR);
    field(&mut t, DEVICE);
    let c = field(&mut t, CONSOLE);
    (t, land, c)
}
fn calm() -> (&'static str, Value) {
    ("calm", destroy(within("BATTLEFIELD", of_subtype("Clue"))))
}
fn whereabouts(t: &Table, land: ObjectId) -> String {
    let aura = match find(t, "battlefield", PROBE) {
        Some(a) => format!("attached to {}", host(t, a)),
        None => format!("{} in the graveyard", t.count("graveyards", PROBE)),
    };
    let types = &object(t, land)["evaluatedCharacteristics"]["cardTypes"];
    let animated = types.to_string().contains("CREATURE");
    format!("aura {aura}; the land is a creature: {animated}")
}
/// Casts the Aura up to the choice of the land as its target.
fn cast_aura(t: &mut Table, land: ObjectId, log: &mut Vec<String>) {
    let it = in_hand(t, PROBE);
    cast(t, it, "NORMAL");
    assert!(to_targets(t), "an Aura spell targets");
    note!(log, "targets {:?}", aims(t));
    choose_targets(t, &[land]);
    finish(t);
}

/// CR 702.5a, 704.5m: a printed enchant ability.
fn enchant(params: &Value, hook: Hook) -> Vec<String> {
    let (mut t, land, c) = garden(vec![aura(params.clone()), console(&[calm()])]);
    let mut log = vec![];
    cast_aura(&mut t, land, &mut log);
    hook(&mut t);
    settle(&mut t);
    note!(log, "{}", whereabouts(&t, land));
    hook(&mut t);
    activate(&mut t, c, "calm");
    complete(&mut t);
    note!(log, "{}", whereabouts(&t, land));
    hook(&mut t);
    log
}
const ENCHANTED: [&str; 3] = [
    "targets [\"test.bear\", \"test.land\"]",
    "aura attached to test.land; the land is a creature: true",
    "aura 1 in the graveyard; the land is a creature: false",
];

/// REQ-SBA-001, REQ-DSL-014, CR 702.5a, 303.4c, 704.5m: an Aura with "enchant creature" as
/// `what` goes to the graveyard when the land it enchants stops being a creature.
#[test]
fn req_sba_001_printed_enchant() {
    assert_forms(&enchant, &selector(), &[what()], &ENCHANTED);
}

/// REQ-SBA-001, CR 704.5m: the Aura is put into the graveyard of its owner, not of the player
/// whose permanent it enchants, and not of the player whose effect ends the animation.
#[test]
fn req_sba_001_printed_enchant_of_another_player() {
    for params in [selector(), what()] {
        let (mut t, _, _) = garden(vec![aura(params.clone()), console(&[calm()])]);
        let land = theirs(&mut t, LAND);
        let c = found(&t, "battlefield", CONSOLE);
        cast_aura(&mut t, land, &mut vec![]);
        settle(&mut t);
        let it = found(&t, "battlefield", PROBE);
        assert_eq!(object(&t, it)["attachedTo"], format!("OBJ_{}", land.get()));
        activate(&mut t, c, "calm");
        complete(&mut t);
        assert!(
            find(&t, "battlefield", PROBE).is_none(),
            "{params}: it stays"
        );
        assert_eq!(t.count("graveyards", PROBE), 1, "{params}: the owner's");
    }
}

/// REQ-SBA-001, CR 702.5a, 704.5m: the animation ends with the turn instead.
#[test]
fn req_sba_001_printed_enchant_until_end_of_turn() {
    for params in [selector(), what()] {
        let wake = json!([
            change(
                "4",
                of_type("Land"),
                json!({"op": "ADD_TYPES", "cardTypes": ["Creature"]})
            ),
            change(
                "7b",
                of_type("Land"),
                json!({"op": "SET_BASE_PT", "power": 3, "toughness": 3})
            )
        ]);
        let mut t = open_game(vec![
            card(LAND, "Land", &[], "", json!([])),
            aura(params.clone()),
            console(&[("wake", wake)]),
        ]);
        let land = field(&mut t, LAND);
        let c = field(&mut t, CONSOLE);
        activate(&mut t, c, "wake");
        complete(&mut t);
        cast_aura(&mut t, land, &mut vec![]);
        settle(&mut t);
        assert_eq!(
            whereabouts(&t, land),
            "aura attached to test.land; the land is a creature: true",
            "{params}"
        );
        until(&mut t, 2, "PRECOMBAT_MAIN", None, P2);
        assert_eq!(
            whereabouts(&t, land),
            "aura 1 in the graveyard; the land is a creature: false",
            "{params}"
        );
    }
}

/// REQ-DSL-014, CR 608.2b, 702.5a: the land stops being a creature while the Aura spell is on the
/// stack: the spell does not resolve and its card goes to the graveyard.
#[test]
fn req_dsl_014_enchant_target_becomes_illegal() {
    for params in [selector(), what()] {
        let (mut t, land, c) = garden(vec![aura(params.clone()), console(&[calm()])]);
        cast_aura(&mut t, land, &mut vec![]);
        respond_with(&mut t, c, "calm");
        settle(&mut t);
        assert_eq!(
            whereabouts(&t, land),
            "aura 1 in the graveyard; the land is a creature: false",
            "{params}"
        );
    }
}

/// CR 702.5c, 704.5m: an Aura with "enchant land" gets "enchant creature" before or after the
/// land stops being a creature.
fn narrowed(route: Route, narrow_first: bool, params: &Value, hook: Hook) -> Vec<String> {
    let auras = within("BATTLEFIELD", of_subtype("Aura"));
    let (granter, effect) = grants(auras, "ENCHANT", params, route);
    let (mut t, land, c) = garden(vec![
        aura(json!({"object": of_type("Land")})),
        granter,
        console(&[calm(), ("grant", effect)]),
    ]);
    let mut log = vec![];
    cast_aura(&mut t, land, &mut log);
    settle(&mut t);
    note!(log, "{}", whereabouts(&t, land));
    hook(&mut t);
    for narrow in [narrow_first, !narrow_first] {
        if narrow {
            grant(&mut t, c, route);
        } else {
            activate(&mut t, c, "calm");
            complete(&mut t);
        }
        note!(log, "{}", whereabouts(&t, land));
        hook(&mut t);
    }
    log
}
const NARROW_FIRST: [&str; 4] = [
    "targets [\"test.land\"]",
    "aura attached to test.land; the land is a creature: true",
    "aura attached to test.land; the land is a creature: true",
    "aura 1 in the graveyard; the land is a creature: false",
];
const NARROW_LAST: [&str; 4] = [
    "targets [\"test.land\"]",
    "aura attached to test.land; the land is a creature: true",
    "aura attached to test.land; the land is a creature: false",
    "aura 1 in the graveyard; the land is a creature: false",
];
fn narrowed_forms(route: Route) {
    for (first, expected) in [(true, NARROW_FIRST), (false, NARROW_LAST)] {
        assert_forms(
            &|p, h| narrowed(route, first, p, h),
            &selector(),
            &[what()],
            &expected,
        );
    }
}

/// REQ-SBA-001, REQ-DSL-014, CR 702.5c, 704.5m: an enchant ability granted by a resolved
/// `ADD_KEYWORD` counts too, in both orders of the grant and the end of the animation.
#[test]
fn req_sba_001_enchant_granted_by_a_resolved_keyword() {
    narrowed_forms(Keyword);
}
/// REQ-SBA-001, REQ-DSL-014, CR 702.5c, 704.5m: the same with a resolved `ADD_ABILITY`.
#[test]
fn req_sba_001_enchant_granted_by_a_resolved_ability() {
    narrowed_forms(Ability);
}
/// REQ-SBA-001, REQ-DSL-014, CR 702.5c, 704.5m: the same with a static ability.
#[test]
fn req_sba_001_enchant_granted_by_a_static_ability() {
    narrowed_forms(Static);
}

/// REQ-DSL-014, CR 702.5c: an Aura with "enchant land" and "enchant creature", in both orders of
/// the abilities, can target the animated land only.
#[test]
fn req_dsl_014_two_printed_enchant_abilities() {
    let land_only = || keyword("a", "ENCHANT", json!({"object": of_type("Land")}));
    for params in [selector(), what()] {
        let creature_only = keyword("b", "ENCHANT", params.clone());
        for abilities in [
            json!([land_only(), creature_only]),
            json!([creature_only, land_only()]),
        ] {
            let probe = card(PROBE, "Enchantment", &["Aura"], "{0}", abilities.clone());
            let (mut t, land, c) = garden(vec![probe, console(&[calm()])]);
            let mut log = vec![];
            cast_aura(&mut t, land, &mut log);
            assert_eq!(log, ["targets [\"test.land\"]"], "{abilities}");
            settle(&mut t);
            assert!(whereabouts(&t, land).contains("attached to test.land"));
            activate(&mut t, c, "calm");
            complete(&mut t);
            assert_eq!(
                whereabouts(&t, land),
                "aura 1 in the graveyard; the land is a creature: false",
                "{abilities}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Determinism.

/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.6a: a match with short equip costs is the same
/// in a second run, after a restore between all steps and in a replay.
#[test]
fn req_dsl_014_equip_is_deterministic() {
    for route in [Printed, Keyword, Static] {
        assert_deterministic(
            &|p, h| equip(route, false, p, h),
            [&costs(list("{2}")), &costs(json!("{2}"))],
            &CREATURE,
        );
    }
}
/// REQ-DSL-014, REQ-CORE-001, REQ-API-005, CR 702.5a, 702.5c, 704.5m: the same for the short form
/// of enchant.
#[test]
fn req_dsl_014_enchant_is_deterministic() {
    let forms = [&selector(), &what()];
    assert_deterministic(&enchant, forms, &ENCHANTED);
    for route in [Keyword, Static] {
        assert_deterministic(&|p, h| narrowed(route, true, p, h), forms, &NARROW_FIRST);
    }
}
