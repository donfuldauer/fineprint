// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The default answer for the costs of a spell completes a cast that is made for an alternative
//! cost (REQ-CAST-001, REQ-DSL-014; CR 601.2b, 118.9a, 118.9b). Synthetic definitions only.
use super::host_tests::world;
use super::payments::MAX_DEFAULT_PROBES;
use super::*;
use crate::api::test_support::{P1, defs};
use crate::casting::{CastKind, CastRequest, CastState, PayState};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

/// Puts a creature with this power and the mana cost {3} into `zone` of player 1.
fn put(w: &mut World, zone: ZoneKind, power: i64) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    let mut d = defs().remove(0);
    d.faces[0].power = Some(json!({"LITERAL":power})).map(|p| serde_json::from_value(p).unwrap());
    d.faces[0].mana_cost = ManaCostDSL::parse("{3}").ok();
    Arc::make_mut(&mut w.defs).insert(card, d);
    let id = w
        .zones
        .create_object(&mut w.ids, card, P1, MoveRequest::new(zone))
        .expect("object");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, P1, 0).expect("enters");
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .expect("stamp");
    }
    id
}

fn costs(name: &str, cost: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"k","keyword":name,"params":{"cost":cost}})
}

fn mana(cost: &str) -> Value {
    json!({"cost":"PAY_MANA","mana":cost})
}

/// The main phase of player 1, who has `pool` colorless mana, and a card with this mana cost and
/// these abilities in `zone`: a creature, or a sorcery if it has a spell ability.
fn setup(cost: &str, abilities: Vec<Value>, zone: ZoneKind, pool: usize) -> (World, ObjectId) {
    let (mut w, source) = world(0, 0);
    let id = put(&mut w, zone, 1);
    let card = w.zones.object(id).expect("object").card;
    let face = &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("card")
        .faces[0];
    face.mana_cost = ManaCostDSL::parse(cost).ok();
    let abilities = abilities.into_iter().enumerate().map(|(i, mut a)| {
        a["abilityId"] = json!(format!("k{i}"));
        serde_json::from_value::<AbilityAST>(a).expect("ability")
    });
    face.abilities = abilities.collect();
    if face
        .abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Spell(_)))
    {
        face.card_types = vec!["Sorcery".into()];
        face.subtypes.clear();
        (face.power, face.toughness) = (None, None);
    }
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(3);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    for _ in 0..pool {
        let unit = ManaUnit::new(ManaType::Colorless, source);
        w.mana_pool_mut(P1).add(unit);
    }
    w.play.rules = w.live_rules().expect("rules");
    (w, id)
}

fn request(id: ObjectId, mode: &str) -> CastRequest {
    let kind = CastKind::Spell {
        face_index: 0,
        cast_mode: mode.into(),
    };
    CastRequest {
        caster: P1,
        object: id,
        kind,
    }
}

type Named = Option<(u32, Option<ObjectId>)>;

/// The default answer that the host gives once the spell is on the stack.
fn default(w: &World, id: ObjectId, mode: &str) -> Named {
    let req = request(id, mode);
    let mut w = w.clone();
    w.put_on_stack(&req);
    w.default_cost(&req, &[], &w.cost_spec(&req, &[]))
}

