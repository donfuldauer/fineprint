// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cast in a mode that only an alternative cost allows is completed by the default answer of
//! `CHOOSE_COSTS_AND_X`, whether a player submits it or a timeout does (REQ-CAST-001,
//! REQ-DSL-014; CR 601.2b, 118.9a, 118.9b; issues #450, #500). Black-box: public engine API and
//! DSL JSON only; synthetic cards.

#[path = "spec_api_casting_leads_support.rs"]
mod leads;

use fineprint_base::ids::ObjectId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::mana::{ManaType, ManaUnit};
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use leads::*;
use serde_json::{Value, json};

const SPELL: &str = "test.spell";
const BODY: &str = "test.body";

// ---------------------------------------------------------------------------------------------
// Cases.

/// How the spell gets to the point where only an alternative cost allows casting it.
#[derive(Clone, Copy, PartialEq)]
enum Route {
    /// Exiled from the hand by the plot special action, cast in a later turn.
    Plot,
    /// Exiled face down from the hand by the foretell special action, cast in a later turn.
    Foretell,
    /// Cast from the graveyard in this cast mode.
    Graveyard(&'static str),
}

struct Case {
    name: &'static str,
    route: Route,
    printed: &'static str,
    /// The keyword abilities of the spell: keyword and parameters.
    keywords: Vec<(&'static str, Value)>,
    /// Player 1's mana pool when the spell is cast.
    pool: Vec<ManaUnit>,
    /// A creature with power 2 is on the battlefield.
    body: bool,
    /// The mana that may be left after a completed cast.
    left: &'static [i64],
}

fn cost(mana_cost: &str) -> Value {
    json!({"cost": [mana(mana_cost)]})
}
fn colored(color: ManaType, n: usize) -> Vec<ManaUnit> {
    vec![ManaUnit::new(color, ObjectId::new(1)); n]
}
fn graveyard(
    name: &'static str,
    keywords: Vec<(&'static str, Value)>,
    pool: usize,
    left: &'static [i64],
) -> Case {
    Case {
        name,
        route: Route::Graveyard(keywords[0].0),
        printed: "{9}",
        keywords,
        pool: units(pool, &[]),
        body: false,
        left,
    }
}
fn set_aside(name: &'static str, route: Route, word: &'static str, params: Value) -> Case {
    Case {
        name,
        route,
        printed: "{9}",
        keywords: vec![(word, params)],
        pool: units(if route == Route::Foretell { 1 } else { 0 }, &[]),
        body: false,
        left: &[0],
    }
}

/// The cases of the first requirement.
fn plot_string() -> Case {
    set_aside(
        "plot, string cost",
        Route::Plot,
        "PLOT",
        json!({"cost": "{0}"}),
    )
}
fn plot_list() -> Case {
    set_aside("plot, list cost", Route::Plot, "PLOT", cost("{0}"))
}
fn foretell() -> Case {
    set_aside("foretell", Route::Foretell, "FORETELL", cost("{1}"))
}
fn flashback() -> Case {
    graveyard("flashback", vec![("FLASHBACK", cost("{1}"))], 1, &[0])
}
/// The cases of the second requirement.
fn x_alternative() -> Case {
    // X may be any value that can be paid.
    graveyard(
        "flashback {X}",
        vec![("FLASHBACK", cost("{X}"))],
        3,
        &[0, 1, 2, 3],
    )
}
fn kicked() -> Case {
    graveyard(
        "flashback with kicker",
        vec![("FLASHBACK", cost("{1}")), ("KICKER", cost("{1}"))],
        2,
        &[0, 1],
    )
}
fn plot_kicked() -> Case {
    let mut c = set_aside("plot with kicker", Route::Plot, "PLOT", cost("{0}"));
    c.keywords.push(("KICKER", cost("{1}")));
    c
}
fn harmonize() -> Case {
    graveyard("harmonize", vec![("HARMONIZE", cost("{2}"))], 2, &[0])
}
fn two_alternatives() -> Case {
    graveyard(
        "two alternatives",
        vec![("FLASHBACK", cost("{1}")), ("FLASHBACK", cost("{2}"))],
        2,
        &[0, 1],
    )
}
fn hybrid() -> Case {
    let mut c = graveyard("hybrid", vec![("FLASHBACK", cost("{G/U}"))], 0, &[1]);
    c.pool = [colored(ManaType::Green, 1), colored(ManaType::Blue, 1)].concat();
    c
}
fn printed_x() -> Case {
    let mut c = graveyard(
        "printed {X}, flashback {1}",
        vec![("FLASHBACK", cost("{1}"))],
        1,
        &[0],
    );
    c.printed = "{X}";
    c
}
/// The cases of the third requirement.
fn only_second_payable() -> Case {
    graveyard(
        "only the second alternative is payable",
        vec![("FLASHBACK", cost("{9}")), ("FLASHBACK", cost("{1}"))],
        1,
        &[0],
    )
}
fn harmonize_only_by_tapping(spell_cost: &'static str, pool: usize) -> Case {
    let mut c = graveyard(
        "harmonize by tapping",
        vec![("HARMONIZE", cost(spell_cost))],
        pool,
        &[0],
    );
    c.body = true;
    c
}

// ---------------------------------------------------------------------------------------------
// The match.

/// "You gain 1 life." with the keywords of the case.
fn spell(case: &Case) -> CardDefinitionDSL {
    let mut abilities: Vec<Value> = case
        .keywords
        .iter()
        .enumerate()
        .map(|(i, (word, params))| keyword(&format!("k{i}"), word, params.clone()))
        .collect();
    abilities.push(json!({"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}));
    card(SPELL, "Sorcery", &[], case.printed, json!(abilities))
}

struct Match {
    t: Table,
    spell: ObjectId,
}

/// Player 1 has priority and may cast the spell in the mode of the route.
fn prepare(case: &Case) -> Match {
    let mut t = game(vec![spell(case), creature(BODY, 2)]);
    if case.body {
        field(&mut t, BODY);
    }
    let (spell, mode) = match case.route {
        Route::Plot | Route::Foretell => {
            let word = if case.route == Route::Plot {
                "PLOT"
            } else {
                "FORETELL"
            };
            let card = in_hand(&mut t, SPELL);
            pool(&mut t, units(2, &[]));
            let action = actions(&t)
                .into_iter()
                .find(|a| {
                    matches!(a, R::SpecialAction { kind, object } if *object == card && kind == word)
                })
                .unwrap_or_else(|| {
                    panic!("{}: no {word} action: {:?}", case.name, actions(&t))
                });
            submit(&mut t, action);
            finish(&mut t);
            until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
            (found(&t, "exile", SPELL), word)
        }
        Route::Graveyard(mode) => (put(&mut t, SPELL, ZoneId::Graveyard(P1), P1), mode),
    };
    pool(&mut t, case.pool.clone());
    assert!(
        modes(&t, spell).iter().any(|m| m == mode),
        "{}: {mode} is not offered: {:?}",
        case.name,
        modes(&t, spell)
    );
    cast(&mut t, spell, mode);
    Match { t, spell }
}

/// The open question is the cost question, and it lists an alternative cost.
fn cost_question(case: &Case, t: &Table) -> PendingChoiceRequest {
    let q = t.request();
    assert_eq!(q.chooser, P1, "{}", case.name);
    let ChoicePayload::ChooseCostsAndX {
        ref alternative_costs,
        ..
    } = q.payload
    else {
        panic!("{}: CHOOSE_COSTS_AND_X is not asked: {q:?}", case.name)
    };
    assert!(!alternative_costs.is_empty(), "{}: {q:?}", case.name);
    assert!(q.validate(&q.default_on_timeout).is_ok(), "{q:?}");
    q
}

#[derive(Clone, Copy, Debug)]
enum How {
    Submit,
    Timeout,
}

/// Gives the pending question its default answer.
fn default_answer(t: &mut Table, how: How) {
    let q = t.request();
    match how {
        How::Submit => {
            submit(t, q.default_on_timeout);
        }
        How::Timeout => {
            let result = t.engine.submit_timeout(t.session, q.chooser).unwrap();
            assert!(result.game_over.is_none(), "{result:?}");
        }
    }
}

/// Casts the spell, answering every question with its default, and resolves it.
fn run(case: &Case, how: How) -> Match {
    let mut m = prepare(case);
    cost_question(case, &m.t);
    for _ in 0..10 {
        if has_priority(&m.t) {
            break;
        }
        default_answer(&mut m.t, how);
    }
    assert!(has_priority(&m.t), "{}: {:?}", case.name, m.t.request());
    settle(&mut m.t);
    m
}

/// Where the spell is.
fn place(t: &Table) -> &'static str {
    ["hands", "stack", "battlefield", "exile", "graveyards"]
        .into_iter()
        .find(|zone| find(t, zone, SPELL).is_some())
        .unwrap_or("nowhere")
}

/// The spell was cast and has resolved: its effect happened, the alternative cost was paid and
/// the card left the zone it was cast from.
fn assert_completed(case: &Case, how: How, t: &Table) {
    let what = format!("{}, {how:?}", case.name);
    assert_eq!(t.life(1), 21, "{what}: the spell did not resolve");
    let zone = match case.route {
        Route::Plot | Route::Foretell => "graveyards",
        // CR 702.34a, 702.180a: exiled instead of going anywhere else from the stack.
        Route::Graveyard(_) => "exile",
    };
    assert_eq!(place(t), zone, "{what}");
    assert_eq!(stack(t), 0, "{what}");
    assert!(
        case.left.contains(&mana_left(t)),
        "{what}: mana left {}",
        mana_left(t)
    );
}

/// Both ways of giving the default complete the cast.
fn default_completes(case: Case) {
    for how in [How::Submit, How::Timeout] {
        let m = run(&case, how);
        assert_completed(&case, how, &m.t);
    }
}

/// An explicit answer that names no alternative cost reverses the cast (CR 601.2b, 118.9b).
fn no_alternative_reverses(case: Case) {
    let mut m = prepare(&case);
    let q = cost_question(&case, &m.t);
    let before = (place(&m.t), mana_left(&m.t), m.t.life(1));
    let mut answer = q.default_on_timeout.clone();
    let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer else {
        panic!("{answer:?}")
    };
    *alternative = None;
    assert!(q.validate(&answer).is_ok(), "{}: {q:?}", case.name);
    submit(&mut m.t, answer);
    // A hybrid symbol may still be asked for; its default does not bring an alternative back.
    for _ in 0..10 {
        if has_priority(&m.t) {
            break;
        }
        default_answer(&mut m.t, How::Submit);
    }
    assert!(has_priority(&m.t), "{}: {:?}", case.name, m.t.request());
    assert_eq!(m.t.request().chooser, P1, "{}", case.name);
    assert_eq!(stack(&m.t), 0, "{}", case.name);
    assert_eq!(
        (place(&m.t), mana_left(&m.t), m.t.life(1)),
        before,
        "{}: not reversed",
        case.name
    );
    assert_eq!(find(&m.t, before.0, SPELL), Some(m.spell), "{}", case.name);
}

// ---------------------------------------------------------------------------------------------
// 1. Plot, foretell and flashback.

/// REQ-CAST-001, REQ-DSL-014, CR 601.2b, 118.9a, 702.170d: a plotted card whose plot cost is
/// written as a string is cast by the default answer.
#[test]
fn req_cast_001_req_dsl_014_default_completes_plot_string_cost() {
    default_completes(plot_string());
}
/// REQ-CAST-001, REQ-DSL-014, CR 601.2b, 118.9a, 702.170d: the same for the list form.
#[test]
fn req_cast_001_default_completes_plot_list_cost() {
    default_completes(plot_list());
}
/// REQ-CAST-001, CR 601.2b, 118.9a, 702.143a: a foretold card.
#[test]
fn req_cast_001_default_completes_foretell() {
    default_completes(foretell());
}
/// REQ-CAST-001, CR 601.2b, 118.9a, 702.34a: flashback from the graveyard.
#[test]
fn req_cast_001_default_completes_flashback() {
    default_completes(flashback());
}

// ---------------------------------------------------------------------------------------------
// 2. Other parts of the cost question.

/// REQ-CAST-001, CR 601.2b, 107.3b: an alternative cost with X.
#[test]
fn req_cast_001_default_completes_an_alternative_with_x() {
    default_completes(x_alternative());
}
/// REQ-CAST-001, CR 601.2b, 702.33a: an additional cost (kicker) beside the alternative.
#[test]
fn req_cast_001_default_completes_with_kicker() {
    default_completes(kicked());
    default_completes(plot_kicked());
}
/// REQ-CAST-001, CR 601.2b, 702.180a: harmonize paid with mana.
#[test]
fn req_cast_001_default_completes_harmonize() {
    default_completes(harmonize());
}
/// REQ-CAST-001, CR 601.2b, 118.9a: two alternative costs, both payable; one is paid.
#[test]
fn req_cast_001_default_completes_two_alternatives() {
    default_completes(two_alternatives());
}
/// REQ-CAST-001, CR 601.2b, 107.4e: a hybrid alternative cost with mana of both colors.
#[test]
fn req_cast_001_default_completes_a_hybrid_alternative() {
    default_completes(hybrid());
}
/// REQ-CAST-001, CR 601.2b, 107.3b, 118.9: a printed {X} with an alternative cost without X.
#[test]
fn req_cast_001_default_completes_printed_x_with_an_x_free_alternative() {
    default_completes(printed_x());
}

/// REQ-CAST-001, CR 601.2b, 118.9a, 118.9b: an explicit answer without an alternative cost is
/// not replaced by the default: the cast is reversed. (A control: this holds without the fix.)
#[test]
fn req_cast_001_explicit_answer_without_an_alternative_reverses() {
    for case in [
        plot_string(),
        plot_list(),
        foretell(),
        flashback(),
        x_alternative(),
        kicked(),
        plot_kicked(),
        harmonize(),
        two_alternatives(),
        hybrid(),
        printed_x(),
        only_second_payable(),
        harmonize_only_by_tapping("{2}", 0),
    ] {
        no_alternative_reverses(case);
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Only one way to pay.

/// REQ-CAST-001, CR 601.2b, 118.9a: of two alternative costs only the second can be paid; the
/// default picks a payable one.
#[test]
fn req_cast_001_default_completes_when_only_the_second_alternative_is_payable() {
    default_completes(only_second_payable());
}
/// REQ-CAST-001, CR 601.2b, 702.180a, 702.180b: harmonize that can be paid only by tapping a
/// creature: the default taps it.
#[test]
fn req_cast_001_default_completes_harmonize_payable_only_by_tapping() {
    for (spell_cost, mana_in_pool) in [("{2}", 0), ("{3}", 1)] {
        for how in [How::Submit, How::Timeout] {
            let case = harmonize_only_by_tapping(spell_cost, mana_in_pool);
            let m = run(&case, how);
            assert_completed(&case, how, &m.t);
            let body = &m.t.objects("battlefield", BODY)[0];
            assert_eq!(body["status"]["tapped"], true, "{spell_cost}, {how:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 4. Hidden information.

/// What the opponent and a spectator see and are told.
fn public(t: &Table) -> Vec<String> {
    [Viewer::Player(P2), Viewer::Spectator]
        .into_iter()
        .flat_map(|viewer| {
            let view = seen_by(t, viewer).to_string();
            let events = json!(t.engine.get_domain_events(t.session, viewer).unwrap()).to_string();
            [view, events]
        })
        .collect()
}
fn assert_no_request(case: &Case, t: &Table) {
    const WORDS: [&str; 8] = [
        "CHOOSE_COSTS_AND_X",
        "ChooseCostsAndX",
        "CONFIGURE_COSTS",
        "ConfigureCosts",
        "defaultOnTimeout",
        "default_on_timeout",
        "alternativeCosts",
        "alternative_costs",
    ];
    for seen in public(t) {
        for word in WORDS {
            assert!(!seen.contains(word), "{}: {word} in {seen}", case.name);
        }
    }
}

/// REQ-CAST-001, CR 601.2b (REQ-CORE-004 redaction): neither the cost question nor its default
/// appears in another viewer's view or event log, while it is open and after the default. (A
/// control: it does not depend on the cast being completed.)
#[test]
fn req_cast_001_other_viewers_do_not_get_the_request_or_its_default() {
    for case in [
        plot_list(),
        foretell(),
        flashback(),
        harmonize_only_by_tapping("{2}", 0),
    ] {
        for how in [How::Submit, How::Timeout] {
            let mut m = prepare(&case);
            cost_question(&case, &m.t);
            assert_no_request(&case, &m.t);
            default_answer(&mut m.t, how);
            assert_no_request(&case, &m.t);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Determinism and replay.

fn omniscient(t: &Table) -> Value {
    let view = t.view();
    assert!(!view["stateHash"].is_null());
    view
}

/// REQ-CAST-001, REQ-DSL-014, REQ-CORE-001, CR 601.2b: the same seed and default answers give
/// the same state, and the replay log of the match loads to that state.
#[test]
fn req_cast_001_default_answers_are_deterministic_and_replay() {
    for make in [plot_string, plot_list, foretell, flashback, harmonize] {
        for how in [How::Submit, How::Timeout] {
            let case = make();
            let first = run(&case, how);
            assert_completed(&case, how, &first.t);
            let second = run(&case, how);
            assert_eq!(
                omniscient(&second.t),
                omniscient(&first.t),
                "{}, {how:?}",
                case.name
            );

            let log = first.t.engine.export_replay_log(first.t.session).unwrap();
            let definitions: Vec<CardDefinitionDSL> = [SPELL, BODY, FILLER]
                .iter()
                .filter_map(|id| first.t.engine.card_definition(id).cloned())
                .collect();
            let mut engine = RulesEngine::new();
            let loaded = engine
                .load_replay_log(&log, &definitions, None)
                .expect("the log loads");
            assert!(loaded.drift.is_empty(), "{:?}", loaded.drift);
            assert_eq!(loaded.state_hash.as_deref(), Some(log.final_state_hash()));
            let session = loaded.session.expect("a session");
            let replayed = json!(engine.get_omniscient_state(session).unwrap());
            assert_eq!(replayed, omniscient(&first.t), "{}, {how:?}", case.name);
        }
    }
}
