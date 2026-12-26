// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An effect never puts a card onto the stack, into the ante or outside the game as a
//! destination: registration refuses the shape and play leaves it out with a fault
//! (REQ-ING-007, REQ-ING-008, REQ-CAST-002, REQ-DSL-009, REQ-DSL-010; issue #440; CR 112.1,
//! 405.1, 601.2a, 610.3, 707.10). Black-box: public engine API and DSL JSON only; synthetic
//! cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::support::{CardOverride, Change};
use fineprint_dsl::card::SupportStatus;
use support::*;

/// The id of the card's own (outermost) ability. Unlikely to occur in a fault by chance.
const OWN: &str = "zq_own";
const INNER: &str = "zq_inner";
const BEAR: &str = "test.bear";
const RITE: &str = "test.rite";
/// The spell that another ability acts on while it is on the stack. It gains 10 life.
const VICTIM: &str = "test.victim";

const REFUSED: [&str; 3] = ["STACK", "ANTE", "OUTSIDE_GAME"];
const ALLOWED: [&str; 6] = [
    "LIBRARY",
    "HAND",
    "BATTLEFIELD",
    "GRAVEYARD",
    "EXILE",
    "COMMAND",
];

// ---------------------------------------------------------------------------------------------
// Instructions and abilities.

fn creatures_in(zone: &str) -> Value {
    json!({"zones": [zone], "pred": "IS_CREATURE"})
}
fn sorceries_on_stack() -> Value {
    json!({"zones": ["STACK"], "pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}})
}
fn mv(objects: Value, zone: &str) -> Value {
    json!({"op": "MOVE", "objects": objects, "toZone": zone})
}
fn search(zone: &str) -> Value {
    json!({"op": "SEARCH_LIBRARY", "player": you(),
        "selector": {"zones": ["LIBRARY"], "pred": "IS_CREATURE"},
        "count": lit(1), "toZone": zone})
}
fn exile_until(objects: Value, duration: &str) -> Value {
    json!({"op": "EXILE_UNTIL", "objects": objects, "duration": {"kind": duration}})
}
fn continuous(modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "6", "affected": creatures_in("BATTLEFIELD"),
            "modification": modification}]})
}
fn grant(ability: Value) -> Value {
    continuous(json!({"op": "ADD_ABILITY", "ability": ability}))
}
fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})
}
fn act(id: &str, effect: Value) -> Value {
    activated(id, json!([mana("{0}")]), effect)
}
fn trig(id: &str, effect: Value) -> Value {
    triggered(id, json!({"kind": "ENTERS", "subject": itself()}), effect)
}
fn static_grant(ability: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": OWN,
        "effects": [{"type": "CHAR", "layer": "6", "affected": creatures_in("BATTLEFIELD"),
            "modification": {"op": "ADD_ABILITY", "ability": ability}}]})
}

/// The places of an instruction.
fn places(i: &Value) -> Vec<(&'static str, Value)> {
    let i = i.clone();
    vec![
        ("spell", spell(json!([i]))),
        ("activated", act(OWN, json!([i]))),
        ("triggered", trig(OWN, json!([i]))),
        ("granted activated", static_grant(act(INNER, json!([i])))),
        (
            "granted triggered by a spell",
            spell(json!([grant(trig(INNER, json!([i])))])),
        ),
        (
            "then not taken",
            spell(json!([{"op": "IF", "cond": always(false), "then": [i]}])),
        ),
        (
            "else not taken",
            spell(json!([{"op": "IF", "cond": always(true), "then": [gain(1)], "else": [i]}])),
        ),
    ]
}