/// Casts the card and gives every question its default answer, but the question for the costs
/// `answer`, if there is one. Returns what the default names and whether the spell is on the stack.
fn cast(w: &World, id: ObjectId, mode: &str, answer: Option<Named>) -> (Vec<Named>, bool) {
    let req = request(id, mode);
    let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.play.reversed = false;
        w.cast(&req, c)
    };
    let mut session = ChoiceSession::start(w.clone(), run).expect("starts");
    let mut named = vec![];
    while let Some(q) = session.pending().cloned() {
        let mut response = q.default_on_timeout.clone();
        if let ChoicePayload::ChooseCostsAndX { .. } = &q.payload
            && q.reason.cr == "CR 601.2b"
            && let ChoiceResponse::ConfigureCosts {
                alternative,
                harmonize,
                ..
            } = &mut response
        {
            named.push(alternative.map(|i| (i, *harmonize)));
            if let Some(answer) = answer
                && named.len() == 1
            {
                (*alternative, *harmonize) = (answer.map(|a| a.0), answer.and_then(|a| a.1));
            }
        }
        session.submit(q.request_id, response).expect("accepted");
    }
    match session.status() {
        Status::Done { state, .. } => {
            let on = !state.play.stack.is_empty();
            assert_eq!(on, !state.play.reversed);
            (named, on)
        }
        s => panic!("{s:?}"),
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 601.2b, 118.9b: every shape of a cast that names its alternative
/// cost is completed by the default, and reversed by an answer that names none.
#[test]
fn req_cast_001_default_completes_the_cast() {
    use ZoneKind::{Exile, Graveyard};
    let k = |name: &str, cost: &str| costs(name, json!([mana(cost)]));
    let short = |name: &str, cost: &str| costs(name, json!(cost));
    let (first, second) = (Some((0, None)), Some((1, None)));
    let rows = [
        ("PLOT", "{9}", vec![k("PLOT", "{2}")], Exile, 0, first),
        ("PLOT", "{9}", vec![short("PLOT", "{2}")], Exile, 0, first),
        (
            "FORETELL",
            "{9}",
            vec![k("FORETELL", "{2}")],
            Exile,
            2,
            first,
        ),
        (
            "FORETELL",
            "{9}",
            vec![short("FORETELL", "{2}")],
            Exile,
            2,
            first,
        ),
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{2}")],
            Graveyard,
            2,
            first,
        ),
        // CR 107.3a, 107.3b: an X in the alternative cost, or only in the mana cost.
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{X}{1}")],
            Graveyard,
            4,
            first,
        ),
        (
            "FLASHBACK",
            "{X}{9}",
            vec![k("FLASHBACK", "{1}")],
            Graveyard,
            1,
            first,
        ),
        // A hybrid symbol is asked for in a question of its own, which names no alternative.
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{2/G}")],
            Graveyard,
            2,
            first,
        ),
        // An additional cost isn't chosen, even if it could be paid.
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{1}"), k("KICKER", "{1}")],
            Graveyard,
            2,
            first,
        ),
        // Two alternatives: the first that can be paid.
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{2}"), k("FLASHBACK", "{1}")],
            Graveyard,
            2,
            first,
        ),
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{7}"), k("FLASHBACK", "{2}")],
            Graveyard,
            2,
            second,
        ),
        // The lowest X counts.
        (
            "FLASHBACK",
            "{9}",
            vec![k("FLASHBACK", "{X}{7}"), k("FLASHBACK", "{X}{2}")],
            Graveyard,
            2,
            second,
        ),
    ];
    for (mode, cost, abilities, zone, pool, expected) in rows {
        let what = format!("{mode} {cost} {}", json!(abilities));
        let (w, id) = setup(cost, abilities, zone, pool);
        assert_eq!(default(&w, id, mode), expected, "{what}");
        let (named, on) = cast(&w, id, mode, None);
        assert_eq!(named[0], expected, "{what}");
        assert!(named[1..].iter().all(Option::is_none), "{what}");
        assert!(on, "{what}");
        let (again, on) = cast(&w, id, mode, Some(None));
        assert!(!on, "{what}");
        assert_eq!(again[0], expected, "{what}");
        // An answer can still name another one.
        let (_, on) = cast(&w, id, mode, Some(first));
        assert_eq!(on, expected == first, "{what}");
    }
}

