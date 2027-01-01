// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-005, REQ-ING-006, REQ-ING-008, REQ-ING-014. Import a synthetic land
//! without intrinsic abilities, then use its compiled definition in a live match.

use fineprint_base::ids::PlayerId;
use fineprint_core::{
    api::{CardDatabaseArtifact, IRulesEngine, MatchConfig, PlayerAction, RulesEngine},
    choice::{ChoicePayload, ChoiceResponse},
    format::{DeckEntry, DeckSubmission, preset},
    sandbox::{SandboxCommand, SandboxRequest},
    view::Viewer,
    zones::{Position, ZoneId},
};
use fineprint_dsl::{card::SupportStatus, vocab::RulesVocabulary};
use fineprint_ingest::{
    artifact::{Printings, encode},
    grammar::Grammar,
    import::normalize::normalize_card,
    status::{Build, Overrides, build},
    tests::run_smoke,
    tokenize::TokenizerConfig,
};
use serde_json::json;
use std::collections::BTreeMap;

const ID: &str = "00000000-0000-0000-0000-000000000911";
const FIRST: PlayerId = PlayerId::new(1);

fn import(text: &str) -> Build {
    import_land(ID, text)
}

fn import_land(id: &str, text: &str) -> Build {
    let raw = json!({"oracle_id": id, "name": "Synthetic Output", "layout": "normal",
        "type_line": "Land", "mana_cost": "", "oracle_text": text});
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let records = [normalize_card(&raw).unwrap()];
    build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap()
}

fn config() -> MatchConfig {
    let mut format = preset("core-duel").unwrap();
    format.format_id = "test.mana".into();
    format.deck.min_main = 12;
    format.deck.max_copies = 12;
    format.banlist_ref = None;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: vec![DeckEntry {
            card_def_id: ID.into(),
            count: 12,
        }],
        sideboard: vec![],
    };
    MatchConfig {
        format,
        decks: vec![deck; 2],
        starting_player: Some(FIRST),
    }
}

/// CR 605.3b, REQ-API-002. Use the actions the client is offered, and stop
/// before passing priority after activation so the mana remains in the pool.
fn activate(engine: &mut RulesEngine) -> fineprint_core::api::MatchSessionId {
    activate_once(engine, false)
}
fn activate_once(
    engine: &mut RulesEngine,
    repeatable: bool,
) -> fineprint_core::api::MatchSessionId {
    let cfg = config();
    let validation = engine.validate_deck(&cfg.decks[0], &cfg.format);
    assert!(
        validation.valid && validation.warnings.is_empty(),
        "{validation:?}"
    );
    let session = engine.create_match(cfg, 7).unwrap();
    let mut played = false;
    let mut activated = false;
    for _ in 0..60 {
        let req = engine.get_pending_choice(session).unwrap().unwrap();
        let response = match &req.payload {
            ChoicePayload::MulliganDecision { .. } => ChoiceResponse::KeepHand { bottom: vec![] },
            ChoicePayload::PriorityAction { actions, .. } if activated => {
                assert_eq!(req.chooser, FIRST);
                assert_eq!(
                    repeatable,
                    actions
                        .iter()
                        .any(|a| matches!(a, ChoiceResponse::Activate { .. }))
                );
                return session;
            }
            ChoicePayload::PriorityAction { actions, .. } if played => {
                activated = true;
                actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::Activate { .. }))
                    .expect("the land must offer its printed ability")
                    .clone()
            }
            ChoicePayload::PriorityAction { actions, .. } => {
                if let Some(play) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
                {
                    assert_eq!(req.chooser, FIRST);
                    played = true;
                    play.clone()
                } else {
                    ChoiceResponse::PassPriority
                }
            }
            _ => req.default_on_timeout.clone(),
        };
        let action = PlayerAction::Respond {
            request_id: req.request_id,
            response,
        };
        engine.submit_action(session, req.chooser, action).unwrap();
    }
    panic!("no activation resolved");
}