/// "If a creature would be put into a graveyard, put it into `zone` instead."
fn to_instead(id: &str, affected: Value, zone: &str) -> Value {
    let with = json!([{"op": "MODIFY_EVENT", "set": {"to": zone}}]);
    let mut r = replacing(id, "ZONE_CHANGE", affected, with);
    r["match"]["filters"] = json!({"to": "GRAVEYARD"});
    r
}
/// The places of a replacement: printed, or granted.
fn replacement_places(zone: &str) -> Vec<(&'static str, Value)> {
    let own = to_instead(OWN, creatures_in("BATTLEFIELD"), zone);
    let inner = to_instead(INNER, creatures_in("BATTLEFIELD"), zone);
    let mut all = vec![
        ("printed", own),
        ("granted by a static", static_grant(inner.clone())),
    ];
    let skip = ["granted activated", "granted triggered by a spell"];
    all.extend(
        places(&grant(inner))
            .into_iter()
            .filter(|(n, _)| !skip.contains(n)),
    );
    all
}

fn built(ability: Value) -> CardDefinitionDSL {
    let kind = if ability["kind"] == "SPELL" {
        "Sorcery"
    } else {
        "Artifact"
    };
    card(THING, kind, &[], "{0}", json!([ability]))
}

// ---------------------------------------------------------------------------------------------
// Registration.

fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, faults) = register(std::slice::from_ref(d));
    (
        engine
            .card_definition(&d.card_def_id)
            .unwrap()
            .support_status,
        faults,
    )
}
#[track_caller]
fn accepted(d: &CardDefinitionDSL) {
    let got = judged(d);
    assert_eq!(got, (SupportStatus::AutoParsed, vec![]), "{d:?}");
}
/// UNSUPPORTED, with a fault that contains every one of `parts`.
#[track_caller]
fn refused(d: &CardDefinitionDSL, parts: &[&str]) {
    let (status, faults) = judged(d);
    assert_eq!(status, SupportStatus::Unsupported, "{faults:?}");
    assert!(
        faults.iter().any(|f| parts.iter().all(|p| f.contains(p))),
        "wanted {parts:?} in {faults:?}"
    );
}
/// `old` is accepted; `new` is refused as its override, and nothing changes.
#[track_caller]
fn override_refused(old: &CardDefinitionDSL, new: &CardDefinitionDSL) {
    accepted(old);
    let (mut engine, _) = register(std::slice::from_ref(old));
    let before = engine.card_definition(&old.card_def_id).cloned().unwrap();
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: old.card_def_id.clone(),
        rules_text_hash: old.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::Definition(Box::new(new.clone())),
        tests: vec![],
    }]);
    assert!(report.accepted.is_empty(), "{:?}", report.accepted);
    assert_eq!(report.rejected.len(), 1, "{:?}", report.rejected);
    assert_eq!(engine.card_definition(&old.card_def_id), Some(&before));
}

fn check_refusals(cases: Vec<(String, Value, Value, &'static str, &'static str)>) {
    each_case(
        cases
            .into_iter()
            .map(|(name, good, bad, op, zone)| (name, (good, bad, op, zone))),
        |(good, bad, op, zone)| {
            let bad = built(bad);
            refused(&bad, &[OWN, op, zone]);
            override_refused(&built(good), &bad);
        },
    );
}

/// The same places with an allowed zone (the control) and with each refused zone.
fn instruction_cases(
    op: &'static str,
    make: fn(&str) -> Value,
) -> Vec<(String, Value, Value, &'static str, &'static str)> {
    let mut all = vec![];
    for zone in REFUSED {
        for ((place, good), (_, bad)) in places(&make("EXILE")).into_iter().zip(places(&make(zone)))
        {
            all.push((format!("{op} to {zone}, {place}"), good, bad, op, zone));
        }
    }
    all
}

/// REQ-ING-007, REQ-ING-008 (CR 112.1, 405.1, 601.2a): MOVE to a refused zone, in every place.
#[test]
fn req_ing_008_move_destination_is_refused() {
    check_refusals(instruction_cases("MOVE", |z| {
        mv(creatures_in("BATTLEFIELD"), z)
    }));
}