/// REQ-CAST-001; CR 601.2b, 118.8, 118.9: what costs another card can only be paid with a card
/// that isn't the spell itself.
#[test]
fn req_cast_001_default_does_not_count_the_spell_itself() {
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":{"LITERAL":1},
        "selector":{"zones":["GRAVEYARD"]}});
    let abilities = vec![
        costs("ESCAPE", json!([mana("{1}"), exile])),
        costs("ESCAPE", json!([mana("{2}")])),
    ];
    let (mut w, id) = setup("{9}", abilities, ZoneKind::Graveyard, 2);
    assert_eq!(default(&w, id, "ESCAPE"), Some((1, None)));
    assert_eq!(cast(&w, id, "ESCAPE", None), (vec![Some((1, None))], true));
    put(&mut w, ZoneKind::Graveyard, 1);
    assert_eq!(cast(&w, id, "ESCAPE", None).0[0], Some((0, None)));
}

/// REQ-CAST-001; CR 601.2a, 601.2f: the total cost is determined with the spell on the stack, so a
/// change that counts the cards of the zone it left doesn't count it.
#[test]
fn req_cast_001_default_is_payable_with_the_spell_on_the_stack() {
    let cards = |zone: &str| json!({"COUNT":{"zones":[zone]}});
    let fewer = |zone: &str| {
        json!({"kind":"STATIC","effects":[
            {"type":"RULE","kind":"COST_REDUCTION","genericAmount":cards(zone)}]})
    };
    let gain = json!({"kind":"SPELL","effect":[
        {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
    // The other permanent of the test world takes 2 off for emerge.
    for (kw, zone, name, first, second) in [
        ("FLASHBACK", ZoneKind::Graveyard, "GRAVEYARD", "{3}", "{2}"),
        ("EMERGE", ZoneKind::Hand, "HAND", "{5}", "{4}"),
    ] {
        let cost = |c: &str| {
            let one = mana(c);
            costs(kw, if kw == "EMERGE" { one } else { json!([one]) })
        };
        let abilities = vec![gain.clone(), fewer(name), cost(first), cost(second)];
        let (mut w, id) = setup("{9}", abilities, zone, 2);
        assert_eq!(default(&w, id, kw), Some((1, None)), "{kw}");
        assert_eq!(cast(&w, id, kw, None), (vec![Some((1, None))], true));
        // Another card in the zone still counts.
        put(&mut w, zone, 1);
        assert_eq!(cast(&w, id, kw, None).0[0], Some((0, None)), "{kw}");
    }
}

/// REQ-CAST-001; CR 601.2a, 702.51a, 702.66a: convoke and delve of the spell on the stack count, and
/// delve can't exile the spell itself.
#[test]
fn req_cast_001_default_counts_convoke_and_delve() {
    for (method, zone) in [
        ("CONVOKE", ZoneKind::Battlefield),
        ("DELVE", ZoneKind::Graveyard),
    ] {
        let abilities = vec![
            costs("FLASHBACK", json!([mana("{3}")])),
            costs("FLASHBACK", json!([mana("{2}")])),
            json!({"kind":"KEYWORD","abilityId":"m","keyword":method}),
        ];
        let (mut w, id) = setup("{9}", abilities, ZoneKind::Graveyard, 2);
        // The creature of the test world is no help.
        for id in w.permanents.ids() {
            w.permanents.set_tapped(id, true).expect("taps");
        }
        assert_eq!(default(&w, id, "FLASHBACK"), Some((1, None)), "{method}");
        put(&mut w, zone, 1);
        w.play.rules = w.live_rules().expect("rules");
        assert_eq!(default(&w, id, "FLASHBACK"), Some((0, None)), "{method}");
    }
}

/// REQ-CAST-001; CR 702.180a, 601.2b: harmonize without a creature if that can be paid, else with
/// the first creature that makes it payable, and the first alternative cost comes first.
#[test]
fn req_cast_001_default_names_a_harmonize_creature_if_needed() {
    let harmonize = |cost: &str| costs("HARMONIZE", json!([mana(cost)]));
    let try_it = |abilities: Vec<Value>, pool: usize| {
        let (mut w, id) = setup("{9}", abilities, ZoneKind::Graveyard, pool);
        let ids = [1, 3, 4].map(|n| put(&mut w, ZoneKind::Battlefield, n));
        w.play.rules = w.live_rules().expect("rules");
        let (named, on) = cast(&w, id, "HARMONIZE", None);
        assert_eq!(
            cast(&w, id, "HARMONIZE", Some(None)),
            (named.clone(), false)
        );
        let (alternative, creature) = named[0].expect("an alternative");
        let at = creature.map(|c| ids.iter().position(|i| *i == c).expect("one of them"));
        ((alternative, at), on)
    };
    assert_eq!(try_it(vec![harmonize("{3}")], 3), ((0, None), true));
    assert_eq!(try_it(vec![harmonize("{5}")], 2), ((0, Some(1)), true));
    assert_eq!(try_it(vec![harmonize("{6}")], 2), ((0, Some(2)), true));
    let two = |a, b| vec![harmonize(a), harmonize(b)];
    assert_eq!(try_it(two("{5}", "{1}"), 2), ((0, Some(1)), true));
    assert_eq!(try_it(two("{9}", "{1}"), 2), ((1, None), true));
    // Nothing can be paid: the first one, and the cast is reversed as before.
    assert_eq!(try_it(two("{9}", "{8}"), 2), ((0, None), false));
}

/// REQ-CAST-001; CR 601.2b, 601.2f: the default counts the cost of the mode that was chosen before.
#[test]
fn req_cast_001_default_counts_the_costs_of_the_modes() {
    let gain = json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]);
    let mode = |id: &str, cost: &str| json!({"id":id,"cost":[mana(cost)],"effect":gain});
    let try_it = |cost: &str| {
        let abilities = vec![
            json!({"kind":"SPELL","effect":[],
                "modes":{"min":1,"max":1,"modes":[mode("a", cost)]}}),
            costs("FLASHBACK", json!([mana("{2}")])),
            costs("FLASHBACK", json!([mana("{1}")])),
        ];
        let (w, id) = setup("{9}", abilities, ZoneKind::Graveyard, 2);
        cast(&w, id, "FLASHBACK", None)
    };
    assert_eq!(try_it("{0}"), (vec![Some((0, None))], true));
    assert_eq!(try_it("{1}"), (vec![Some((1, None))], true));
}

/// REQ-CAST-001; CR 601.2b, 601.2f: a cost that a sacrifice reduces enough can be paid.
#[test]
fn req_cast_001_default_counts_the_sacrifice_for_emerge() {
    let all = ["{9}", "{4}", "{1}"].map(|cost| costs("EMERGE", mana(cost)));
    let (mut w, id) = setup("{9}", all.into(), ZoneKind::Hand, 1);
    // The other permanent of the test world costs less than {3}.
    assert_eq!(default(&w, id, "EMERGE"), Some((2, None)));
    put(&mut w, ZoneKind::Battlefield, 1);
    w.play.rules = w.live_rules().expect("rules");
    assert_eq!(default(&w, id, "EMERGE"), Some((1, None)));
}

/// REQ-CAST-001; CR 118.9b: a cast that lists no alternative cost has the mana cost as its default.
#[test]
fn req_cast_001_default_of_an_ordinary_cast_is_the_mana_cost() {
    let kicker = costs("KICKER", json!([mana("{1}")]));
    let (w, id) = setup("{1}", vec![kicker], ZoneKind::Hand, 2);
    assert_eq!(default(&w, id, "NORMAL"), None);
    assert_eq!(cast(&w, id, "NORMAL", None), (vec![None], true));
}

/// REQ-CAST-001 (R12): the search tries a fixed number of costs, however many alternatives,
/// creatures and sacrifices there are. Then the default is the first alternative.
#[test]
fn req_cast_001_default_is_found_with_bounded_work() {
    let flashback = |n: usize, payable: usize| {
        let cost = |i| if i == payable { "{1}" } else { "{9}" };
        let all = (0..n).map(|i| costs("FLASHBACK", json!([mana(cost(i))])));
        let (w, id) = setup("{9}", all.collect(), ZoneKind::Graveyard, 1);
        default(&w, id, "FLASHBACK")
    };
    let last = MAX_DEFAULT_PROBES - 1;
    assert_eq!(flashback(last + 2, last), Some((last as u32, None)));
    assert_eq!(flashback(last + 2, last + 1), Some((0, None)));

    let harmonize = |n: usize, strong: usize| {
        let ability = costs("HARMONIZE", json!([mana("{9}")]));
        let (mut w, id) = setup("{9}", vec![ability], ZoneKind::Graveyard, 1);
        let power = |i| if i == strong { 8 } else { 1 };
        let ids: Vec<_> = (0..n)
            .map(|i| put(&mut w, ZoneKind::Battlefield, power(i)))
            .collect();
        w.play.rules = w.live_rules().expect("rules");
        let (_, found) = default(&w, id, "HARMONIZE").expect("an alternative");
        found.map(|c| ids.iter().position(|i| *i == c).expect("one of them"))
    };
    // The first probe is without a creature.
    assert_eq!(harmonize(300, last - 1), Some(last - 1));
    assert_eq!(harmonize(300, last), None);

    let emerge = |n: usize| {
        let all = ["{12}", "{1}"].map(|cost| costs("EMERGE", mana(cost)));
        let (mut w, id) = setup("{9}", all.into(), ZoneKind::Hand, 1);
        for _ in 0..n {
            put(&mut w, ZoneKind::Battlefield, 1);
        }
        w.play.rules = w.live_rules().expect("rules");
        default(&w, id, "EMERGE")
    };
    assert_eq!(emerge(10), Some((1, None)));
    assert_eq!(emerge(300), Some((0, None)));

    // An attempt without a sacrifice counts too. The other permanent of the test world comes
    // first and is not enough, so {4} needs the second one: 1 + 60 attempts and 3 more, or one
    // creature too many.
    let second = |n: usize| {
        let all = ["{12}", "{4}"].map(|cost| costs("EMERGE", mana(cost)));
        let (mut w, id) = setup("{9}", all.into(), ZoneKind::Hand, 1);
        for _ in 0..n {
            put(&mut w, ZoneKind::Battlefield, 1);
        }
        w.play.rules = w.live_rules().expect("rules");
        default(&w, id, "EMERGE")
    };
    assert_eq!(second(MAX_DEFAULT_PROBES - 5), Some((1, None)));
    assert_eq!(second(MAX_DEFAULT_PROBES - 4), Some((0, None)));
}

/// REQ-CAST-001; CR 601.2b, 601.2f, 702.48a, 702.119a: whether a cast is offered doesn't depend on
/// how many permanents are tried before the one whose sacrifice makes it payable.
#[test]
fn req_cast_001_cast_is_offered_for_any_sacrifice() {
    let offering = json!({"kind":"KEYWORD","abilityId":"k","keyword":"OFFERING",
        "params":{"quality":{"pred":"IS_CREATURE"}}});
    for (mode, cost, ability) in [
        ("EMERGE", "{20}", costs("EMERGE", mana("{9}"))),
        ("NORMAL", "{9}", offering),
    ] {
        let (mut w, id) = setup(cost, vec![ability], ZoneKind::Hand, 1);
        for _ in 0..MAX_DEFAULT_PROBES + 6 {
            put(&mut w, ZoneKind::Battlefield, 1);
        }
        w.play.rules = w.live_rules().expect("rules");
        let offered = |w: &World| {
            let actions = w.priority_actions(P1);
            actions.into_iter().any(|a| {
                matches!(a, ChoiceResponse::InitiateCast { object, cast_mode, .. }
                    if object == id && cast_mode == mode)
            })
        };
        assert!(!offered(&w), "{mode}");
        let big = put(&mut w, ZoneKind::Battlefield, 1);
        let card = w.zones.object(big).expect("object").card;
        let defs = Arc::make_mut(&mut w.defs);
        defs.get_mut(&card).expect("card").faces[0].mana_cost = ManaCostDSL::parse("{8}").ok();
        w.play.rules = w.live_rules().expect("rules");
        assert!(offered(&w), "{mode}");
    }
}

/// Casts the card for its mana cost with these additional costs, if the costs are asked for.
/// Returns the additional costs that the question lists and the finished state.
fn listed(w: &World, id: ObjectId, pay: &[u32]) -> (Option<Vec<String>>, World) {
    let req = request(id, "NORMAL");
    let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.play.reversed = false;
        w.cast(&req, c)
    };
    let mut session = ChoiceSession::start(w.clone(), run).expect("starts");
    let mut asked = None;
    while let Some(q) = session.pending().cloned() {
        let mut response = q.default_on_timeout.clone();
        if let ChoicePayload::ChooseCostsAndX {
            additional_costs, ..
        } = &q.payload
            && let ChoiceResponse::ConfigureCosts { additional, .. } = &mut response
        {
            asked = Some(additional_costs.clone());
            *additional = pay.to_vec();
        }
        session.submit(q.request_id, response).expect("accepted");
    }
    match session.status() {
        Status::Done { state, .. } => (asked, state.clone()),
        s => panic!("{s:?}"),
    }
}

/// Gives player 1 another permanent with this mana ability.
fn put_source(w: &mut World, cost: Value, effect: Value) {
    let id = put(w, ZoneKind::Battlefield, 1);
    let card = w.zones.object(id).expect("object").card;
    let face = &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("card")
        .faces[0];
    face.card_types = vec!["Land".into()];
    face.subtypes.clear();
    (face.power, face.toughness) = (None, None);
    let ability = json!({"kind":"ACTIVATED","abilityId":"m","isManaAbility":true,
        "cost":cost,"effect":effect});
    face.abilities = vec![serde_json::from_value(ability).expect("ability")];
    w.play.rules = w.live_rules().expect("rules");
}

fn add(mana: &str) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":mana}})
}