/// REQ-ING-008, REQ-API-005, CR 106.4, 605.3b. Repeated symbols produce separate
/// units and mixed symbols retain their colors, including on strict replay.
#[test]
fn fixed_outputs_survive_the_database_and_replay() {
    for (symbols, expected) in [
        ("{W}", vec![("W", 1)]),
        ("{C}{C}", vec![("C", 2)]),
        ("{U}{G}{U}", vec![("U", 2), ("G", 1)]),
    ] {
        let built = import(&format!("{{T}}: Add {symbols}."));
        let def = &built.definitions[ID];
        assert_eq!(
            def.support_status,
            SupportStatus::AutoParsed,
            "{symbols}: {:?}",
            built.issues
        );
        assert!(def.known_gaps.is_none());
        run_smoke(def).unwrap();
        let bytes = encode(&built, &Printings::new()).unwrap();
        let db = CardDatabaseArtifact::from_bytes(&bytes).unwrap();
        let mut e = RulesEngine::new();
        let report = e.register_card_database(db);
        assert!(report.rejected.is_empty(), "{report:?}");
        let s = activate(&mut e);
        let view = e.get_player_view(s, Viewer::Player(FIRST)).unwrap();
        assert!(view.zones.stack.is_empty());
        assert!(view.zones.battlefield[0].status.tapped);
        assert!(view.players[1].mana_pool.is_empty());
        let actual = view.players[0]
            .mana_pool
            .iter()
            .map(|entry| {
                assert!(entry.restrictions.is_empty());
                (entry.color.as_str(), entry.amount)
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{symbols}");
        let log = e.export_replay_log(s).unwrap();
        let mut replay = RulesEngine::new();
        let loaded = replay
            .load_replay_log(&log, std::slice::from_ref(def), None)
            .unwrap();
        let restored = replay
            .get_player_view(loaded.session.unwrap(), Viewer::Player(FIRST))
            .unwrap();
        assert_eq!(view, restored);
    }
}

/// REQ-ING-006. A valid prefix never turns a malformed or qualified output
/// into an unrestricted activation. The unrelated valid line still compiles.
#[test]
fn invalid_suffixes_preserve_a_gap_and_never_grant_partial_mana() {
    for invalid in [
        "{C}{9}",
        "{R}{X}",
        "{G}{G} unless undefined",
        "{U}. Spend this mana only to fold",
    ] {
        let built = import(&format!("{{T}}: Add {invalid}.\n{{T}}: Add {{B}}."));
        let def = &built.definitions[ID];
        assert_eq!(def.support_status, SupportStatus::Partial, "{invalid}");
        assert!(!def.known_gaps.as_ref().unwrap().is_empty());
        assert_eq!(def.faces[0].abilities.len(), 1, "{invalid}");
        let ability = json!(def.faces[0].abilities[0]);
        assert_eq!(ability["effect"][0]["params"]["mana"], "{B}");
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![def.clone()]);
        assert!(report.rejected.is_empty());
        let cfg = config();
        let result = engine.validate_deck(&cfg.decks[0], &cfg.format);
        assert!(result.valid && !result.warnings.is_empty(), "{result:?}");
        assert!(
            !engine
                .validate_deck(&cfg.decks[0], &cfg.format.with_tournament_policy())
                .valid
        );
    }
}

/// REQ-ING-014. A changed ability without a new definition hash must be rejected.
#[test]
fn tampering_with_imported_output_fails_registration() {
    let mut def = import("{T}: Add {C}{C}.").definitions.remove(ID).unwrap();
    let replacement = import("{T}: Add {G}.");
    def.faces[0]
        .abilities
        .clone_from(&replacement.definitions[ID].faces[0].abilities);
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    assert!(report.accepted.is_empty());
    assert_eq!(report.rejected.len(), 1);
    assert!(engine.card_definition(ID).is_none());
}

/// REQ-CAST-001, REQ-ING-008, CR 605.3, 118.3. A synthetic second source must
/// spend the floating unit as well as tap. It cannot pay for itself.
#[test]
fn a_filter_spends_its_input_before_producing_both_outputs() {
    try_filter("{1}", true, true);
    try_filter("{1}", true, false);
    try_filter("{2}", false, true);
    try_filter("{R}", false, true);
}

fn try_filter(cost: &str, payable: bool, tap: bool) {
    const FILTER: &str = "00000000-0000-0000-0000-000000000912";
    let source = import("{T}: Add {C}.").definitions.remove(ID).unwrap();
    let suffix = if tap { ", {T}" } else { "" };
    let filter = import_land(FILTER, &format!("{cost}{suffix}: Add {{U}}{{G}}."))
        .definitions
        .remove(FILTER)
        .unwrap();
    assert_eq!(filter.support_status, SupportStatus::AutoParsed);
    let mut engine = RulesEngine::new();
    let registered = engine.register_card_definitions(vec![source, filter]);
    assert!(registered.rejected.is_empty(), "{registered:?}");
    let s = activate(&mut engine);
    let view = engine.get_player_view(s, Viewer::Player(FIRST)).unwrap();
    let pool = &view.players[0].mana_pool;
    assert_eq!(pool.len(), 1);
    assert_eq!((pool[0].color.as_str(), pool[0].amount), ("C", 1));

    let spawn = SandboxRequest {
        command: SandboxCommand::SpawnCard {
            card_def_id: FILTER.into(),
            zone: ZoneId::Battlefield,
            position: Position::Top,
            owner: FIRST,
            controller: FIRST,
            face_down: false,
        },
        run_sba_and_triggers_after: false,
    };
    engine.execute_sandbox_command(s, &spawn).unwrap();
    let req = engine.get_pending_choice(s).unwrap().unwrap();
    let ChoicePayload::PriorityAction { actions, .. } = req.payload else {
        panic!("expected priority")
    };
    let offered = actions
        .into_iter()
        .find(|a| matches!(a, ChoiceResponse::Activate { .. }));
    if !payable {
        assert!(
            offered.is_none(),
            "a single colorless unit cannot pay {cost}"
        );
        return;
    }
    let response = offered.expect("a floating unit pays the activation");
    engine
        .submit_action(
            s,
            FIRST,
            PlayerAction::Respond {
                request_id: req.request_id,
                response,
            },
        )
        .unwrap();
    let view = engine.get_player_view(s, Viewer::Player(FIRST)).unwrap();
    assert_eq!(view.zones.battlefield.len(), 2);
    assert_eq!(
        view.zones
            .battlefield
            .iter()
            .filter(|o| o.status.tapped)
            .count(),
        if tap { 2 } else { 1 }
    );
    assert!(view.zones.stack.is_empty());
    let pool: Vec<_> = view.players[0]
        .mana_pool
        .iter()
        .map(|e| (e.color.as_str(), e.amount))
        .collect();
    assert_eq!(pool, [("U", 1), ("G", 1)]);
}

/// REQ-CAST-001, REQ-ING-008, CR 605.3, 118.3. Both the tap and the stated life
/// cost must be paid, exactly once, before the output can be spent.
#[test]
fn tap_and_pay_life_is_not_a_free_activation() {
    let built = import("{T}, Pay 2 life: Add {R}{R}.");
    let land = &built.definitions[ID];
    assert_eq!(land.support_status, SupportStatus::AutoParsed);
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![land.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let session = activate(&mut engine);
    let view = engine
        .get_player_view(session, Viewer::Player(FIRST))
        .unwrap();
    assert!(view.zones.battlefield[0].status.tapped);
    assert_eq!(view.players[0].life, config().format.starting_life - 2);
    let pool = &view.players[0].mana_pool;
    assert_eq!(pool.len(), 1);
    assert_eq!((pool[0].color.as_str(), pool[0].amount), ("R", 2));
}

/// REQ-ING-008. The activation must move the material, not just make mana.
#[test]
fn mana_paid_by_a_selected_permanent() {
    let built = import("Sacrifice a land: Add {C}{C}.");
    let land = &built.definitions[ID];
    assert_eq!(land.support_status, SupportStatus::AutoParsed);
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(vec![land.clone()])
            .rejected
            .is_empty()
    );
    let session = activate(&mut engine);
    let view = engine
        .get_player_view(session, Viewer::Player(FIRST))
        .unwrap();
    assert!(view.zones.battlefield.is_empty());
    assert_eq!(view.players[0].mana_pool[0].amount, 2);
}

/// REQ-ING-008. A discard cost must take exactly one of the activating player's cards.
#[test]
fn mana_paid_by_a_selected_hand_card() {
    let built = import("{T}, Discard a card: Add {G}.");
    let land = &built.definitions[ID];
    assert_eq!(land.support_status, SupportStatus::AutoParsed);
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![land.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let session = activate(&mut engine);
    let view = engine
        .get_player_view(session, Viewer::Player(FIRST))
        .unwrap();
    assert!(view.zones.battlefield[0].status.tapped);
    assert_eq!(view.zones.graveyards["PLAYER_1"].len(), 1);
    assert!(view.zones.graveyards["PLAYER_2"].is_empty());
    assert_eq!(view.players[0].mana_pool[0].amount, 1);
    assert_eq!(view.players[0].mana_pool[0].color, "G");
}

/// REQ-ING-008. Reusable sources consume resources even without tapping.
#[test]
fn repeatable_costs_consume_exactly_one_payment() {
    for (text, life, discarded) in [
        ("Pay 3 life: Add {R}.", 3, 0),
        ("Discard a card: Add {B}.", 0, 1),
    ] {
        let built = import(text);
        let land = &built.definitions[ID];
        assert_eq!(land.support_status, SupportStatus::AutoParsed);
        let mut engine = RulesEngine::new();
        assert!(
            engine
                .register_card_definitions(vec![land.clone()])
                .rejected
                .is_empty()
        );
        let session = activate_once(&mut engine, true);
        let view = engine
            .get_player_view(session, Viewer::Player(FIRST))
            .unwrap();
        assert!(!view.zones.battlefield[0].status.tapped);
        assert_eq!(view.players[0].life, config().format.starting_life - life);
        assert_eq!(view.zones.graveyards["PLAYER_1"].len(), discarded);
        assert_eq!(view.players[0].mana_pool[0].amount, 1);
    }
}

/// REQ-ING-002, CR 903.4. The symbols of the individual actions are not printed on the land.
#[test]
fn any_color_production_retains_colorless_identity() {
    let built = import("{T}: Add one mana of any color.");
    let land = &built.definitions[ID];
    assert_eq!(land.color_identity.bits(), 0);
    assert_eq!(
        land.support_status,
        SupportStatus::AutoParsed,
        "{:?}",
        built.issues
    );
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(vec![land.clone()])
            .rejected
            .is_empty()
    );
    let session = activate(&mut engine);
    let view = engine
        .get_player_view(session, Viewer::Player(FIRST))
        .unwrap();
    assert_eq!(view.players[0].mana_pool[0].amount, 1);
    assert!(view.zones.battlefield[0].status.tapped);
}

/// REQ-LAYER-003. A control condition must track the live battlefield.
#[test]
fn control_bonus_appears_and_expires() {
    const TEST: &str = "00000000-0000-0000-0000-000000000917";
    const ART: &str = "00000000-0000-0000-0000-000000000918";
    let raw = [
        json!({"oracle_id":ID,"name":"Synthetic Source","layout":"normal","type_line":"Land","mana_cost":"","oracle_text":"{T}: Add {C}."}),
        json!({"oracle_id":TEST,"name":"Synthetic Conditional","layout":"normal","type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":"As long as you control an artifact, this creature gets +1/+0 and has flying."}),
        json!({"oracle_id":ART,"name":"Synthetic Material","layout":"normal","type_line":"Artifact","mana_cost":"{1}","oracle_text":""}),
    ];
    let records = raw.map(|r| normalize_card(&r).unwrap());
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let built = build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    assert_eq!(
        built.definitions[TEST].support_status,
        SupportStatus::AutoParsed,
        "{:?}",
        built.issues
    );
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(built.definitions.into_values().collect())
            .rejected
            .is_empty()
    );
    let session = activate(&mut engine);
    let change = |engine: &mut RulesEngine, command: SandboxCommand, expected: i64| {
        engine
            .execute_sandbox_command(
                session,
                &SandboxRequest {
                    command,
                    run_sba_and_triggers_after: true,
                },
            )
            .unwrap();
        let view = engine
            .get_player_view(session, Viewer::Player(FIRST))
            .unwrap();
        let object = view
            .zones
            .battlefield
            .iter()
            .find(|o| o.card_def_id.as_deref() == Some(TEST))
            .unwrap();
        assert_eq!(
            object.evaluated_characteristics.as_ref().unwrap().power,
            Some(expected)
        );
        view
    };
    let spawn = |id: &str| SandboxCommand::SpawnCard {
        card_def_id: id.into(),
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner: FIRST,
        controller: FIRST,
        face_down: false,
    };
    change(&mut engine, spawn(TEST), 2);
    let view = change(&mut engine, spawn(ART), 3);
    let art = view
        .zones
        .battlefield
        .iter()
        .find(|o| o.card_def_id.as_deref() == Some(ART))
        .unwrap();
    change(
        &mut engine,
        SandboxCommand::MoveObject {
            object: fineprint_base::ids::ObjectId::new(art.object_id[4..].parse().unwrap()),
            to: ZoneId::Graveyard(FIRST),
            position: Position::Top,
            bypass_replacements: false,
            bypass_triggers: false,
        },
        2,
    );
}