/// REQ-ING-007, REQ-ING-008 (CR 112.1, 405.1, 601.2a): SEARCH_LIBRARY to a refused zone.
#[test]
fn req_ing_008_search_destination_is_refused() {
    check_refusals(instruction_cases("SEARCH_LIBRARY", search));
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009 (CR 112.1, 405.1): a replacement's new destination.
#[test]
fn req_ing_008_replacement_destination_is_refused() {
    let mut all = vec![];
    for zone in REFUSED {
        let pairs = replacement_places("EXILE")
            .into_iter()
            .zip(replacement_places(zone));
        for ((place, good), (_, bad)) in pairs {
            let name = format!("to {zone}, {place}");
            all.push((name, good, bad, "MODIFY_EVENT", zone));
        }
    }
    check_refusals(all);
}

/// REQ-ING-008, REQ-DSL-010 (CR 610.3, 112.1): EXILE_UNTIL whose selector lists STACK.
#[test]
fn req_ing_008_exile_until_selector_listing_the_stack_is_refused() {
    let listed = [
        sorceries_on_stack(),
        json!({"zones": ["BATTLEFIELD", "STACK"], "pred": "IS_CREATURE"}),
    ];
    let mut all = vec![];
    for duration in ["UNTIL_END_OF_TURN", "WHILE_SOURCE_ON_BATTLEFIELD"] {
        for selector in &listed {
            let good = places(&exile_until(creatures_in("BATTLEFIELD"), duration));
            let bad = places(&exile_until(selector.clone(), duration));
            for ((place, good), (_, bad)) in good.into_iter().zip(bad) {
                let name = format!("{duration} {selector}, {place}");
                all.push((name, good, bad, "EXILE_UNTIL", "STACK"));
            }
        }
    }
    check_refusals(all);
}

/// An ability with one target slot of `selector` and this EXILE_UNTIL of it.
fn aimed_exile(kind: &str, selector: Value, duration: &str) -> Value {
    let i = json!([exile_until(json!({"ref": "TARGET", "slot": 0}), duration)]);
    let mut a = match kind {
        "spell" => spell(i),
        "activated" => act(OWN, i),
        _ => trig(OWN, i),
    };
    a["targets"] = json!([target(0, selector)]);
    a
}

/// REQ-ING-008, REQ-DSL-010 (CR 610.3, 112.1): EXILE_UNTIL of a target slot that lists STACK.
#[test]
fn req_ing_008_exile_until_target_slot_listing_the_stack_is_refused() {
    let mut all = vec![];
    for kind in ["spell", "activated", "triggered"] {
        let good = aimed_exile(kind, creatures_in("BATTLEFIELD"), "UNTIL_END_OF_TURN");
        let bad = aimed_exile(kind, sorceries_on_stack(), "UNTIL_END_OF_TURN");
        all.push((kind.to_owned(), good, bad, "EXILE_UNTIL", "STACK"));
    }
    check_refusals(all);
}

// ---------------------------------------------------------------------------------------------
// Play under Warn.

fn bear_card() -> CardDefinitionDSL {
    bear(BEAR, json!([]))
}
/// How often each zone of the view holds the card.
fn held(l: &Live, name: &str) -> Vec<(String, usize)> {
    let view = l.t.view();
    let want = format!("\"cardDefId\":\"{name}\"");
    let zones = view["zones"].as_object().unwrap();
    let mut out: Vec<_> = zones
        .iter()
        .map(|(z, v)| (z.clone(), v.to_string().matches(&want).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    out.sort();
    out
}
fn only(zone: &str) -> Vec<(String, usize)> {
    vec![(zone.to_owned(), 1)]
}
fn libraries(l: &Live) -> Value {
    l.t.view()["zones"]["libraries"].clone()
}
fn spawn(l: &mut Live, id: &str, zone: ZoneId) {
    put(&mut l.t, id, zone, P1);
}
/// Casts the sorcery and resolves it, taking the offered card of any search.
#[track_caller]
fn play_searching(l: &mut Live, id: &str) {
    l.begin(id);
    for _ in 0..40 {
        if has_priority(&l.t) && stack(&l.t) == 0 {
            return;
        }
        match l.t.request().payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                let objects = candidates.into_iter().take(1).collect();
                l.send(R::SubmitObjectSelection { objects });
            }
            _ => l.advance(),
        }
    }
    panic!("the match does not go on: {:?}", l.t.request());
}
#[track_caller]
fn one_fault(l: &Live) {
    assert_eq!(l.counted(), (1, 0), "{:?}", l.faults);
    assert_eq!(stack(&l.t), 0);
}

/// REQ-CAST-002, REQ-DSL-010 (CR 112.1, 405.1, 601.2a): a MOVE to a refused zone is left out;
/// the object stays, the other instructions happen, and there is one fault.
#[test]
fn req_cast_002_move_to_a_refused_zone_is_left_out() {
    let mut cases = vec![];
    for zone in REFUSED {
        for from in ["battlefield", "hands", "graveyards"] {
            cases.push((format!("{zone} from {from}"), (zone, from)));
        }
    }
    each_case(cases, |(zone, from)| {
        let (at, to) = match from {
            "battlefield" => ("BATTLEFIELD", ZoneId::Battlefield),
            "hands" => ("HAND", ZoneId::Hand(P1)),
            _ => ("GRAVEYARD", ZoneId::Graveyard(P1)),
        };
        let effect = json!([gain(1), mv(creatures_in(at), zone), gain(2)]);
        let mut l = open(&[ritual(RITE, effect), bear_card()]);
        spawn(&mut l, BEAR, to);
        let before = found(&l.t, from, BEAR);
        l.play(RITE);
        assert_eq!(held(&l, BEAR), only(from));
        assert_eq!(found(&l.t, from, BEAR), before);
        assert_eq!(l.life(), (23, 20));
        one_fault(&l);
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-DSL-010 (CR 405.1): the same for a permanent's own ability that moves it.
#[test]
fn req_cast_002_activated_move_of_itself_is_left_out() {
    let cases = REFUSED.map(|z| (z.to_owned(), z));
    each_case(cases, |zone| {
        let effect = json!([gain(1), mv(itself(), zone), gain(2)]);
        let mut l = open(&[thing(json!([act(OWN, effect)]))]);
        spawn(&mut l, THING, ZoneId::Battlefield);
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, OWN);
        l.resolve();
        assert_eq!(held(&l, THING), only("battlefield"));
        assert_eq!(found(&l.t, "battlefield", THING), it);
        assert_eq!(l.life(), (23, 20));
        one_fault(&l);
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-DSL-010 (CR 405.1, 601.2a): SEARCH_LIBRARY to a refused zone is left out.
#[test]
fn req_cast_002_search_to_a_refused_zone_is_left_out() {
    let cases = REFUSED.map(|z| (z.to_owned(), z));
    each_case(cases, |zone| {
        let effect = json!([gain(1), search(zone), gain(2)]);
        let mut l = open(&[ritual(RITE, effect), bear_card()]);
        spawn(&mut l, BEAR, ZoneId::Library(P1));
        let (library, bears) = (libraries(&l), held(&l, BEAR));
        play_searching(&mut l, RITE);
        assert_eq!(libraries(&l), library);
        assert_eq!(held(&l, BEAR), bears);
        assert_eq!(l.life(), (23, 20));
        one_fault(&l);
        l.goes_on();
    });
}

/// REQ-DSL-009, REQ-CAST-002 (CR 112.1, 405.1): the replacement is left out of an effect's move
/// and of a state-based death; the creature goes to the graveyard.
#[test]
fn req_dsl_009_replacement_with_a_refused_destination_is_left_out() {
    let deaths = [
        ("MOVE", mv(creatures_in("BATTLEFIELD"), "GRAVEYARD")),
        (
            "DESTROY",
            json!({"op": "DESTROY", "objects": creatures_in("BATTLEFIELD")}),
        ),
        (
            "lethal damage",
            json!({"op": "DEAL_DAMAGE", "source": itself(),
                "recipients": creatures_in("BATTLEFIELD"), "amount": lit(5)}),
        ),
        (
            "toughness 0",
            json!({"op": "CREATE_CONTINUOUS_EFFECT",
                "duration": {"kind": "UNTIL_END_OF_TURN"},
                "effects": [{"type": "CHAR", "layer": "7c",
                    "affected": creatures_in("BATTLEFIELD"),
                    "modification": {"op": "MODIFY_PT", "power": 0, "toughness": -5}}]}),
        ),
    ];
    let mut cases = vec![];
    for zone in REFUSED {
        for (how, death) in &deaths {
            cases.push((format!("{zone}, {how}"), (zone, death.clone())));
        }
    }
    each_case(cases, |(zone, death)| {
        let guard = thing(json!([to_instead(OWN, creatures_in("BATTLEFIELD"), zone)]));
        let effect = json!([gain(1), death, gain(2)]);
        let mut l = open(&[guard, ritual(RITE, effect), bear_card()]);
        spawn(&mut l, THING, ZoneId::Battlefield);
        spawn(&mut l, BEAR, ZoneId::Battlefield);
        l.play(RITE);
        assert_eq!(held(&l, BEAR), only("graveyards"));
        assert_eq!(l.life(), (23, 20));
        one_fault(&l);
        // It is not consumed: the next death meets it again.
        spawn(&mut l, BEAR, ZoneId::Battlefield);
        l.play(RITE);
        assert_eq!(held(&l, BEAR), vec![("graveyards".to_owned(), 2)]);
        assert_eq!(l.counted(), (2, 0), "{:?}", l.faults);
        l.goes_on();
    });
}

/// The ability that reaches the spell, on an artifact.
fn reacher(shape: &str, duration: &str) -> Value {
    let bound = json!({"ref": "BOUND", "var": "$S"});
    let each = json!([{"op": "FOR_EACH", "iterator": sorceries_on_stack(), "bind": "$S",
        "body": [gain(1), exile_until(bound, duration), gain(2)]}]);
    match shape {
        "activated" => act(OWN, each),
        "triggered" => {
            let mut t = triggered(OWN, json!({"kind": "CAST", "subject": anything()}), each);
            t["functionsIn"] = json!(["BATTLEFIELD"]);
            t
        }
        _ => aimed_exile("activated", sorceries_on_stack(), duration),
    }
}
/// Casts the victim, lets the artifact's ability resolve above it, then resolves the rest.
fn reach(shape: &str, duration: &str) -> Live {
    let cards = [
        thing(json!([reacher(shape, duration)])),
        ritual(VICTIM, json!([gain(10)])),
    ];
    let mut l = open(&cards);
    spawn(&mut l, THING, ZoneId::Battlefield);
    l.begin(VICTIM);
    if shape != "triggered" {
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, OWN);
    }
    l.resolve();
    l
}

/// REQ-DSL-010, REQ-CAST-002 (CR 610.3, 112.1): a selector without zones that reaches a spell in
/// play leaves EXILE_UNTIL out before anything moves; the spell then resolves.
#[test]
fn req_dsl_010_exile_until_reaching_a_spell_is_left_out() {
    let mut cases = vec![];
    for shape in ["activated", "triggered"] {
        for duration in ["UNTIL_END_OF_TURN", "WHILE_SOURCE_ON_BATTLEFIELD"] {
            cases.push((format!("{shape} {duration}"), (shape, duration)));
        }
    }
    each_case(cases, |(shape, duration)| {
        accepted(&thing(json!([reacher(shape, duration)])));
        let mut l = reach(shape, duration);
        assert_eq!(held(&l, VICTIM), only("graveyards"));
        assert_eq!(l.life(), (33, 20));
        one_fault(&l);
        l.goes_on();
    });
}

/// REQ-DSL-010, REQ-CAST-002 (CR 610.3): EXILE_UNTIL that never ends is exempt. The spell is
/// exiled, never resolves and stays in exile past later cleanup steps.
#[test]
fn req_dsl_010_exile_until_without_end_exiles_a_spell_for_good() {
    let mut cases = vec![];
    for shape in ["activated", "triggered", "target"] {
        for duration in ["PERMANENT", "PERPETUAL"] {
            cases.push((format!("{shape} {duration}"), (shape, duration)));
        }
    }
    each_case(cases, |(shape, duration)| {
        accepted(&thing(json!([reacher(shape, duration)])));
        let mut l = reach(shape, duration);
        let life = if shape == "target" { 20 } else { 23 };
        assert_eq!(held(&l, VICTIM), only("exile"));
        assert_eq!(l.life(), (life, 20));
        l.until(4, "PRECOMBAT_MAIN", P2, false);
        assert_eq!(held(&l, VICTIM), only("exile"));
        assert_eq!(l.life(), (life, 20));
        assert_eq!(l.counted(), (0, 0), "{:?}", l.faults);
    });
}

// ---------------------------------------------------------------------------------------------
// Controls.

/// REQ-ING-008: the six allowed zones are accepted in every place.
#[test]
fn req_ing_008_allowed_zones_are_accepted() {
    let mut cases = vec![];
    for zone in ALLOWED {
        let mut all = places(&mv(creatures_in("BATTLEFIELD"), zone));
        all.extend(places(&search(zone)));
        all.extend(replacement_places(zone));
        for (place, a) in all {
            cases.push((format!("{zone} {place} {a}"), a));
        }
    }
    each_case(cases, |a| accepted(&built(a)));
}

/// The zone of the view that stands for a DSL zone.
fn view_zone(zone: &str) -> &'static str {
    match zone {
        "LIBRARY" => "libraries",
        "HAND" => "hands",
        "BATTLEFIELD" => "battlefield",
        "GRAVEYARD" => "graveyards",
        "EXILE" => "exile",
        _ => "command",
    }
}
/// The card is in `zone`; a library's cards are hidden, so there it is in no zone of the view.
#[track_caller]
fn arrived(l: &Live, zone: &str) {
    let now = held(l, BEAR);
    if zone == "LIBRARY" {
        assert!(now.is_empty() || now == only("libraries"), "{now:?}");
    } else {
        assert_eq!(now, only(view_zone(zone)));
    }
    assert_eq!(l.counted(), (0, 0), "{:?}", l.faults);
    assert_eq!(stack(&l.t), 0);
}

/// REQ-CAST-002, REQ-DSL-010: a MOVE to an allowed zone works.
#[test]
fn req_dsl_010_move_to_an_allowed_zone_works() {
    let cases = ALLOWED.map(|z| (z.to_owned(), z));
    each_case(cases, |zone| {
        let effect = json!([mv(creatures_in("HAND"), zone)]);
        let mut l = open(&[ritual(RITE, effect), bear_card()]);
        spawn(&mut l, BEAR, ZoneId::Hand(P1));
        l.play(RITE);
        arrived(&l, zone);
    });
}

/// REQ-CAST-002, REQ-DSL-010: a SEARCH_LIBRARY to an allowed zone works.
#[test]
fn req_dsl_010_search_to_an_allowed_zone_works() {
    let cases = ALLOWED.map(|z| (z.to_owned(), z));
    each_case(cases, |zone| {
        let mut l = open(&[ritual(RITE, json!([search(zone)])), bear_card()]);
        spawn(&mut l, BEAR, ZoneId::Library(P1));
        play_searching(&mut l, RITE);
        arrived(&l, zone);
    });
}

/// REQ-DSL-009 (CR 903.9b for the command zone): a replacement to an allowed zone works.
#[test]
fn req_dsl_009_replacement_to_an_allowed_zone_works() {
    let cases = ALLOWED.map(|z| (z.to_owned(), z));
    each_case(cases, |zone| {
        let guard = thing(json!([to_instead(OWN, creatures_in("HAND"), zone)]));
        let effect = json!([mv(creatures_in("HAND"), "GRAVEYARD")]);
        let mut l = open(&[guard, ritual(RITE, effect), bear_card()]);
        spawn(&mut l, THING, ZoneId::Battlefield);
        spawn(&mut l, BEAR, ZoneId::Hand(P1));
        l.play(RITE);
        arrived(&l, zone);
    });
}

/// REQ-ING-008, REQ-DSL-009 (CR 405.1): matcher filters that name STACK are not affected.
#[test]
fn req_dsl_009_filters_naming_the_stack_stay_legal() {
    let exile = json!([{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]);
    for filters in [json!({"from": "STACK"}), json!({"to": "STACK"})] {
        let mut r = replacing(OWN, "ZONE_CHANGE", anything(), exile.clone());
        r["match"]["filters"] = filters.clone();
        accepted(&thing(json!([r])));
        let event = json!({"kind": "ZONE_CHANGE", "subject": anything(), "filters": filters});
        accepted(&thing(json!([triggered(OWN, event, json!([gain(1)]))])));
    }
    let mut r = replacing(OWN, "ZONE_CHANGE", anything(), exile);
    r["match"]["filters"] = json!({"from": "STACK", "to": "GRAVEYARD"});
    let mut l = open(&[thing(json!([r])), ritual(VICTIM, json!([gain(10)]))]);
    spawn(&mut l, THING, ZoneId::Battlefield);
    l.play(VICTIM);
    assert_eq!(held(&l, VICTIM), only("exile"));
    assert_eq!(l.counted(), (0, 0), "{:?}", l.faults);
}

/// REQ-DSL-010, REQ-CAST-002 (CR 112.1): exiling a spell with MOVE, without a return.
#[test]
fn req_dsl_010_move_of_a_spell_to_exile_works() {
    let aim = json!({"ref": "TARGET", "slot": 0});
    let mut a = act(OWN, json!([mv(aim, "EXILE")]));
    a["targets"] = json!([target(0, sorceries_on_stack())]);
    let guard = thing(json!([a]));
    accepted(&guard);
    let mut l = open(&[guard, ritual(VICTIM, json!([gain(10)]))]);
    spawn(&mut l, THING, ZoneId::Battlefield);
    l.begin(VICTIM);
    let it = found(&l.t, "battlefield", THING);
    l.activate(it, OWN);
    l.resolve();
    assert_eq!(held(&l, VICTIM), only("exile"));
    assert_eq!(l.life(), (20, 20));
    assert_eq!(l.counted(), (0, 0), "{:?}", l.faults);
}

/// REQ-DSL-010 (CR 610.3): EXILE_UNTIL on a permanent is accepted, exiles it and returns it.
#[test]
fn req_dsl_010_exile_until_on_a_permanent_works() {
    let effect = json!([exile_until(
        creatures_in("BATTLEFIELD"),
        "UNTIL_END_OF_TURN"
    )]);
    let guard = thing(json!([act(OWN, effect)]));
    accepted(&guard);
    let mut l = open(&[guard, bear_card()]);
    spawn(&mut l, THING, ZoneId::Battlefield);
    spawn(&mut l, BEAR, ZoneId::Battlefield);
    let it = found(&l.t, "battlefield", THING);
    l.activate(it, OWN);
    l.resolve();
    assert_eq!(held(&l, BEAR), only("exile"));
    l.until(2, "PRECOMBAT_MAIN", P2, false);
    assert_eq!(held(&l, BEAR), only("battlefield"));
    assert_eq!(l.counted(), (0, 0), "{:?}", l.faults);
}