/// REQ-CAST-001; CR 601.2b, 601.2h: an additional cost that can't be paid on top of the rest of the
/// price isn't asked for, and the spell is cast without it.
#[test]
fn req_cast_001_an_unpayable_additional_cost_is_not_asked_for() {
    let kicker = || vec![costs("KICKER", json!([mana("{4}")]))];
    for pool in 1..=6 {
        let (w, id) = setup("{1}", kicker(), ZoneKind::Hand, pool);
        let (asked, done) = listed(&w, id, &[]);
        assert_eq!(asked.is_some(), pool >= 5, "{pool}");
        assert_eq!((done.play.stack.len(), done.play.reversed), (1, false));
        assert_eq!(done.mana_pool(P1).len(), pool - 1);
    }
    // CR 601.2f: a reduction of the total counts.
    let mut abilities = kicker();
    abilities.push(json!({"kind":"STATIC","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},"genericAmount":{"LITERAL":2}}]}));
    let (w, id) = setup("{1}", abilities, ZoneKind::Hand, 3);
    assert!(listed(&w, id, &[]).0.is_some());
    // An X is still asked for.
    let (w, id) = setup("{X}{1}", kicker(), ZoneKind::Hand, 3);
    assert_eq!(listed(&w, id, &[]).0, Some(vec![]));
}

/// REQ-CAST-001; CR 601.2b: only the costs that can be paid are listed, and an answer names them by
/// their place in that list.
#[test]
fn req_cast_001_only_payable_additional_costs_are_listed() {
    let abilities = vec![
        costs("KICKER", json!([mana("{9}")])),
        costs("BUYBACK", json!([mana("{2}")])),
    ];
    let (w, id) = setup("{1}", abilities, ZoneKind::Hand, 4);
    let (asked, done) = listed(&w, id, &[0]);
    assert_eq!(asked, Some(vec!["BUYBACK".to_owned()]));
    assert_eq!((done.play.stack.len(), done.mana_pool(P1).len()), (1, 1));

    // CR 702.33c: as often as it can be paid.
    let multi = json!({"kind":"KEYWORD","keyword":"KICKER",
        "params":{"cost":[mana("{2}")],"multi":true}});
    for (pool, times) in [(2, 0), (3, 1), (6, 2), (7, 3)] {
        let (w, id) = setup("{1}", vec![multi.clone()], ZoneKind::Hand, pool);
        let asked = listed(&w, id, &[]).0;
        assert_eq!(asked.map_or(0, |l| l.len()), times, "{pool}");
    }
}

/// REQ-CAST-001; CR 118.3, 702.166a: a cost in objects counts what there is to pay it with.
#[test]
fn req_cast_001_additional_costs_in_objects_need_the_objects() {
    let bargain = json!({"kind":"KEYWORD","keyword":"BARGAIN"});
    let (mut w, id) = setup("{1}", vec![bargain], ZoneKind::Hand, 1);
    assert_eq!(listed(&w, id, &[]).0, None);
    let other = put(&mut w, ZoneKind::Battlefield, 1);
    let card = w.zones.object(other).expect("object").card;
    Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("card")
        .faces[0]
        .card_types = vec!["Artifact".into()];
    w.play.rules = w.live_rules().expect("rules");
    let (asked, done) = listed(&w, id, &[0]);
    assert_eq!(asked, Some(vec!["BARGAIN".to_owned()]));
    assert!(done.permanents.get(other).is_none());

    // CR 702.48a: the test world has one creature, so that only one of two offerings can be paid.
    let offering = json!({"kind":"KEYWORD","keyword":"OFFERING",
        "params":{"quality":{"pred":"IS_CREATURE"}}});
    let (mut w, id) = setup("{1}", vec![offering.clone(), offering], ZoneKind::Hand, 1);
    let creature = put(&mut w, ZoneKind::Battlefield, 1);
    for other in w.permanents.ids() {
        if other != creature {
            let card = w.zones.object(other).expect("object").card;
            Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("card")
                .faces[0]
                .card_types = vec!["Artifact".into()];
        }
    }
    w.play.rules = w.live_rules().expect("rules");
    let (asked, done) = listed(&w, id, &[1]);
    assert_eq!(asked.map(|l| l.len()), Some(2));
    assert!(done.permanents.get(creature).is_none());
    assert_eq!(done.play.stack.len(), 1);
}

/// REQ-CAST-001; CR 601.2g: mana that the player can still make counts, also for life. A mana
/// ability that only the player can decide on leaves the question as it is.
#[test]
fn req_cast_001_additional_costs_count_mana_abilities() {
    let kicker = || vec![costs("KICKER", json!([mana("{1}{R}")]))];
    let tap = || json!([{"cost":"TAP_SOURCE"}]);
    let life = || json!([{"cost":"TAP_SOURCE"},{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]);
    let either = || {
        json!([{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":[
            {"id":"r","effect":[add("{R}")]},{"id":"w","effect":[add("{W}")]}]}])
    };
    let sacrifice = json!([{"cost":"SACRIFICE","count":{"LITERAL":1},
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]);
    for (what, pool, cost, effect, expected) in [
        ("red", 2, tap(), json!([add("{R}")]), true),
        ("white", 2, tap(), json!([add("{W}")]), false),
        ("too little", 1, tap(), json!([add("{R}")]), false),
        ("life", 2, life(), json!([add("{R}")]), true),
        ("life, too little", 1, life(), json!([add("{R}")]), false),
        ("life, a choice", 2, life(), either(), true),
        ("life, a choice, too little", 1, life(), either(), false),
        ("by hand", 0, sacrifice, json!([add("{R}")]), true),
    ] {
        let (mut w, id) = setup("{1}", kicker(), ZoneKind::Hand, pool);
        put_source(&mut w, cost, effect);
        let req = request(id, "NORMAL");
        w.put_on_stack(&req);
        let spec = w.cost_spec(&req, &[]);
        assert_eq!(spec.additional_costs.len(), 1);
        let found = w.payable_additional(&req, &[], &spec);
        assert_eq!(!found.is_empty(), expected, "{what}");
    }
}
