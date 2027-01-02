// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inline tokens with ability phrases that name no keyword, and granted keywords that no saved match
//! can hold. Synthetic definitions only.
use super::host_tests::{faults, with_choices, world};
use super::inline_tokens::{check_inline_tokens, misplaced};
use super::*;
use crate::api::test_support::{P1, P2, config, defs};
use crate::api::{IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::sandbox::{SandboxCommand, SandboxRequest};
use crate::support::{CardOverride, Change, Selector};
use crate::view::Viewer;
use fineprint_dsl::card::{AbilityAST, FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Names that no keyword can have after a phrase was turned into an id.
const MALFORMED: [&str; 4] = ["", "double-strike", "\u{221e}", "1st"];

pub(super) fn token(phrase: &str) -> Value {
    json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},
        "inline":{"abilities":[phrase],"cardTypes":["Artifact"]}})
}

pub(super) fn card(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = ManaCostDSL::parse("{0}").ok();
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    d.seal().expect("seals")
}

pub(super) fn spell(id: &str, effect: Value) -> Value {
    json!({"kind":"SPELL","abilityId":id,"effect":[effect]})
}

pub(super) fn activated(id: &str, effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"TAP_SOURCE"}],"effect":[effect]})
}

pub(super) fn triggered(id: &str, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]})
}

/// A static ability with one layer 6 modification of its source.
pub(super) fn grants(id: &str, modification: Value) -> Value {
    json!({"kind":"STATIC","abilityId":id,"effects":[{"type":"CHAR","layer":"6",
        "affected":{"ref":"SELF"},"modification":modification}]})
}

/// The card kind and an ability "held" of each kind that creates `t`.
fn holders(t: &Value) -> Vec<(&'static str, Value)> {
    let backup = json!({"kind":"KEYWORD","abilityId":"held","keyword":"BACKUP",
        "params":{"n":1,"ability":activated("inner", t.clone())}});
    vec![
        ("Sorcery", spell("held", t.clone())),
        ("Artifact", activated("held", t.clone())),
        ("Artifact", triggered("held", t.clone())),
        (
            "Artifact",
            grants(
                "held",
                json!({"op":"ADD_ABILITY","ability":activated("inner", t.clone())}),
            ),
        ),
        (
            "Artifact",
            json!({"kind":"REPLACEMENT","abilityId":"held",
                "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},
                "replaceWith":[{"op":"INSTEAD","instructions":[t]}]}),
        ),
        ("Artifact", backup),
    ]
}

/// An instruction that applies one modification of `layer` to every permanent.
pub(super) fn resolved(layer: &str, modification: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"CHAR","layer":layer,"affected":{"zones":["BATTLEFIELD"]},
            "modification":modification}]})
}

/// Instructions that hold `t` at some depth.
pub(super) fn nestings(t: &Value) -> Vec<Value> {
    let cond = json!({"pred":"COMPARE","cmp":"EQ","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}});
    let one = json!({"LITERAL":1});
    let me = json!({"ref":"CONTROLLER"});
    let gain = json!({"op":"GAIN_LIFE","player":me,"amount":one});
    let grant = |modification: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":modification}]})
    };
    vec![
        json!({"op":"IF","cond":cond,"then":[t]}),
        json!({"op":"IF","cond":cond,"then":[gain],"else":[t]}),
        json!({"op":"MAY","player":me,"body":[t]}),
        json!({"op":"FOR_EACH","iterator":{"zones":["BATTLEFIELD"]},"bind":"$o","body":[t]}),
        json!({"op":"REPEAT","times":one,"body":[t]}),
        json!({"op":"REPEAT_WHILE","cond":cond,"maxIter":2,"body":[t]}),
        json!({"op":"UNLESS","payer":me,"cost":[{"cost":"PAY_LIFE","amount":one}],"body":[t]}),
        json!({"op":"CHOOSE_MODE","chooser":me,"min":1,"max":1,"modes":[{"id":"m","effect":[t]}]}),
        json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
            "effect":[t]}),
        json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain],"effect":[t]}),
        grant(json!({"op":"ADD_ABILITY","ability":triggered("inner", t.clone())})),
        grant(json!({"op":"ADD_ABILITIES","abilities":[activated("inner", t.clone())]})),
    ]
}

pub(super) fn fault(d: &CardDefinitionDSL) -> Option<String> {
    let why = check_inline_tokens(d).err();
    if let Some(why) = &why {
        assert!(why.starts_with("held: "), "{why}");
    }
    why
}

/// Registers `d` and returns its status and its faults.
pub(super) fn registered(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![d.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let status = e.card_definition(&d.card_def_id).expect("card");
    (
        status.support_status,
        e.get_card_support_report().remove(0).faults,
    )
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a: whatever kind of ability holds the token, registration
/// reports the fault, and an override is refused and leaves the old definition.
#[test]
fn req_ing_010a_malformed_tokens_are_refused_in_every_ability_kind() {
    for phrase in MALFORMED {
        // "∞" is a keyword that the host cannot play, and that fault stays.
        let expected = if phrase == "\u{221e}" {
            "INFINITY is unsupported"
        } else {
            "held: invalid token: "
        };
        for (kind, ability) in holders(&token(phrase)) {
            let d = card("test.maker", kind, json!([ability]));
            assert!(fault(&d).is_some(), "{ability}");
            let (status, faults) = registered(&d);
            assert_eq!(status, SupportStatus::Unsupported, "{ability}");
            assert!(faults[0].contains(expected), "{faults:?}");

            let mut e = RulesEngine::new();
            let old = card("test.maker", kind, json!([]));
            e.register_card_definitions(vec![old]);
            let before = e.card_definition("test.maker").cloned();
            let report = e.register_card_overrides(vec![CardOverride {
                source_id: "test.maker".into(),
                rules_text_hash: d.source.rules_text_hash.clone(),
                override_source: None,
                change: Change::Definition(Box::new(d)),
                tests: vec![],
            }]);
            assert!(report.rejected[0].reason.contains(expected), "{report:?}");
            assert_eq!(e.card_definition("test.maker").cloned(), before);
        }
    }
}

/// REQ-ING-010a: tokens in nested instructions, modes and granted abilities are examined.
#[test]
fn req_ing_010a_nested_tokens_are_examined() {
    for (phrase, ok) in [("", false), ("flying", true)] {
        for effect in nestings(&token(phrase)) {
            let d = card(
                "test.maker",
                "Artifact",
                json!([activated("held", effect.clone())]),
            );
            assert_eq!(fault(&d).is_none(), ok, "{effect}");
        }
        let modal = json!({"kind":"SPELL","abilityId":"held","effect":[],
            "modes":{"min":1,"max":1,"modes":[{"id":"m","effect":[token(phrase)]}]}});
        let d = card("test.maker", "Sorcery", json!([modal]));
        assert_eq!(fault(&d).is_none(), ok, "{modal}");
        // Not only the first ability, and not only the front face.
        let mut d = card(
            "test.maker",
            "Artifact",
            json!([activated("first", token("flying"))]),
        );
        let mut back = d.faces[0].clone();
        back.face_kind = FaceKind::Back;
        back.abilities = vec![
            serde_json::from_value::<AbilityAST>(triggered("held", token(phrase))).expect("back"),
        ];
        d.faces.push(back);
        d.layout = LayoutBehavior::DfcNonmodal;
        assert_eq!(fault(&d).is_none(), ok, "back face");
    }
}

/// REQ-ING-008: a well-formed name that no keyword has, a phrase of several words and the text of
/// a predefined token's ability stay accepted.
#[test]
fn req_ing_008_well_formed_names_stay_accepted() {
    let vocabulary = RulesVocabulary::bundled().expect("vocabulary");
    let texts = vocabulary.predefined_tokens.iter();
    let text = texts
        .flat_map(|t| &t.faces)
        .find_map(|f| f.abilities.first())
        .expect("a token with an ability");
    for phrase in ["x", "first strike", text] {
        for (kind, ability) in holders(&token(phrase)) {
            let d = card("test.maker", kind, json!([ability]));
            assert_eq!(fault(&d), None, "{ability}");
            let (status, faults) = registered(&d);
            assert_ne!(status, SupportStatus::Unsupported, "{ability} {faults:?}");
        }
    }
}

/// REQ-ING-009: a token that play could not read at all is a fault too.
#[test]
fn req_ing_009_unreadable_token_specifications_are_refused() {
    for (spec, why) in [
        (json!({}), "cardTypes"),
        (json!({"cardTypes":["Artifact"],"colors":["teal"]}), "color"),
        (json!({"cardTypes":["Artifact"],"unknown":1}), "unknown"),
    ] {
        let t = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"inline":spec});
        let d = card("test.maker", "Artifact", json!([activated("held", t)]));
        let found = fault(&d).expect("fault");
        assert!(found.contains(why), "{found}");
    }
}

/// REQ-ING-007, REQ-ING-010a: keywords inside keywords are searched once each, so the work grows
/// with the size of the definition and not with the power of its depth.
#[test]
fn req_ing_007_nested_keywords_are_bounded() {
    for (phrase, ok) in [("", false), ("flying", true)] {
        let mut ability = activated("inner", token(phrase));
        for i in 0..24 {
            ability = json!({"kind":"KEYWORD","abilityId":format!("held{i}"),"keyword":"BACKUP",
                "params":{"n":1,"ability":ability}});
        }
        ability["abilityId"] = json!("held");
        let mut d = defs().remove(0);
        d.faces[0].abilities = vec![serde_json::from_value(ability).expect("ability")];
        assert_eq!(fault(&d).is_none(), ok);
    }
    // Deeper than any parsed definition, as only a caller in the same process can build it.
    let mut effect = token("flying");
    for _ in 0..200 {
        effect = json!({"op":"NATIVE_EFFECT","id":"n","version":1,"params":{"a":[[effect]]}});
    }
    let mut d = defs().remove(0);
    let mut held: AbilityAST =
        serde_json::from_value(activated("held", token("flying"))).expect("ability");
    let AbilityAST::Activated(a) = &mut held else {
        panic!("activated")
    };
    let Value::Object(map) = effect else {
        panic!("object")
    };
    let Instruction::CreateToken { modifiers, .. } = &mut a.effect[0] else {
        panic!("token")
    };
    *modifiers = Some(map.into_iter().collect());
    d.faces[0].abilities = vec![held];
    if let Some(why) = fault(&d) {
        assert!(why.contains("nested"), "{why}");
    } else {
        panic!("not bounded");
    }
}

/// REQ-DSL-010, REQ-API-002: a token that reaches play without the check is not created, and the
/// trusted host learns why. The names are refused for a new token and for a copy.
#[test]
fn req_dsl_010_creating_a_malformed_token_is_an_error() {
    let create = |phrase: &str| -> Result<Vec<String>, String> {
        let i: Instruction = serde_json::from_value(token(phrase)).expect("instruction");
        let (w, id) = world(0, 0);
        with_choices(w, move |w, c| {
            let ctx = super::environment::context(P1, id);
            let hash = w.state_hash();
            w.instruction(c, &ctx, &i).expect("the match goes on");
            match &faults(w)[..] {
                [] => Ok(w.defs.values().map(|d| d.card_def_id.clone()).collect()),
                [(kind, details)] => {
                    assert_eq!(kind, crate::loops::DEFINITION_ERROR);
                    assert_eq!(w.state_hash(), hash);
                    Err(details.clone())
                }
                more => panic!("{more:?}"),
            }
        })
    };
    for phrase in MALFORMED {
        let why = create(phrase).expect_err(phrase);
        assert!(why.contains("invalid token: "), "{why}");
        assert!(why.contains("must match"), "{why}");
    }
    let ids = create("flying").expect("created");
    assert!(ids.iter().any(|id| id.starts_with("inline.")), "{ids:?}");

    use crate::effects::TokenHost;
    let (mut w, id) = world(0, 0);
    let card = w.zones.object(id).expect("object").card;
    let k = fineprint_dsl::ability::KeywordInstanceAST::new(
        fineprint_dsl::ability::AbilityBase::new("bad"),
        "",
    );
    Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
        .abilities
        .push(AbilityAST::Keyword(k));
    let why = w.copy_token_card(id, &[]).expect_err("copy").explain();
    assert!(why.contains("invalid token: "), "{why}");
    let Err(Interrupt::Error(why)) = w.public_copy_definition(id) else {
        panic!("copied")
    };
    assert!(why.explain().contains("invalid token: "), "{why}");
}

/// A match in which both decks consist of `cards`.
fn create(cards: &[CardDefinitionDSL]) -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    e.register_card_definitions(cards.to_vec());
    let mut c = config(TimeoutPolicy::AutoPass);
    // The host accepts cards that registration refused, with a warning.
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    c.format.starting_hand_size = 4;
    c.starting_player = Some(P1);
    let main = cards.iter().map(|d| DeckEntry {
        card_def_id: d.card_def_id.clone(),
        count: 5,
    });
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: main.collect(),
        sideboard: vec![],
    };
    c.decks = vec![deck; 2];
    let id = e.create_match(c, 3).expect("match");
    (e, id)
}

/// Answers the pending decision with the first offered play, or with the default.
fn step(e: &mut RulesEngine, id: MatchSessionId) -> Option<Result<(), String>> {
    let q = e.get_pending_choice(id).expect("session")?;
    let response = match q.payload {
        ChoicePayload::PriorityAction { actions, .. } => actions
            .into_iter()
            .find(|a| matches!(a, R::InitiateCast { .. } | R::Activate { .. }))
            .unwrap_or(R::PassPriority),
        ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
        _ => q.default_on_timeout,
    };
    let action = PlayerAction::Respond {
        request_id: q.request_id,
        response,
    };
    let result = e.submit_action(id, q.chooser, action);
    Some(result.map(|_| ()).map_err(|e| e.to_string()))
}

/// Plays a match with `cards` for up to `decisions` decisions, taking every offered action, and calls
/// `seen` before each. Returns the match and the error that ended it, if one did.
pub(super) fn play(
    cards: &[CardDefinitionDSL],
    decisions: usize,
    mut seen: impl FnMut(&mut RulesEngine, MatchSessionId),
) -> (RulesEngine, MatchSessionId, Option<String>) {
    let (mut e, id) = create(cards);
    let ended = (0..decisions).map_while(|_| {
        seen(&mut e, id);
        step(&mut e, id)
    });
    let ended = ended.filter_map(Result::err).next();
    (e, id, ended)
}

/// Saves the match in every way there is. A restored match and a fork are the same match, and the
/// saved state can be read on its own.
fn save(e: &mut RulesEngine, id: MatchSessionId) -> Result<(), String> {
    let hash = e.replay_checkpoint(id).map_err(|e| e.to_string())?;
    let bytes = e.serialize_state(id).map_err(|e| e.to_string())?;
    let state = crate::api::wire::SessionWire::from_bytes(&bytes)?.state;
    GameState::deserialize(&state).map_err(|e| e.to_string())?;
    let restored = e.deserialize_state(&bytes).map_err(|e| e.to_string())?;
    let forked = e
        .fork_match(id, Default::default())
        .map_err(|e| e.to_string())?;
    for other in [restored, forked] {
        assert_eq!(e.replay_checkpoint(other).expect("checkpoint"), hash);
        assert_eq!(e.serialize_state(other).expect("saved again"), bytes);
    }
    let log = e.export_replay_log(id).map_err(|e| e.to_string())?;
    let log = log.encode().map_err(|e| e.to_string())?;
    crate::replay::ReplayLog::decode(&log).map_err(|e| e.to_string())?;
    Ok(())
}

/// The details of the faults that the latest accepted call reported, as only the trusted host gets
/// them.
pub(super) fn reasons(e: &RulesEngine, id: MatchSessionId) -> Vec<String> {
    let all = e.trusted_events(id).iter().filter_map(|event| match event {
        crate::view::OmniscientEvent::EngineFault { details, .. } => Some(details.clone()),
        _ => None,
    });
    all.collect()
}

/// REQ-API-002, REQ-DSL-010, REQ-NET-004: a match with an unsupported card goes on, for each kind of
/// ability that resolves. The token is not created. Each resolution reports it once: without details
/// to every viewer, and with the reason to the trusted host.
#[test]
fn req_api_002_playing_an_unsupported_token_maker_goes_on() {
    let viewers = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];
    let holders = holders(&token(""));
    assert!(holders.len() >= 3);
    for (kind, ability) in holders.into_iter().take(3) {
        let d = card("test.maker", kind, json!([ability]));
        let mut resolved = false;
        let mut reported = 0;
        let mut decisions = 0;
        let (mut e, id) = create(&[d]);
        while decisions < 60 {
            match step(&mut e, id) {
                None => break,
                Some(result) => assert_eq!(result, Ok(()), "{ability}"),
            }
            decisions += 1;
            let state = e.get_omniscient_state(id).expect("state");
            let board = &state.zones;
            let used = board.graveyards.values().any(|g| !g.is_empty());
            resolved |= used || !board.battlefield.is_empty();
            for o in &board.battlefield {
                assert_eq!(
                    o.card_def_id.as_deref(),
                    Some("test.maker"),
                    "{ability}: no token"
                );
            }
            let seen = viewers.map(|v| {
                let events = json!(e.get_domain_events(id, v).expect("events"));
                let mut events = events.as_array().expect("list").clone();
                events.retain(|e| e["type"] == "EngineFaultEvent");
                events
            });
            assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
            let [seen, ..] = seen;
            if seen.is_empty() {
                continue;
            }
            assert_eq!(seen.len(), 1, "{seen:?}");
            assert_eq!(seen[0]["kind"], crate::loops::DEFINITION_ERROR);
            assert_eq!(seen[0]["details"], Value::Null);
            let reasons = reasons(&e, id);
            assert_eq!(reasons.len(), 1, "{reasons:?}");
            assert!(reasons[0].contains("invalid token: "), "{reasons:?}");
            reported += 1;
        }
        assert!(decisions > 10 && resolved, "{ability}");
        assert!(reported >= 1, "{ability}");
    }
}

/// Notes the kinds of the faults that the latest accepted call reported, at most one for each call.
fn note_faults(e: &RulesEngine, id: MatchSessionId, seen: &mut BTreeSet<String>) {
    let events = e.get_domain_events(id, Viewer::Spectator).expect("events");
    let events = json!(events);
    let events = events.as_array().expect("events").iter();
    let faults: Vec<_> = events.filter(|e| e["type"] == "EngineFaultEvent").collect();
    assert!(faults.len() <= 1, "{faults:?}");
    seen.extend(faults.iter().map(|f| f["kind"].to_string()));
}

/// What a match reports in which only definitions can't be carried out.
fn definition_errors() -> BTreeSet<String> {
    [json!(crate::loops::DEFINITION_ERROR).to_string()].into()
}

/// REQ-API-002, REQ-API-005: a static or resolved ADD_KEYWORD whose name no keyword can have is no
/// panic in play, in views, in a saved state or for a copy of the permanent.
#[test]
fn req_api_002_malformed_granted_keyword_does_not_panic() {
    for name in MALFORMED {
        let m = json!({"op":"ADD_KEYWORD","keyword":name});
        let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"zones":["BATTLEFIELD"]}});
        let user =
            json!([{"kind":"SPELL","abilityId":"use","effect":[copy, resolved("6", m.clone())]}]);
        let cards = [
            card("test.maker", "Artifact", json!([grants("held", m)])),
            card("test.user", "Sorcery", user),
        ];
        let mut most = 0;
        let (mut e, id, ended) = play(&cards, 30, |e, id| {
            e.get_player_view(id, Viewer::Player(P1)).expect("view");
            let state = e.get_omniscient_state(id).expect("state");
            most = most.max(state.zones.battlefield.len());
            let saved = e.serialize_state(id).expect("saved");
            e.deserialize_state(&saved).expect("restored");
        });
        // The effect is left out; the copy is made all the same.
        assert_eq!(ended, None);
        assert_eq!(save(&mut e, id), Ok(()));
        assert!(most > 1, "{name}: a copy was made");
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014: print, ADD_KEYWORD, ADD_ABILITY and ADD_ABILITIES agree
/// on the parameters of a keyword. Play reads both of these by name too: an unknown parameter and a
/// missing cost are refused all the same.
#[test]
fn req_dsl_014_printed_and_granted_keywords_take_the_same_parameters() {
    let cost = json!({"cost":[{"cost":"PAY_MANA","mana":"{2}"}]});
    for (keyword, params, works) in [
        ("INDESTRUCTIBLE", None, true),
        ("INDESTRUCTIBLE", Some(json!({"n":1})), false),
        ("RECONFIGURE", Some(cost), true),
        ("RECONFIGURE", None, false),
    ] {
        let mut printed = json!({"kind":"KEYWORD","abilityId":"held","keyword":keyword});
        let mut named = json!({"op":"ADD_KEYWORD","keyword":keyword});
        if let Some(params) = params {
            printed["params"] = params.clone();
            named["params"] = params;
        }
        for ability in [
            printed.clone(),
            grants("held", named),
            grants("held", json!({"op":"ADD_ABILITY","ability":printed})),
            grants("held", json!({"op":"ADD_ABILITIES","abilities":[printed]})),
        ] {
            let d = card("test.maker", "Artifact", json!([ability]));
            let (status, faults) = registered(&d);
            let expected = if works {
                SupportStatus::AutoParsed
            } else {
                SupportStatus::Unsupported
            };
            assert_eq!(status, expected, "{ability}: {faults:?}");
            assert!(works || faults[0].contains(keyword), "{faults:?}");
        }
    }
}

/// The members of an ADD_KEYWORD that play leaves out.
fn refused_grants() -> Vec<Value> {
    let mut out: Vec<Value> = [
        "double-strike",
        "1st",
        "flying",
        "",
        "\u{e9}lan",
        "\u{221e}",
        "FIRST STRIKE",
        "_FLYING",
    ]
    .iter()
    .map(|name| json!({"op":"ADD_KEYWORD","keyword":name}))
    .collect();
    out.extend([
        json!({"op":"ADD_KEYWORD"}),
        json!({"op":"ADD_KEYWORD","keyword":7}),
        json!({"op":"ADD_KEYWORD","keyword":["FLYING"]}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD","params":[1]}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD","params":"two"}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD","params":{"":1}}),
        json!({"op":"ADD_KEYWORD","keyword":"FLYING","other":1}),
        // CR 702.21. Well-formed, but no macro can carry it out.
        json!({"op":"ADD_KEYWORD","keyword":"WARD"}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD","params":{"n":2}}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD","params":{"cost":5}}),
        json!({"op":"ADD_KEYWORD","keyword":"WARD_2"}),
    ]);
    out
}

/// The card kind and an ability "held" of each kind and at each depth that grants `m`.
fn granting(m: &Value) -> Vec<(&'static str, Value)> {
    let effect = resolved("6", m.clone());
    let mut out = holders(&effect);
    out.push(("Artifact", grants("held", m.clone())));
    let nested = nestings(&effect);
    out.extend(
        nested
            .into_iter()
            .map(|i| ("Artifact", activated("held", i))),
    );
    out.push((
        "Sorcery",
        json!({"kind":"SPELL","abilityId":"held","effect":[],
            "modes":{"min":1,"max":1,"modes":[{"id":"m","effect":[effect]}]}}),
    ));
    out
}

/// REQ-ING-007, REQ-ING-009, REQ-ING-010a: whatever ability holds the grant, registration reports
/// it by the ability of the card, and an override of the card or of the ability is refused.
#[test]
fn req_ing_007_malformed_granted_keywords_are_refused_in_every_ability() {
    for m in refused_grants() {
        for (kind, ability) in granting(&m) {
            let d = card("test.maker", kind, json!([ability]));
            let why = fault(&d).unwrap_or_else(|| panic!("{ability}"));
            assert!(why.contains("keyword"), "{why}");
            let (status, faults) = registered(&d);
            assert_eq!(status, SupportStatus::Unsupported, "{ability}");
            // "\u{221e}" is a keyword that the host cannot play, and that fault stays.
            if m["keyword"] != "\u{221e}" {
                assert_eq!(faults, [format!("smoke test: {why}")], "{ability}");
            }
        }
    }
    for m in refused_grants() {
        let mut e = RulesEngine::new();
        let old = card(
            "test.maker",
            "Artifact",
            json!([grants(
                "held",
                json!({"op":"ADD_KEYWORD","keyword":"FLYING"})
            )]),
        );
        e.register_card_definitions(vec![old]);
        let before = e.card_definition("test.maker").cloned().expect("card");
        assert_eq!(before.support_status, SupportStatus::AutoParsed);
        let new = card("test.maker", "Artifact", json!([grants("held", m.clone())]));
        let ability = Box::new(new.faces[0].abilities[0].clone());
        for change in [
            Change::Definition(Box::new(new)),
            Change::Ability(Selector::Id("held".into()), ability),
        ] {
            let report = e.register_card_overrides(vec![CardOverride {
                source_id: "test.maker".into(),
                rules_text_hash: before.source.rules_text_hash.clone(),
                override_source: None,
                change,
                tests: vec![],
            }]);
            assert!(report.accepted.is_empty(), "{m}");
            let why = &report.rejected[0].reason;
            // The fault of a keyword that the host cannot play stays here too.
            let expected = ["keyword", "INFINITY"][usize::from(m["keyword"] == "\u{221e}")];
            assert!(why.contains(expected), "{m}: {why}");
            assert_eq!(e.card_definition("test.maker"), Some(&before), "{m}");
        }
    }
}

/// REQ-ING-007, REQ-ING-010a: a grant in the parameters of a keyword, in a later ability and on the
/// back face is found, and a token that can't be created is still reported first.
#[test]
fn req_ing_010a_malformed_granted_keywords_are_found_everywhere() {
    let bad = grants("held", json!({"op":"ADD_KEYWORD","keyword":"1st"}));
    let good = grants("first", json!({"op":"ADD_KEYWORD","keyword":"FLYING"}));
    let mut inner = bad.clone();
    inner["abilityId"] = json!("inner");
    let level = json!({"kind":"KEYWORD","abilityId":"held","keyword":"BACKUP",
        "params":{"n":1,"ability":inner}});
    for abilities in [json!([good, level]), json!([good, bad])] {
        let why = fault(&card("test.maker", "Creature", abilities)).expect("fault");
        assert!(why.contains("\"1st\""), "{why}");
    }
    let mut d = card("test.maker", "Artifact", json!([good]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.abilities = vec![serde_json::from_value(bad.clone()).expect("back")];
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    assert!(fault(&d).is_some());

    let mut first = bad;
    first["abilityId"] = json!("first");
    let d = card(
        "test.maker",
        "Artifact",
        json!([first, activated("held", token(""))]),
    );
    let why = fault(&d).expect("fault");
    assert!(why.contains("invalid token"), "{why}");
}

/// REQ-ING-008, REQ-ING-014: a compiled database can't declare a card with a malformed grant usable.
#[test]
fn req_ing_008_malformed_grant_in_a_database_is_set_aside() {
    use crate::api::CardDatabaseArtifact;
    use crate::api::artifact::CompiledDatabase;
    for (name, usable) in [("FLYING", true), ("double-strike", false)] {
        let effect = resolved("6", json!({"op":"ADD_KEYWORD","keyword":name}));
        let mut d = card("test.maker", "Artifact", json!([activated("held", effect)]));
        d.source.rules_baseline = crate::format::RULES_BASELINE.into();
        let d = d.seal().expect("seals");
        assert_eq!(d.support_status, SupportStatus::AutoParsed);
        let bytes = CompiledDatabase::encode(
            &BTreeMap::from([("test.maker".to_owned(), d)]),
            &Default::default(),
            &BTreeMap::new(),
            BTreeMap::new(),
            |_| Ok(vec![]),
        )
        .expect("encoded");
        let database = CompiledDatabase::decode(&bytes).expect("decoded");
        let mut e = RulesEngine::new();
        let report = e.register_card_database(CardDatabaseArtifact::Compiled(Box::new(database)));
        assert!(report.rejected.is_empty(), "{name}: {report:?}");
        let card = e.card_definition("test.maker").expect("kept by name");
        assert_eq!(card.support_status != SupportStatus::Unsupported, usable);
        assert_eq!(!card.faces[0].abilities.is_empty(), usable, "{name}");
    }
}

/// REQ-ING-007, REQ-NFR-006: a well-formed name, known or not, is accepted wherever it is granted,
/// play grants it, and the match can be saved at every decision.
#[test]
fn req_ing_007_well_formed_granted_keywords_stay_accepted() {
    for name in ["FLYING", "FIRST_STRIKE", "NO_SUCH_KEYWORD"] {
        let m = json!({"op":"ADD_KEYWORD","keyword":name});
        for (kind, ability) in granting(&m) {
            let d = card("test.maker", kind, json!([ability]));
            assert_eq!(fault(&d), None, "{ability}");
        }
        let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"zones":["BATTLEFIELD"]}});
        let cards = [
            card("test.maker", "Artifact", json!([grants("held", m.clone())])),
            card(
                "test.user",
                "Sorcery",
                json!([{"kind":"SPELL","abilityId":"use","effect":[copy, resolved("6", m)]}]),
            ),
        ];
        for d in &cards {
            assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]), "{name}");
        }
        let mut most = 0;
        let (mut e, id, ended) = play(&cards, 30, |e, id| {
            e.get_player_view(id, Viewer::Player(P1)).expect("view");
            let state = e.get_omniscient_state(id).expect("state");
            most = most.max(state.zones.battlefield.len());
            e.serialize_state(id).expect("saved");
        });
        assert_eq!(ended, None);
        assert_eq!(save(&mut e, id), Ok(()));
        assert!(most > 1, "{name}: a copy was made");
    }
}

/// REQ-ING-008, REQ-API-002: a match with a refused card goes on without the static or resolved
/// grant and reports a fault. Nothing panics, and the match can be saved.
#[test]
fn req_ing_008_match_with_a_refused_grant_can_be_saved() {
    for m in refused_grants() {
        for (kind, ability) in [
            ("Artifact", grants("held", m.clone())),
            ("Sorcery", spell("held", resolved("6", m.clone()))),
            ("Artifact", activated("held", resolved("6", m.clone()))),
            ("Artifact", triggered("held", resolved("6", m.clone()))),
        ] {
            let d = card("test.maker", kind, json!([ability]));
            let mut seen = BTreeSet::new();
            let (mut e, id, ended) = play(&[d], 40, |e, id| {
                note_faults(e, id, &mut seen);
                e.get_player_view(id, Viewer::Player(P1)).expect("view");
                let saved = e.serialize_state(id).expect("saved");
                e.deserialize_state(&saved).expect("restored");
            });
            assert_eq!(ended, None, "{ability}");
            assert_eq!(save(&mut e, id), Ok(()), "{ability}");
            assert_eq!(seen, definition_errors(), "{ability}");
        }
        // The trusted host gets the reason.
        let reason = |w: &World| {
            let all = faults(w);
            assert_eq!(all.len(), 1, "{m}: {all:?}");
            assert!(
                all[0].1.contains("STATIC modification ADD_KEYWORD: "),
                "{all:?}"
            );
        };
        let (mut w, object) = world(0, 0);
        w.game
            .stamp_object(object, crate::layers::StampReason::EntersZone)
            .expect("stamp");
        let effect = serde_json::from_value(resolved("6", m.clone())).expect("instruction");
        with_choices(w.clone(), move |w, c| {
            w.instruction(c, &environment::context(P1, object), &effect)
                .expect("left out");
            reason(w);
        });
        let source = w.zones.object(object).expect("object").card;
        let held = card("test.maker", "Artifact", json!([grants("held", m.clone())]));
        Arc::make_mut(&mut w.defs).insert(source, held);
        w.rebuild_statics().expect("skipped");
        reason(&w);
    }
}

fn sandbox(e: &mut RulesEngine, id: MatchSessionId, command: SandboxCommand) -> Result<(), String> {
    let request = SandboxRequest {
        command,
        run_sba_and_triggers_after: false,
    };
    e.execute_sandbox_command(id, &request)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The first decision with priority in a match of `cards`.
fn at_priority(cards: &[CardDefinitionDSL]) -> (RulesEngine, MatchSessionId) {
    let (mut e, id) = create(cards);
    while !matches!(
        e.get_pending_choice(id)
            .expect("session")
            .expect("a choice")
            .payload,
        ChoicePayload::PriorityAction { .. }
    ) {
        step(&mut e, id).expect("a choice").expect("accepted");
    }
    (e, id)
}

/// REQ-ING-008, REQ-API-003: a sandbox command can't inject what no saved match can hold. The match
/// stays as it was.
#[test]
fn req_ing_008_injected_malformed_grants_are_rejected() {
    let char = |layer: &str, modification: &Value| {
        json!({"type":"CHAR","layer":layer,"affected":{"zones":["BATTLEFIELD"]},
            "modification":modification})
    };
    let (mut e, id) = at_priority(&[card("test.plain", "Artifact", json!([]))]);
    let before = e.replay_checkpoint(id).expect("checkpoint");
    let mut nodes: Vec<_> = refused_grants().iter().map(|m| char("6", m)).collect();
    nodes.push(char(
        "7a",
        &json!({"op":"SET_BASE_PT","power":1,"toughness":1}),
    ));
    let inject = |node: &Value| SandboxCommand::InjectContinuousEffect {
        node: node.clone(),
        controller: P1,
        source: None,
    };
    for node in &nodes {
        assert!(sandbox(&mut e, id, inject(node)).is_err(), "{node}");
        assert_eq!(e.replay_checkpoint(id).expect("checkpoint"), before);
        assert_eq!(save(&mut e, id), Ok(()), "{node}");
    }
    let node = char("6", &json!({"op":"ADD_KEYWORD","keyword":"FLYING"}));
    assert_eq!(sandbox(&mut e, id, inject(&node)), Ok(()));
    assert_ne!(e.replay_checkpoint(id).expect("checkpoint"), before);
    assert_eq!(save(&mut e, id), Ok(()));
}

/// REQ-API-003, REQ-NFR-006, R12: the command is saved as text, which holds the node deeper than
/// the DSL does. A node that could not be read back is rejected.
#[test]
fn req_api_003_injected_nodes_that_cannot_be_read_back_are_rejected() {
    let (mut e, id) = at_priority(&[card("test.plain", "Artifact", json!([]))]);
    let mut accepted = 0;
    let mut deep = json!(1);
    for depth in 1..130 {
        deep = json!([deep]);
        if depth < 114 {
            continue;
        }
        let effect = json!({"op":"NATIVE_EFFECT","id":"native.turn.end_turn","version":1,
            "params":{"a":deep}});
        let node = triggered(&format!("held{depth}"), effect);
        let command = SandboxCommand::InjectTrigger {
            node,
            controller: P1,
            source: None,
        };
        accepted += usize::from(sandbox(&mut e, id, command).is_ok());
        assert_eq!(save(&mut e, id), Ok(()), "{depth}");
    }
    assert!((1..16).contains(&accepted), "{accepted}");
}

/// REQ-ING-008, REQ-API-003: a refused card that a sandbox spawns and that is then used leaves a
/// match that can be saved.
#[test]
fn req_ing_008_spawned_refused_card_leaves_the_match_saveable() {
    use crate::zones::{Position, ZoneId};
    let m = json!({"op":"ADD_KEYWORD","keyword":"double-strike"});
    for (ability, zone, at_once) in [
        // Its static ability would function at once, so the command itself reports the fault.
        (grants("held", m.clone()), ZoneId::Battlefield, true),
        (grants("held", m.clone()), ZoneId::Hand(P1), false),
        (
            activated("held", resolved("6", m)),
            ZoneId::Battlefield,
            false,
        ),
    ] {
        let (mut e, id) = at_priority(&[card("test.plain", "Artifact", json!([]))]);
        let d = card("test.maker", "Artifact", json!([ability]));
        e.register_card_definitions(vec![d]);
        let spawn = SandboxCommand::SpawnCard {
            card_def_id: "test.maker".into(),
            zone,
            position: Position::Top,
            owner: P1,
            controller: P1,
            face_down: false,
        };
        assert_eq!(sandbox(&mut e, id, spawn), Ok(()), "{ability}");
        assert_eq!(save(&mut e, id), Ok(()), "{ability}");
        let mut seen = BTreeSet::new();
        note_faults(&e, id, &mut seen);
        assert_eq!(seen.is_empty(), !at_once, "{ability}");
        for _ in 0..60 {
            let Some(result) = step(&mut e, id) else {
                break;
            };
            assert_eq!(result, Ok(()), "{ability}");
            note_faults(&e, id, &mut seen);
        }
        assert_eq!(seen, definition_errors(), "{ability}: used");
        assert_eq!(save(&mut e, id), Ok(()), "{ability}");
    }
}

/// REQ-ING-008, REQ-ING-010a: an effect in layer 7a that defines no characteristic can't
/// be saved either. Registration refuses it, and play leaves it out.
#[test]
fn req_ing_008_layer_7a_effects_define_characteristics() {
    let set = json!({"op":"SET_BASE_PT","power":1,"toughness":1});
    let mut defining = grants("held", set.clone());
    defining["effects"][0]["layer"] = json!("7a");
    let mut plain = defining.clone();
    defining["effects"][0]["isCDA"] = json!(true);
    let d = card("test.maker", "Artifact", json!([defining]));
    assert_eq!(fault(&d), None);
    plain["effects"][0]["isCDA"] = json!(false);
    for (kind, ability) in [
        ("Artifact", plain),
        ("Sorcery", spell("held", resolved("7a", set.clone()))),
        ("Artifact", activated("held", resolved("7a", set))),
    ] {
        let d = card("test.maker", kind, json!([ability]));
        assert!(fault(&d).expect("fault").contains("layer 7a"), "{ability}");
        assert_eq!(registered(&d).0, SupportStatus::Unsupported, "{ability}");
        let mut seen = BTreeSet::new();
        let (mut e, id, ended) = play(&[d], 40, |e, id| {
            note_faults(e, id, &mut seen);
            e.serialize_state(id).expect("saved");
        });
        assert_eq!(ended, None, "{ability}");
        assert_eq!(save(&mut e, id), Ok(()), "{ability}");
        assert_eq!(seen, definition_errors(), "{ability}");
    }
}

/// Ability phrases that name a keyword with text, or one that needs a parameter, and the keyword.
const PARAMETERS: [(&str, &str); 9] = [
    ("afterlife 1", "AFTERLIFE"),
    ("fabricate 1", "FABRICATE"),
    ("modular 1", "MODULAR"),
    ("vanishing 2", "VANISHING"),
    ("fading 2", "FADING"),
    ("ward 2", "WARD"),
    ("ward", "WARD"),
    ("protection from red", "PROTECTION"),
    ("hexproof from red", "HEXPROOF"),
];

/// Asserts that the ability "held" makes the card UNSUPPORTED with a fault that names it and holds
/// each of `parts`, and that an override with it is refused.
pub(super) fn unusable(kind: &'static str, ability: &Value, parts: &[&str]) {
    let d = card("test.maker", kind, json!([ability]));
    let why = fault(&d).unwrap_or_else(|| panic!("{ability}"));
    for part in parts {
        assert!(why.contains(part), "{part}: {why}");
    }
    let expected = format!("smoke test: {why}");
    assert_eq!(
        registered(&d),
        (SupportStatus::Unsupported, vec![expected]),
        "{ability}"
    );
    let mut e = RulesEngine::new();
    e.register_card_definitions(vec![card("test.maker", kind, json!([]))]);
    let before = e.card_definition("test.maker").cloned();
    let report = e.register_card_overrides(vec![CardOverride {
        source_id: "test.maker".into(),
        rules_text_hash: d.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::Definition(Box::new(d)),
        tests: vec![],
    }]);
    assert!(report.accepted.is_empty(), "{ability}");
    // CR 605.1a. The lint of an override comes first and refuses a mana ability that is none.
    let reason = &report.rejected[0].reason;
    assert!(
        reason.contains(&why) || reason.starts_with("FPL-MANA-ABILITY "),
        "{report:?}"
    );
    assert_eq!(e.card_definition("test.maker").cloned(), before);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014, CR 111.3, 702: a phrase holds no parameter, so a token
/// with a keyword that needs one is a fault in every kind of ability and in a branch not taken.
#[test]
fn req_ing_008_phrases_that_need_a_parameter_are_refused() {
    for (phrase, id) in PARAMETERS {
        let parts = ["invalid token: ", id, "parameter"];
        for (kind, ability) in holders(&token(phrase)) {
            unusable(kind, &ability, &parts);
        }
        for effect in nestings(&token(phrase)) {
            unusable("Artifact", &activated("held", effect), &parts);
        }
    }
    // Before a refused grant, whatever the order of the abilities.
    let grant = grants("first", json!({"op":"ADD_KEYWORD","keyword":"WARD"}));
    let maker = activated("held", token("fading 2"));
    let why = fault(&card("test.maker", "Artifact", json!([grant, maker]))).expect("fault");
    assert!(why.contains("FADING"), "{why}");
}

/// REQ-ING-008, REQ-DSL-014, CR 702, 111.10: every keyword that needs no parameter and every
/// ability of a predefined token stay accepted as phrases.
#[test]
fn req_ing_008_phrases_that_work_stay_accepted() {
    // Flashback takes either a printed cost or a grant using the card's
    // mana cost. Neither individual argument is unconditionally required.
    let bare_flashback = activated("held", token("flashback"));
    let reason =
        fault(&card("test.maker", "Artifact", json!([bare_flashback]))).expect("missing price");
    assert!(
        reason.contains("FLASHBACK") && reason.contains("cost"),
        "{reason}"
    );
    // CR 702.155b. A token without chapter abilities has no final chapter to choose up to.
    let unplayable = [
        "INFINITY",
        "MAX_SPEED",
        "POWER_UP",
        "FLASHBACK",
        "BUSHIDO",
        "READ_AHEAD",
    ];
    let mut phrases = vec!["x".to_owned(), "test ability".into(), "Flying".into()];
    let macros = super::combat::ALL_KEYWORDS.iter();
    let alone = macros.filter(|m| m.params.iter().all(|p| !p.required));
    phrases.extend(
        alone
            .filter(|m| !unplayable.contains(&m.id))
            .map(|m| m.id.to_ascii_lowercase().replace('_', " ")),
    );
    assert!(phrases.len() > 50);
    let vocabulary = RulesVocabulary::bundled().expect("vocabulary");
    let tokens = &vocabulary.predefined_tokens;
    phrases.extend(
        tokens
            .iter()
            .flat_map(|t| &t.faces)
            .flat_map(|f| f.abilities.clone()),
    );
    for phrase in phrases {
        let d = card(
            "test.maker",
            "Artifact",
            json!([activated("held", token(&phrase))]),
        );
        assert_eq!(fault(&d), None, "{phrase}");
        let (status, faults) = registered(&d);
        assert_eq!(status, SupportStatus::AutoParsed, "{phrase} {faults:?}");
    }
    for t in tokens {
        let kind = &t.faces[0].name;
        let create = json!({"op":"CREATE_PREDEFINED_TOKEN","kind":kind,"count":{"LITERAL":1}});
        let d = card(
            "test.maker",
            "Artifact",
            json!([activated("held", create.clone())]),
        );
        if vocabulary.token(kind).is_some() {
            assert_eq!(fault(&d), None, "{create}");
        }
        let spec = crate::effects::token_spec_from_vocabulary(t);
        assert!(super::tokens::token_card(&spec).is_ok(), "{kind}");
    }
}

/// REQ-API-005, CR 111.3: the hash, and so the id, of an accepted token is the one that existing
/// replay logs pin. The abilities are what the phrase says and nothing more.
#[test]
fn req_api_005_accepted_tokens_keep_their_definition() {
    for (phrase, keyword) in [
        ("flying", "FLYING"),
        ("first strike", "FIRST_STRIKE"),
        ("x", "X"),
    ] {
        let t = token(phrase);
        let spec = serde_json::from_value(t["inline"].clone()).expect("members");
        let spec = crate::effects::inline_spec(&spec).expect("spec");
        let d = super::tokens::token_card(&spec).expect("token");
        assert_eq!(
            json!(d.faces[0].abilities),
            json!([{"kind":"KEYWORD","abilityId":"token0","keyword":keyword}])
        );
        let mut plain = d.clone();
        plain.card_def_id = "inline".into();
        plain.definition_hash.clear();
        let hash = plain.compute_hash().expect("hash");
        assert_eq!(d.card_def_id, crate::replay::derived_id(&hash));
    }
}

/// REQ-ING-007, REQ-ING-009, CR 205.2a, 205.3d, 205.4a, 707.9: a type line that no token can have
/// is a fault, for a new token and for a copy with exceptions, on each face.
#[test]
fn req_ing_009_type_lines_that_no_token_can_have_are_refused() {
    let bad = [
        json!({"cardTypes":["Gadget"]}),
        json!({"cardTypes":["Creature"],"supertypes":["Sparkly"]}),
        json!({"cardTypes":["Creature"],"subtypes":["Nonesuch"]}),
        json!({"cardTypes":["Creature"],"subtypes":["Forest"]}),
    ];
    for line in &bad {
        let new = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"inline":line});
        let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":line});
        for t in [new.clone(), copy] {
            for (kind, ability) in holders(&t) {
                unusable(kind, &ability, &["invalid token: "]);
            }
        }
        // The back face of the card, and the back face of a token.
        let mut d = card("test.maker", "Artifact", json!([]));
        let mut back = d.faces[0].clone();
        back.face_kind = FaceKind::Back;
        back.abilities = vec![serde_json::from_value(activated("held", new)).expect("ability")];
        d.faces.push(back);
        d.layout = LayoutBehavior::DfcNonmodal;
        assert!(fault(&d).expect("fault").contains("invalid token: "));
        let face = |line: &Value| {
            let map = serde_json::from_value(line.clone()).expect("members");
            crate::effects::inline_spec(&map).expect("spec").front
        };
        let mut spec = crate::effects::TokenSpec {
            front: face(&json!({"cardTypes":["Creature"]})),
            back: Some(face(line)),
        };
        assert!(super::tokens::token_card(&spec).is_err(), "{line}");
        spec.back = Some(spec.front.clone());
        assert!(super::tokens::token_card(&spec).is_ok());
    }
    let good = json!({"cardTypes":["Land"],"supertypes":["Legendary"],"subtypes":["Forest"]});
    let t = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"inline":good});
    let d = card("test.maker", "Artifact", json!([activated("held", t)]));
    assert_eq!(registered(&d), (SupportStatus::AutoParsed, vec![]));
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014, CR 702: a granted keyword without a parameter that its
/// macro needs, or with one that it can't read, is a fault wherever it is granted.
#[test]
fn req_ing_007_grants_that_the_macro_refuses_are_faults() {
    let mana = json!({"cost":"PAY_MANA","mana":"{2}"});
    for (keyword, params, id) in [
        ("WARD", None, "WARD"),
        ("AFTERLIFE", Some(json!({})), "AFTERLIFE"),
        ("SUSPEND", None, "SUSPEND"),
        ("WARD", Some(json!({"cost":[mana],"n":1})), "WARD"),
        ("FLYING", Some(json!({"n":1})), "FLYING"),
        ("WARD", Some(json!({"cost":mana})), "WARD"),
        ("MODULAR", Some(json!({"n":0})), "MODULAR"),
        ("MODULAR", Some(json!({"n":"1"})), "MODULAR"),
        ("AFTERLIFE_1", None, "AFTERLIFE"),
        ("HEXPROOF_FROM_RED", None, "HEXPROOF"),
    ] {
        let mut m = json!({"op":"ADD_KEYWORD","keyword":keyword});
        if let Some(params) = params {
            m["params"] = params;
        }
        for (kind, ability) in granting(&m) {
            unusable(kind, &ability, &[id, "parameter"]);
        }
    }
}

/// REQ-ING-008, CR 702: a grant that its macro or the host can read stays accepted, and a match
/// grants it without a fault.
#[test]
fn req_ing_008_grants_that_play_reads_stay_accepted() {
    let mana = json!({"cost":"PAY_MANA","mana":"{2}"});
    let creature = json!({"pred":"IS_CREATURE"});
    for (keyword, params) in [
        ("WARD", json!({"cost":[mana]})),
        ("PROTECTION", json!({"from":[creature]})),
        ("HEXPROOF", json!({"from":[creature]})),
        ("TRAMPLE", json!({})),
        ("VANISHING", json!({})),
        ("CYCLING", json!({"cost":mana})),
        ("EQUIP", json!({"cost":"{2}"})),
        ("ENCHANT", json!({"what":"CREATURE"})),
        ("MORPH", json!({"cost":"{2}"})),
        ("MORPH", json!({"cost":[mana]})),
        ("DISGUISE", json!({"cost":"{2}"})),
        ("SUSPEND", json!({"n":2,"cost":"{2}"})),
        ("SUSPEND", json!({"n":2,"cost":mana})),
        ("PLOT", json!({"cost":"{2}"})),
        ("PLOT", json!({"cost":mana})),
        ("FORETELL", json!({"cost":"{2}"})),
        ("NO_SUCH_KEYWORD", json!({"n":1})),
    ] {
        let m = json!({"op":"ADD_KEYWORD","keyword":keyword,"params":params});
        for (kind, ability) in granting(&m) {
            let d = card("test.maker", kind, json!([ability]));
            assert_eq!(fault(&d), None, "{ability}");
        }
        let mut seen = BTreeSet::new();
        let cards = [
            card("test.maker", "Artifact", json!([grants("held", m.clone())])),
            card(
                "test.user",
                "Sorcery",
                json!([spell("use", resolved("6", m.clone()))]),
            ),
        ];
        for d in &cards {
            assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]), "{m}");
        }
        let (mut e, id, ended) = play(&cards, 30, |e, id| note_faults(e, id, &mut seen));
        assert_eq!(ended, None, "{m}");
        assert_eq!(seen, BTreeSet::new(), "{m}");
        assert_eq!(save(&mut e, id), Ok(()), "{m}");
    }
}

/// Parameters of each shape that a macro can take, as JSON, by the name of the parameter.
fn values(p: &crate::keywords::ParamSpec) -> Vec<Value> {
    use crate::keywords::ParamKind as K;
    let cost = json!({"cost":"PAY_MANA","mana":"{1}"});
    let creature = json!({"pred":"IS_CREATURE"});
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}});
    match p.kind {
        K::Cost => vec![cost],
        K::CostList => vec![json!([cost])],
        K::Quality => vec![creature, json!("FOOD")],
        K::QualityList => vec![json!([creature]), json!(["Island"])],
        K::Selector => vec![json!({"ref":"SELF"}), creature],
        K::Flag => vec![json!(true)],
        K::Count => vec![json!(1)],
        K::Value => vec![json!({"LITERAL":1})],
        K::ActivationPrice => vec![json!({"op":"REDUCE","amount":{"LITERAL":1}})],
        K::Player => vec![json!({"ref":"CONTROLLER"})],
        K::Name => vec![json!("x"), json!("LIFE"), json!("POWER")],
        K::Duration => vec![json!({"kind":"UNTIL_END_OF_TURN"})],
        K::Instructions => vec![json!([gain]), activated("inner", gain)],
    }
}

/// Instances of a macro with each combination of `values`, without and with the optional ones.
fn instances(
    id: &str,
    params: &[crate::keywords::ParamSpec],
) -> Vec<fineprint_dsl::ability::KeywordInstanceAST> {
    let mut all = vec![serde_json::Map::new()];
    for p in params {
        let with = all.iter().flat_map(|base| {
            values(p).into_iter().map(|v| {
                let mut more = base.clone();
                more.insert(p.name.to_owned(), v);
                more
            })
        });
        let with: Vec<_> = with.collect();
        if p.required {
            all.clear();
        }
        all.extend(with);
    }
    let instance = |params| {
        serde_json::from_value(
            json!({"kind":"KEYWORD","abilityId":"held","keyword":id,"params":params}),
        )
        .expect("instance")
    };
    all.into_iter().map(instance).collect()
}

/// Keywords with an ability that the host carries out by itself, so that the check knows no such
/// printed ability, and the reason that it gives then.
const HOSTED: [(&str, &str); 7] = [
    // CR 702.35a. The exile of the discarded card.
    ("MADNESS", "DISCARDED with MODIFY_EVENT"),
    // CR 702.37b. The counter as the permanent is turned face up.
    ("MORPH", "TURNED_FACE_UP with MODIFY_EVENT"),
    // CR 702.140c. The merge instead of the entry.
    ("MUTATE", "ENTERS with INSTEAD"),
    // CR 702.16e.
    ("PROTECTION", "this filter of damage"),
    // CR 702.151b. The types of an attached Equipment.
    ("RECONFIGURE", "isn't settled before the layer"),
    // CR 702.136a. Haste for a counter that was declined.
    ("RIOT", "isn't settled before the layer"),
    // CR 702.44a. The mana spent on the resolving spell.
    ("SUNBURST", "the filter resolving"),
];

/// REQ-ING-008, REQ-DSL-014, REQ-DSL-015, CR 701, 702: nothing that a keyword or a keyword action stands
/// for is refused, the tokens it creates from phrases, the keywords it grants and every instruction
/// included. The exceptions are the actions whose native effect the host doesn't have.
#[test]
fn req_dsl_014_every_expansion_passes_the_check() {
    let holding = |abilities: Vec<AbilityAST>| {
        let mut d = card("test.maker", "Artifact", json!([]));
        d.faces[0].abilities = abilities;
        check_inline_tokens(&d)
    };
    let mut untested = Vec::new();
    let mut refused = Vec::new();
    for m in super::combat::ALL_KEYWORDS.iter() {
        let mut expanded = 0;
        for k in instances(m.id, m.params) {
            let Ok(e) = super::combat::ALL_KEYWORDS.expand(&k) else {
                continue;
            };
            expanded += 1;
            for ability in e.abilities {
                let fixed = matches!(ability, AbilityAST::Static(_));
                if let Err(why) = holding(vec![ability]) {
                    // The host carries out these itself, for the keyword only. A card that has
                    // such a static ability in print can't use it.
                    let own = ["REMOVE_CARD_TYPES", "ADD_ALL_CREATURE_TYPES"];
                    // Its condition is the time counters, which the host reads by itself.
                    let own = own.iter().any(|op| why.contains(op))
                        || m.id == "IMPENDING" && why.contains("isn't settled before the layer");
                    // CR 702.64a. So does its shield, which no printed filter can describe.
                    let shield = m.id == "ABSORB" && why.contains("this filter of damage");
                    let hosted = HOSTED
                        .iter()
                        .any(|(id, part)| m.id == *id && why.contains(part));
                    if !(fixed && own || shield || hosted) {
                        refused.push(format!("{k:?}: {why}"));
                    }
                }
            }
            // The walk expands the keyword itself, printed and granted.
            assert_eq!(holding(vec![AbilityAST::Keyword(k.clone())]), Ok(()));
            let grant = json!({"op":"ADD_KEYWORD","keyword":m.id,"params":k.params});
            let grant = serde_json::from_value(grants("held", grant)).expect("grant");
            assert_eq!(holding(vec![grant]), Ok(()), "{k:?}");
        }
        if expanded == 0 {
            untested.push(m.id);
        }
    }
    assert_eq!(refused, Vec::<String>::new());
    let mut without_native = BTreeSet::new();
    for id in crate::keywords::ACTION_MACRO_IDS {
        let m = crate::keywords::action_macro(id).expect("macro");
        let mut expanded = 0;
        for k in instances(id, m.params) {
            let Ok(effect) = crate::keywords::expand_action(&k) else {
                continue;
            };
            expanded += 1;
            let ability = json!({"kind":"SPELL","abilityId":"held","effect":effect});
            let ability = serde_json::from_value(ability).expect("ability");
            if let Err(why) = holding(vec![ability]) {
                let native = format!("native.action.{}@1", id.to_ascii_lowercase());
                let expected = format!(
                    "held: SPELL ability held: NATIVE_EFFECT: unknown native effect {native}"
                );
                assert_eq!(why, expected, "{k:?}");
                without_native.insert(*id);
            }
        }
        if expanded == 0 {
            untested.push(id);
        }
    }
    assert_eq!(untested, Vec::<&str>::new());
    assert_eq!(without_native, ["ACTIVATE"].into());
}

/// REQ-ING-008, REQ-API-002, REQ-API-005, CR 111.3: under the Warn policy a match with such a card
/// goes on, leaves the token out, reports the fault and can be saved at every decision.
#[test]
fn req_api_002_match_leaves_out_a_token_that_needs_a_parameter() {
    for (phrase, id) in PARAMETERS {
        // Three phrases stand for all in whole matches; the instruction is tried with each below.
        let played = ["ward", "ward 2", "afterlife 1"].contains(&phrase);
        for (kind, ability) in holders(&token(phrase))
            .into_iter()
            .take(3 * usize::from(played))
        {
            let d = card("test.maker", kind, json!([ability]));
            let mut seen = BTreeSet::new();
            let mut made = 0;
            let (mut e, id, ended) = play(&[d], 40, |e, id| {
                note_faults(e, id, &mut seen);
                let state = e.get_omniscient_state(id).expect("state");
                let objects = json!(state.zones.battlefield).to_string();
                made += usize::from(objects.contains("inline."));
                e.serialize_state(id).expect("saved");
            });
            assert_eq!(ended, None, "{ability}");
            assert_eq!(made, 0, "{ability}");
            assert_eq!(seen, definition_errors(), "{ability}");
            assert_eq!(save(&mut e, id), Ok(()), "{ability}");
        }
        // Registration and play give the same reason, and only the trusted host gets it.
        let d = card(
            "test.maker",
            "Artifact",
            json!([activated("held", token(phrase))]),
        );
        let why = fault(&d).expect("fault");
        let why = why.strip_prefix("held: ").expect("ability").to_owned();
        assert!(why.contains(id), "{why}");
        let i: Instruction = serde_json::from_value(token(phrase)).expect("instruction");
        let (w, object) = world(0, 0);
        with_choices(w, move |w, c| {
            let ctx = super::environment::context(P1, object);
            w.instruction(c, &ctx, &i).expect("the match goes on");
            let all = faults(w);
            assert!(all.len() == 1 && all[0].1.contains(&why), "{all:?}");
        });
    }
}

/// REQ-ING-007, R12: grants inside grants are checked with work that grows with the size of the
/// definition and not with the power of its depth.
#[test]
fn req_ing_007_nested_grants_are_bounded() {
    let deepest = json!({"op":"ADD_KEYWORD","keyword":"WARD"});
    for (m, ok) in [
        (json!({"op":"ADD_KEYWORD","keyword":"HASTE"}), true),
        (deepest, false),
    ] {
        let mut m = m;
        for i in 0..12 {
            m = json!({"op":"ADD_KEYWORD","keyword":"BACKUP",
                "params":{"n":1,"ability":grants(&format!("inner{i}"), m)}});
        }
        let d = card("test.maker", "Artifact", json!([grants("held", m)]));
        assert_eq!(fault(&d).is_none(), ok);
    }
}

/// REQ-API-005, REQ-ING-008: a replay log from before a card became UNSUPPORTED is refused and never
/// played with another meaning, whatever the policy says.
#[test]
fn req_api_005_logs_with_a_card_that_is_refused_now_do_not_load() {
    use crate::replay::{DriftEntry, ReplayError, ReplayLog, load_replay_log};
    // CR 603.3d. Neither can a cost on a mode of a triggered ability be paid.
    let costed = modal(triggered("held", json!({})), &[paid("a", 5, true)]);
    for ability in [activated("held", token("ward 2")), costed] {
        let usable = card("test.maker", "Artifact", json!([ability]));
        let (mut e, id) = create(std::slice::from_ref(&usable));
        for _ in 0..3 {
            step(&mut e, id);
        }
        let mut log = e.export_replay_log(id).expect("log");
        let kept = log.header.definition_hashes.clone();
        let pin = log.header.definition_hashes.get_mut("test.maker");
        // As the engine wrote it while the card was AUTO_PARSED.
        *pin.expect("pin") = usable.definition_hash.clone();
        let database = [usable];
        let load = |log: &ReplayLog| load_replay_log(&mut RulesEngine::new(), log, &database, None);
        // The engine keeps the definition as unsupported now, so it is another one.
        let refused = load(&log).expect("a report");
        assert!(refused.session.is_none());
        let [DriftEntry::DefinitionChanged { card_def_id, .. }] = refused.drift.entries.as_slice()
        else {
            panic!("{refused:?}");
        };
        assert_eq!(card_def_id, "test.maker");
        // A log that names the kept definition plays, but not under a policy that refuses it.
        log.header.definition_hashes = kept;
        assert!(load(&log).expect("loads").session.is_some());
        log.header.format.card_policy.on_unsupported = PolicyAction::Reject;
        log.header.format_hash = crate::replay::format_hash(&log.header.format).expect("hash");
        let refused = load(&log).expect_err("refused");
        assert!(matches!(refused, ReplayError::Api(_)), "{refused}");
    }
}

/// The card kind and an ability "held" of each kind and at each depth that has the characteristic
/// effects `list`. The last one is a static ability.
fn changing(list: &Value) -> Vec<(&'static str, Value)> {
    let effect = lasting(list);
    let fixed = |id: &str| json!({"kind":"STATIC","abilityId":id,"effects":list});
    let mut out = holders(&effect);
    let nested = nestings(&effect).into_iter();
    out.extend(nested.map(|i| ("Artifact", activated("held", i))));
    out.push((
        "Sorcery",
        json!({"kind":"SPELL","abilityId":"held","effect":[],
            "modes":{"min":1,"max":1,"modes":[{"id":"m","effect":[effect]}]}}),
    ));
    let inner = json!({"op":"ADD_ABILITY","ability":fixed("inner")});
    out.push(("Artifact", grants("held", inner)));
    out.push(("Artifact", fixed("held")));
    out
}

/// An instruction that creates the characteristic effects `list`.
fn lasting(list: &Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":list})
}

/// One effect of `m` in `layer` on its source.
fn change(layer: &str, m: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":{"ref":"SELF"},"modification":m})
}

/// [`change`] on the objects of the effect in layer `of`.
fn linked(of: &str, layer: &str, m: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":{"sameAsLayer":of},"modification":m})
}

/// A keyword ability to grant, without an id if `id` is empty.
fn keyword(id: &str, name: &str) -> Value {
    let mut out = json!({"kind":"KEYWORD","keyword":name});
    if !id.is_empty() {
        out["abilityId"] = json!(id);
    }
    out
}

/// Modifications that no object can get, with their layer and what the reason holds beside the
/// operation.
fn refused_modifications() -> Vec<(&'static str, Value, &'static str)> {
    let text = |category: &str, from: &str, to: &str| json!({"op":"REPLACE_TEXT_WORD","category":category,"from":from,"to":to});
    let base = json!({"op":"SET_BASE_PT","power":1,"toughness":1});
    let mut odd = base.clone();
    odd["more"] = json!(1);
    let later = json!({"op":"MODIFY_PT","power":{"MEMORY":"later"},"toughness":1});
    // The DSL knows this member. No compiler of play does.
    let defines = json!({"op":"ADD_TYPES","subtypes":["Elf"],"defines":["SUBTYPES"]});
    let flying = json!({"op":"ADD_KEYWORD","keyword":"FLYING"});
    let mut out = vec![
        ("3", text("COLOR_WORD", "", "blue"), "word"),
        ("3", text("COLOR_WORD", "red", ""), "word"),
        ("3", text("NO_SUCH", "red", "blue"), "malformed"),
        ("3", text("CARD_NAME", "one", "other"), "CARD_NAME"),
        ("3", json!({"op":"REMOVE_BRACKETED_TEXT","more":1}), ""),
        ("4", json!({"op":"SET_TYPES"}), ""),
        ("4", json!({"op":"SET_TYPES","subtypes":7}), "subtypes"),
        ("4", json!({"op":"ADD_TYPES","cardTypes":[""]}), "cardTypes"),
        ("4", json!({"op":"ADD_TYPES","colors":["G"]}), ""),
        ("4", defines, ""),
        ("5", json!({"op":"SET_COLORS"}), ""),
        ("5", json!({"op":"SET_COLORS","colors":["teal"]}), ""),
        ("6", json!({"op":"ADD_KEYWORD","keyword":"1st"}), "keyword"),
        ("6", json!({"op":"REMOVE_KEYWORD"}), ""),
        ("6", json!({"op":"REMOVE_KEYWORD","keyword":"FLYING"}), ""),
        ("6", json!({"op":"REMOVE_ALL_ABILITIES","more":1}), ""),
        ("6", json!({"op":"NO_SUCH_OP"}), ""),
        ("6", json!({"op":"ADD_ABILITY"}), ""),
        ("6", json!({"op":"ADD_ABILITIES","abilities":[]}), ""),
        ("7b", odd, ""),
        ("7d", json!({"op":"SWITCH_PT","more":1}), ""),
        // Well-formed, but in a layer that isn't theirs (CR 613.1).
        ("5", json!({"op":"REMOVE_ALL_ABILITIES"}), "layer 5"),
        ("4", flying, "layer 4"),
        ("6", json!({"op":"ADD_TYPES","subtypes":["Elf"]}), "layer 6"),
        ("4", json!({"op":"REMOVE_BRACKETED_TEXT"}), "layer 4"),
        ("7b", later, "layer 7b"),
        // It defines no characteristic (CR 613.4a).
        ("7a", base, "layer 7a"),
    ];
    for (ability, why) in [
        (json!(7), ""),
        (json!("flying"), ""),
        (keyword("", "FLYING"), "abilityId"),
        (keyword("k", "double-strike"), "double-strike"),
        // CR 702.21. No macro can carry it out.
        (keyword("k", "WARD"), "parameter"),
        (keyword("k", "WARD_2"), "parameter"),
    ] {
        let several = json!([keyword("good", "FLYING"), ability]);
        out.push(("6", json!({"op":"ADD_ABILITY","ability":ability}), why));
        out.push(("6", json!({"op":"ADD_ABILITIES","abilities":several}), why));
    }
    out
}

/// Links that name no effect that the group could follow (CR 613.6).
fn bad_links() -> [Value; 2] {
    let pump = || json!({"op":"MODIFY_PT","power":1,"toughness":1});
    let types = change("4", json!({"op":"ADD_TYPES","subtypes":["Elf"]}));
    let colors = change("5", json!({"op":"SET_COLORS","colors":["G"]}));
    let set = json!({"op":"SET_BASE_PT","power":1,"toughness":1});
    [
        json!([types, colors, linked("5", "7c", pump())]),
        json!([change("7c", pump()), linked("7c", "7b", set)]),
    ]
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014, REQ-LAYER-001, CR 613.1: a
/// modification that play can't carry out is a fault in every kind of ability, also in a branch not
/// taken and in a granted ability, and an override with it is refused.
#[test]
fn req_ing_007_modifications_that_play_refuses_are_faults() {
    for (layer, m, part) in refused_modifications() {
        let op = m["op"].as_str().expect("operation").to_owned();
        for (kind, ability) in changing(&json!([change(layer, m)])) {
            unusable(kind, &ability, &[&op, part]);
        }
    }
}

/// REQ-ING-007, REQ-ING-009, REQ-LAYER-003, CR 613.6: the same for an effect whose `sameAsLayer`
/// has no effect to follow.
#[test]
fn req_layer_003_links_without_an_anchor_are_faults() {
    for list in bad_links() {
        for (kind, ability) in changing(&list) {
            unusable(kind, &ability, &["sameAsLayer", " layer "]);
        }
    }
    // The DSL refuses this one in a static ability.
    let grant = json!({"op":"ADD_KEYWORD","keyword":"FLYING"});
    for (kind, ability) in holders(&lasting(&json!([linked("4", "6", grant)]))) {
        unusable(kind, &ability, &["sameAsLayer", "ADD_KEYWORD"]);
    }
}

/// REQ-ING-007, REQ-ING-010a: a later ability and the other face are examined too. A token that
/// can't be created is reported first.
#[test]
fn req_ing_010a_modifications_are_found_on_each_face_and_after_the_tokens() {
    let bad = |id: &str| activated(id, resolved("6", json!({"op":"NO_SUCH_OP"})));
    let good = activated("first", resolved("6", json!({"op":"REMOVE_ALL_ABILITIES"})));
    let d = card("test.maker", "Artifact", json!([good, bad("held")]));
    assert!(fault(&d).expect("fault").contains("NO_SUCH_OP"));
    let mut d = card("test.maker", "Artifact", json!([good]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.abilities = vec![serde_json::from_value(bad("held")).expect("back")];
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    assert!(fault(&d).expect("fault").contains("NO_SUCH_OP"));

    let maker = activated("held", token(""));
    let d = card("test.maker", "Artifact", json!([bad("first"), maker]));
    assert!(fault(&d).expect("fault").contains("invalid token"));
    // Within one ability too.
    let both = json!({"op":"IF",
        "cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}},
        "then":[token("")],"else":[resolved("6", json!({"op":"NO_SUCH_OP"}))]});
    let d = card("test.maker", "Artifact", json!([activated("held", both)]));
    assert!(fault(&d).expect("fault").contains("invalid token"));
}

/// Effects that play carries out.
fn accepted_effects() -> Vec<Value> {
    let words = json!({"op":"REPLACE_TEXT_WORD","category":"COLOR_WORD","from":"red","to":"blue"});
    let types = json!({"op":"ADD_TYPES","subtypes":["Elf"]});
    let pump = json!({"op":"MODIFY_PT","power":1,"toughness":-1});
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}});
    let mut warded = keyword("w", "WARD");
    warded["params"] = json!({"cost":[{"cost":"PAY_MANA","mana":"{2}"}]});
    let several = json!([keyword("f", "FLYING"), warded]);
    let unknown = keyword("n", "NO_SUCH_KEYWORD");
    let mut out: Vec<Value> = [
        ("3", words),
        ("3", json!({"op":"REMOVE_BRACKETED_TEXT"})),
        ("4", types.clone()),
        ("4", json!({"op":"SET_TYPES","cardTypes":["Artifact"]})),
        ("5", json!({"op":"SET_COLORS","colors":["G","U"]})),
        ("5", json!({"op":"SET_COLORS","colors":[]})),
        ("6", json!({"op":"REMOVE_ALL_ABILITIES"})),
        ("6", json!({"op":"ADD_KEYWORD","keyword":"FLYING"})),
        (
            "6",
            json!({"op":"ADD_ABILITY","ability":activated("a", gain)}),
        ),
        ("6", json!({"op":"ADD_ABILITY","ability":unknown})),
        ("6", json!({"op":"ADD_ABILITIES","abilities":several})),
        ("7b", json!({"op":"SET_BASE_PT","power":3,"toughness":3})),
        ("7c", pump.clone()),
        ("7d", json!({"op":"SWITCH_PT"})),
    ]
    .into_iter()
    .map(|(layer, m)| json!([change(layer, m)]))
    .collect();
    let flying = json!({"op":"ADD_ABILITIES","abilities":[keyword("f", "FLYING")]});
    out.push(json!([
        change("4", types),
        linked("4", "6", flying),
        linked("4", "7c", pump),
    ]));
    out
}

/// REQ-ING-007, REQ-ING-008, CR 613.1, 613.6: what play carries out stays accepted wherever it is, and
/// a match applies it without a fault.
#[test]
fn req_ing_008_modifications_that_work_stay_accepted() {
    for list in accepted_effects() {
        // CR 613.6. A static ability that is granted in layer 6 is too late for these layers.
        let layers = list.as_array().expect("effects").iter();
        let early = layers.clone().any(|e| e["layer"].as_str() < Some("6"));
        for (kind, ability) in changing(&list) {
            let d = card("test.maker", kind, json!([ability]));
            let granted = &ability["effects"][0]["modification"]["ability"];
            if early && granted["kind"] == "STATIC" {
                let why = fault(&d).expect("too late");
                assert!(why.contains("granted in layer 6"), "{why}");
                continue;
            }
            assert_eq!(fault(&d), None, "{ability}");
            assert_eq!(registered(&d), (SupportStatus::AutoParsed, vec![]));
        }
        let fixed = json!({"kind":"STATIC","abilityId":"held","effects":list});
        let user = activated("use", lasting(&list));
        let cards = [
            card("test.maker", "Artifact", json!([fixed])),
            card("test.user", "Artifact", json!([user])),
        ];
        let mut seen = BTreeSet::new();
        let (_, _, ended) = play(&cards, 30, |e, id| note_faults(e, id, &mut seen));
        assert_eq!(ended, None, "{list}");
        assert_eq!(seen, BTreeSet::new(), "{list}");
    }
}

/// REQ-ING-008, CR 101.3, 611.2c: what depends on the match is no fault: a number, the objects, the
/// text of an object and the zone or the condition of a static ability.
#[test]
fn req_ing_008_what_only_play_knows_is_no_fault() {
    let pump = |n: Value| json!({"op":"MODIFY_PT","power":n,"toughness":n});
    let mut lists: Vec<Value> = [
        json!({"MEMORY":"later"}),
        json!({"ATTR":{"ref":"SELF","attr":"POWER"}}),
        json!({"MATH":{"op":"ADD","lhs":{"LITERAL":1},"rhs":{"MEMORY":"later"}}}),
        json!({"COUNT":{"zones":["HAND"]}}),
    ]
    .into_iter()
    .map(|n| json!([change("7c", pump(n))]))
    .collect();
    for affected in [
        json!({"ref":"BOUND","var":"$o"}),
        json!({"ref":"TARGET","slot":0}),
        json!({"zones":["HAND"],"pred":"IS_CREATURE"}),
    ] {
        let mut chosen = change("7c", pump(json!(1)));
        chosen["affected"] = affected;
        lists.push(json!([chosen]));
    }
    for list in lists {
        for (kind, ability) in changing(&list) {
            let d = card("test.maker", kind, json!([ability]));
            assert_eq!(fault(&d), None, "{ability}");
        }
    }
    // An unmatched bracket is a matter of the text.
    let strip = change("3", json!({"op":"REMOVE_BRACKETED_TEXT"}));
    let strip = activated("held", lasting(&json!([strip])));
    let mut d = card("test.maker", "Artifact", json!([strip]));
    let text = json!([{"id":"t","kind":"LITERAL","text":"one] two"}]);
    d.faces[0].text = serde_json::from_value(text).expect("text");
    assert_eq!(fault(&d), None);
    let list = [change("7c", pump(json!(1)))];
    let mut ability = json!({"kind":"STATIC","abilityId":"held","effects":list});
    ability["functionsIn"] = json!(["HAND"]);
    let of = |a: &Value| fault(&card("test.maker", "Artifact", json!([a])));
    assert_eq!(of(&ability), None);
    ability["condition"] = json!({"pred":"IS_LAND"});
    assert_eq!(of(&ability), None);
}

/// REQ-ING-007, CR 613.10, 613.11: effects on players and on the rules are applied by other passes, so
/// their operations aren't judged by the layers, neither alone nor next to a characteristic effect.
#[test]
fn req_ing_007_effects_outside_the_layers_stay_accepted() {
    let player = json!({"type":"PLAYER","affected":{"ref":"CONTROLLER"},
        "modification":{"op":"NO_SUCH_OP"}});
    let rule = json!({"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","layer":"5",
        "modification":{"op":"NO_SUCH_OP"}});
    let good = change("6", json!({"op":"ADD_KEYWORD","keyword":"FLYING"}));
    for list in [json!([player]), json!([rule]), json!([player, good, rule])] {
        for (kind, ability) in changing(&list) {
            let d = card("test.maker", kind, json!([ability]));
            assert_eq!(fault(&d), None, "{ability}");
        }
    }
}

/// REQ-ING-007, REQ-ING-008, CR 613.10: no layer judges an effect on players, but a keyword that
/// it grants with a name that can't work is a fault all the same.
#[test]
fn req_ing_007_a_malformed_grant_in_an_effect_on_players_is_refused() {
    let player = |name: &str| {
        json!({"type":"PLAYER","affected":{"ref":"CONTROLLER"},
            "modification":{"op":"ADD_KEYWORD","keyword":name}})
    };
    for (kind, ability) in changing(&json!([player("double-strike")])) {
        unusable(kind, &ability, &["ADD_KEYWORD", "double-strike"]);
    }
    for (kind, ability) in changing(&json!([player("FLYING")])) {
        let d = card("test.maker", kind, json!([ability]));
        assert_eq!(fault(&d), None, "{ability}");
    }
}

/// REQ-ING-007, REQ-LAYER-003, CR 604.3, 113.6a, 613.6: a card that is never on the battlefield applies
/// its characteristic-defining ability to itself, whatever its links say, so that stays accepted.
/// The same ability of a permanent is left out in play and is a fault.
#[test]
fn req_ing_007_abilities_that_a_card_applies_to_itself_stay_accepted() {
    let mut list = json!([
        change("5", json!({"op":"SET_COLORS","colors":["G"]})),
        linked("5", "4", json!({"op":"ADD_TYPES","cardTypes":["Kindred"]})),
    ]);
    for effect in list.as_array_mut().expect("list") {
        effect["isCDA"] = json!(true);
    }
    let ability = json!({"kind":"STATIC","abilityId":"held","effects":list.clone()});
    for kind in ["Sorcery", "Instant", "Dungeon"] {
        let d = card("test.maker", kind, json!([ability]));
        assert_eq!(fault(&d), None, "{kind}");
    }
    // Play applies both effects to the card in a hand.
    let (e, id) = at_priority(&[card("test.maker", "Sorcery", json!([ability]))]);
    let state = json!(e.get_omniscient_state(id).expect("state"));
    let seen = &state["zones"]["hands"]["PLAYER_1"][0]["evaluatedCharacteristics"];
    assert_eq!(seen["colors"], json!(["G"]));
    assert_eq!(seen["cardTypes"], json!(["KINDRED", "SORCERY"]));
    unusable("Artifact", &ability, &["sameAsLayer"]);
    // Next to a text change play applies only the other effect, in every zone.
    let words = json!({"op":"REPLACE_TEXT_WORD","category":"COLOR_WORD","from":"red","to":"blue"});
    list[1] = change("3", words);
    let mixed = json!({"kind":"STATIC","abilityId":"held","effects":list});
    for kind in ["Sorcery", "Artifact"] {
        unusable(kind, &mixed, &["text"]);
    }
    // An effect that the card doesn't apply is judged all the same.
    let bad = grants("held", json!({"op":"NO_SUCH_OP"}));
    unusable("Sorcery", &bad, &["NO_SUCH_OP"]);
}

/// REQ-ING-008, REQ-API-002, CR 101.3: under the Warn policy a match with such a card goes on without
/// the effect. It reports the fault without details, and it can be saved.
#[test]
fn req_api_002_match_leaves_out_what_registration_refuses() {
    let singles = refused_modifications().into_iter();
    let mut lists: Vec<_> = singles
        .map(|(layer, m, _)| json!([change(layer, m)]))
        .collect();
    lists.extend(bad_links());
    for list in lists {
        for ability in [
            json!({"kind":"STATIC","abilityId":"held","effects":list}),
            activated("held", lasting(&list)),
        ] {
            let d = card("test.maker", "Artifact", json!([ability]));
            let mut seen = BTreeSet::new();
            let (mut e, id, ended) = play(&[d], 25, |e, id| {
                note_faults(e, id, &mut seen);
                let events = json!(e.get_domain_events(id, Viewer::Player(P1)).expect("events"));
                for event in events.as_array().expect("list") {
                    if event["type"] == "EngineFaultEvent" {
                        assert_eq!(event["details"], Value::Null);
                    }
                }
            });
            assert_eq!(ended, None, "{ability}");
            assert_eq!(seen, definition_errors(), "{ability}");
            assert_eq!(save(&mut e, id), Ok(()), "{ability}");
        }
    }
}

/// REQ-ING-008, REQ-API-003, REQ-DSL-014: a sandbox grants an ability only if it can work.
#[test]
fn req_api_003_injected_abilities_are_checked_like_granted_ones() {
    let (mut e, id) = at_priority(&[card("test.plain", "Artifact", json!([]))]);
    for (name, ok) in [("WARD", false), ("FLYING", true)] {
        let node = json!({"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"]},
            "modification":{"op":"ADD_ABILITY","ability":keyword("k", name)}});
        let command = SandboxCommand::InjectContinuousEffect {
            node,
            controller: P1,
            source: None,
        };
        assert_eq!(sandbox(&mut e, id, command).is_ok(), ok, "{name}");
    }
}

/// REQ-ING-007, REQ-ING-009, CR 707.9: copy exceptions that no copy can have are faults in every kind
/// of ability, and those that some copy can have are not.
#[test]
fn req_ing_009_copy_exceptions_that_play_refuses_are_faults() {
    let copy =
        |except: Value| json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":except});
    for except in [
        json!({"cardTypes":[""]}),
        json!({"addSubtypes":["","no-such"]}),
        json!({"addCardTypes":["double-strike"]}),
        json!({"abilities":["flying"]}),
        json!({"addAbilities":["flying"]}),
        json!({"counters":{"":1}}),
    ] {
        for (kind, ability) in holders(&copy(except)) {
            unusable(kind, &ability, &[]);
        }
    }
    let good = copy(json!({"addCardTypes":["Artifact"],"counters":{"x":1}}));
    for (kind, ability) in holders(&good) {
        assert_eq!(fault(&card("test.maker", kind, json!([ability]))), None);
    }
}

/// REQ-ING-007, REQ-NFR-006, R12: abilities granted by granted abilities are read at every level.
#[test]
fn req_ing_007_nested_granted_abilities_are_examined() {
    for (op, ok) in [("REMOVE_ALL_ABILITIES", true), ("NO_SUCH_OP", false)] {
        let mut ability = activated("inner", resolved("6", json!({"op":op})));
        for i in 0..12 {
            let m = json!({"op":"ADD_ABILITY","ability":ability});
            ability = activated(&format!("inner{i}"), resolved("6", m));
        }
        ability["abilityId"] = json!("held");
        let d = card("test.maker", "Artifact", json!([ability]));
        assert_eq!(fault(&d).is_none(), ok);
    }
}

/// REQ-ING-008, REQ-DSL-008, CR 613.4: an operation or an effect that the DSL can't read is named also
/// in a granted ability, at any depth. An ability that is unreadable for another reason isn't blamed
/// on its effects.
#[test]
fn req_ing_008_unreadable_effects_of_granted_abilities_are_named() {
    let size = |op: &str, power: Value| json!({"op":op,"power":power,"toughness":1});
    let good = change("7c", size("MODIFY_PT", json!(1)));
    let mut layer = change("5", json!({"op":"SET_COLORS","colors":["G"]}));
    layer["layer"] = json!("9");
    for (bad, op, part) in [
        (
            change("7b", size("SET_BASE_PT", json!("1"))),
            "SET_BASE_PT",
            "power/toughness",
        ),
        (
            change("7c", size("MODIFY_PT", json!([1]))),
            "MODIFY_PT",
            "power/toughness",
        ),
        (
            change("7b", json!({"op":"SET_BASE_PT","power":1})),
            "SET_BASE_PT",
            "toughness",
        ),
        (layer, "SET_COLORS", "Layer"),
    ] {
        let list = json!([good, bad]);
        let fixed = json!({"kind":"STATIC","abilityId":"inner","effects":list});
        for inner in [
            fixed,
            activated("inner", lasting(&list)),
            triggered("inner", lasting(&list)),
        ] {
            let one = json!({"op":"ADD_ABILITY","ability":inner});
            let deeper = activated("outer", lasting(&json!([change("6", one.clone())])));
            let several = json!({"op":"ADD_ABILITIES","abilities":[keyword("f", "FLYING"), inner]});
            let name = format!("STATIC modification {op}: ");
            for m in [one, several, json!({"op":"ADD_ABILITY","ability":deeper})] {
                for held in [
                    grants("held", m.clone()),
                    activated("held", lasting(&json!([change("6", m)]))),
                ] {
                    unusable("Artifact", &held, &["ADD_ABILIT", &name, part]);
                }
            }
        }
    }
    // It has no id. The size that the DSL doesn't read there isn't the reason.
    let hidden = grants("in", size("SET_BASE_PT", json!("1")));
    let mut nameless = activated("in", lasting(&json!([good])));
    nameless
        .as_object_mut()
        .expect("ability")
        .remove("abilityId");
    nameless["effect"][0]["effects"][0] = change("6", json!({"op":"ADD_ABILITY","ability":hidden}));
    let held = grants("held", json!({"op":"ADD_ABILITY","ability":nameless}));
    unusable("Artifact", &held, &["ADD_ABILITY", "abilityId"]);
    let why = fault(&card("test.maker", "Artifact", json!([held]))).expect("fault");
    assert!(!why.contains("SET_BASE_PT"), "{why}");
}

/// Grants flying and then +1/+2 to `affected`.
fn lifting(affected: Value) -> Value {
    let mut first = change("6", json!({"op":"ADD_KEYWORD","keyword":"FLYING"}));
    first["affected"] = affected;
    let pump = json!({"op":"MODIFY_PT","power":1,"toughness":2});
    lasting(&json!([first, linked("6", "7c", pump)]))
}

/// Plays two 2/2 creatures and then the spell "test.maker" with the abilities `abilities` and the text
/// `text`, for a second cost if `alternative`. Attacks with everything if `attack`. Returns the power
/// and toughness of the first player's creatures when the spell and its copy, if it makes one, have
/// resolved, and the damage that the other player took.
fn cast(abilities: Value, text: Value, alternative: bool, attack: bool) -> (Vec<Value>, i64) {
    let mut maker = card("test.maker", "Sorcery", abilities);
    maker.faces[0].text = serde_json::from_value(text).expect("text");
    let maker = maker.seal().expect("seals");
    assert_eq!(fault(&maker), None);
    assert_eq!(registered(&maker), (SupportStatus::AutoParsed, vec![]));
    let mut bear = card("test.bear", "Creature", json!([]));
    bear.faces[0].power = serde_json::from_value(json!({"LITERAL":2})).expect("power");
    bear.faces[0].toughness = bear.faces[0].power.clone();
    let bear = bear.seal().expect("seals");
    let mut e = RulesEngine::new();
    e.register_card_definitions(vec![maker, bear]);
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.starting_hand_size = 3;
    c.starting_player = Some(P1);
    let main = [("test.maker", 1), ("test.bear", 5)];
    let main = main.map(|(id, count)| DeckEntry {
        card_def_id: id.into(),
        count,
    });
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: main.into(),
        sideboard: vec![],
    };
    c.decks = vec![deck; 2];
    let view = |e: &RulesEngine, id| json!(e.get_omniscient_state(id).expect("state"));
    let name = |state: &Value, object: ObjectId| {
        let hand = state["zones"]["hands"]["PLAYER_1"]
            .as_array()
            .expect("hand");
        let key = json!(format!("OBJ_{}", object.get()));
        let card = hand.iter().find(|o| o["objectId"] == key);
        card.map(|o| o["cardDefId"] == "test.maker")
    };
    let mut id = None;
    for seed in 0..200 {
        let made = e.create_match(c.clone(), seed).expect("match");
        if view(&e, made)["zones"]["hands"]["PLAYER_1"]
            .to_string()
            .contains("test.maker")
        {
            id = Some(made);
            break;
        }
    }
    let id = id.expect("a hand with the spell");
    let (mut bears, mut done) = (0, false);
    for _ in 0..200 {
        let q = e
            .get_pending_choice(id)
            .expect("session")
            .expect("question");
        let state = view(&e, id);
        let turn = state["turnInfo"]["turnNumber"].as_u64().expect("turn");
        let over = state["turnInfo"]["phase"]
            .as_str()
            .is_some_and(|p| p.contains("POST"));
        let asks = matches!(q.payload, ChoicePayload::PriorityAction { .. });
        let empty = asks && state["zones"]["stack"] == json!([]);
        if done && empty && (!attack || turn == 3 && over) {
            let field = state["zones"]["battlefield"].as_array().expect("field");
            let sizes = field.iter().map(|o| {
                let seen = &o["evaluatedCharacteristics"];
                let flying = o.to_string().contains("FLYING");
                json!([seen["power"], seen["toughness"], flying])
            });
            let life = state["players"][1]["life"].as_i64().expect("life");
            return (sizes.collect(), 20 - life);
        }
        let q = e
            .get_pending_choice(id)
            .expect("session")
            .expect("question");
        let response = match &q.payload {
            ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
            ChoicePayload::PriorityAction { actions, .. } if q.chooser == P1 && empty && !done => {
                let wanted = |a: &&R| match a {
                    R::InitiateCast {
                        object, cast_mode, ..
                    } => {
                        name(&state, *object) == Some(bears == 2)
                            && (bears < 2 || (cast_mode != "NORMAL") == alternative)
                    }
                    _ => false,
                };
                let found = actions.iter().find(wanted).cloned();
                if found.is_some() {
                    done = bears == 2;
                    bears += 1;
                }
                found.unwrap_or(R::PassPriority)
            }
            ChoicePayload::PriorityAction { .. } => R::PassPriority,
            ChoicePayload::ChooseTargets { slots, .. } => R::SelectTargets {
                targets: slots.iter().map(|s| vec![s.legal[0]]).collect(),
            },
            ChoicePayload::DeclareAttackers { attackers, .. } if q.chooser == P1 => {
                R::SubmitAttackers {
                    attacks: attackers.iter().map(|(a, t)| (*a, t[0])).collect(),
                }
            }
            _ if q.validate(&R::Yes).is_ok() => R::Yes,
            _ => {
                let mut usual = q.default_on_timeout.clone();
                if let R::ConfigureCosts { alternative: a, .. } = &mut usual {
                    *a = alternative.then_some(0);
                }
                usual
            }
        };
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        e.submit_action(id, q.chooser, action).expect("accepted");
        let mut seen = BTreeSet::new();
        note_faults(&e, id, &mut seen);
        assert_eq!(seen, BTreeSet::new());
    }
    panic!("the spell wasn't cast")
}

/// A keyword ability with a free alternative cost.
fn free(name: &str) -> Value {
    json!({"kind":"KEYWORD","abilityId":"mode","keyword":name,
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}})
}

/// REQ-ING-007, REQ-DSL-014, CR 702.96c, 702.148b, 702.99a: the modifications of a spell that is
/// overloaded, cleaved or encoded are read from a rewritten or another ability. They stay accepted and a
/// match applies them.
#[test]
fn req_ing_007_effects_of_rewritten_and_encoded_spells_stay_accepted() {
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let words = json!([{"id":"t","kind":"LITERAL","text":"One [other] thing"}]);
    let (plain, raised) = (json!([2, 2, false]), json!([3, 4, true]));
    // CR 702.96c: instead of its target, the overloaded spell affects each creature.
    let mut aimed = spell("held", lifting(json!({"ref":"TARGET","slot":0})));
    aimed["targets"] = json!([{"slot":0,"selector":creatures,"min":1,"max":1}]);
    let overload = json!([aimed, free("OVERLOAD")]);
    let (mut sizes, _) = cast(overload.clone(), words.clone(), false, false);
    sizes.sort_by_key(ToString::to_string);
    assert_eq!(sizes, [plain, raised.clone()]);
    let (sizes, _) = cast(overload, words.clone(), true, false);
    assert_eq!(sizes, [raised.clone(), raised.clone()]);
    // CR 702.148b.
    let cleave = json!([spell("held", lifting(creatures.clone())), free("CLEAVE")]);
    for alternative in [false, true] {
        let (sizes, _) = cast(cleave.clone(), words.clone(), alternative, false);
        assert_eq!(sizes, [raised.clone(), raised.clone()]);
    }
    // CR 702.99a: the copy that the damage makes applies the effect again on the third turn.
    let cipher = json!([spell("held", lifting(creatures)), keyword("mode", "CIPHER")]);
    let (sizes, damage) = cast(cipher, words, false, true);
    assert_eq!(damage, 4);
    assert_eq!(sizes, [raised.clone(), raised]);
}

/// REQ-ING-007, REQ-TEST-001, CR 613: registration accepts every card that the scenario host plays in the
/// layer scenarios, and the scenarios pass with them.
#[test]
fn req_ing_007_cards_of_the_layer_scenarios_stay_accepted() {
    use crate::scenario::{StateHost, parse_scenario, run_scenario};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let read = |at: std::path::PathBuf| -> Vec<Vec<u8>> {
        let mut files: Vec<_> = std::fs::read_dir(at)
            .expect("directory")
            .map(|e| e.expect("entry").path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        files
            .iter()
            .map(|p| std::fs::read(p).expect("file"))
            .collect()
    };
    let mut library = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(root.join("fixtures/cards")).expect("library") {
        let at = entry.expect("entry").path();
        let files = if at.is_dir() { read(at) } else { vec![] };
        for bytes in files {
            if let Ok(d) = CardDefinitionDSL::from_json(&bytes) {
                library.insert(d.card_def_id.clone(), d);
            }
        }
    }
    let mut changed = BTreeSet::new();
    for bytes in read(root.join("scenarios/layers")) {
        let scenario = parse_scenario(&bytes).expect("scenario");
        let mut host = StateHost::new();
        for id in scenario.setup.card_database.definition_hashes.keys() {
            let d = &library[id];
            assert_eq!(check_inline_tokens(d), Ok(()), "{id}");
            assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]), "{id}");
            if json!(d.faces[0].abilities).to_string().contains("\"CHAR\"") {
                changed.insert(id.clone());
            }
            host.add_card(d.clone()).expect("card");
        }
        let report = run_scenario(&scenario, &mut host);
        assert_eq!(report.problems(), vec![], "{}", scenario.title);
    }
    assert!(changed.len() >= 10, "{changed:?}");
}

/// The zones that nothing can send a card to.
const NO_DESTINATIONS: [&str; 3] = ["STACK", "ANTE", "OUTSIDE_GAME"];

pub(super) fn moves(zone: &str) -> Value {
    json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":zone})
}

fn searches(zone: &str) -> Value {
    json!({"op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},"selector":{"zones":["LIBRARY"]},
        "count":{"LITERAL":1},"toZone":zone})
}

fn exiles(objects: Value, duration: &str) -> Value {
    json!({"op":"EXILE_UNTIL","objects":objects,"duration":{"kind":duration}})
}

fn aimed(slot: u64) -> Value {
    exiles(json!({"ref":"TARGET","slot":slot}), "UNTIL_END_OF_TURN")
}

/// The target slot `slot` for an object in one of `zones`.
fn slot(slot: u64, zones: &[&str]) -> Value {
    json!({"slot":slot,"selector":{"zones":zones},"min":0,"max":1})
}

/// A replacement that sends what would go to the graveyard to `zone`.
fn redirects(zone: &str) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"held","functionsIn":["BATTLEFIELD"],
        "match":{"event":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"},
            "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":zone}}]})
}

/// The fault of the ability `held` of a sorcery, or of an artifact if it is no spell ability.
pub(super) fn fault_of(held: &Value) -> Option<String> {
    let kind = if held["kind"] == "SPELL" {
        "Sorcery"
    } else {
        "Artifact"
    };
    fault(&card("test.maker", kind, json!([held])))
}

/// Whether `held` is refused because an EXILE_UNTIL takes an object from the stack.
fn leaves_stack(held: &Value) -> bool {
    fault_of(held).is_some_and(|why| why.contains("EXILE_UNTIL from STACK"))
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-010, CR 112.1, 405.1, 601.2a: no instruction puts a card onto the
/// stack, into the ante or outside the game, whatever holds it. Registration and an override are
/// refused with a fault that names the ability, the instruction and the zone.
#[test]
fn req_ing_008_moves_to_no_destination_are_faults() {
    for zone in NO_DESTINATIONS {
        for (op, i) in [("MOVE", moves(zone)), ("SEARCH_LIBRARY", searches(zone))] {
            let part = format!("held: {op} to {zone}: ");
            for (kind, ability) in holders(&i) {
                unusable(kind, &ability, &[&part]);
            }
            for nested in nestings(&i) {
                let why = fault_of(&activated("held", nested.clone()));
                assert!(why.is_some_and(|w| w.starts_with(&part)), "{nested}");
            }
        }
    }
}

/// REQ-DSL-009, REQ-ING-007, REQ-ING-008, CR 112.1: the same for a replacement that changes a
/// destination, printed or granted.
#[test]
fn req_dsl_009_redirections_to_no_destination_are_faults() {
    for zone in NO_DESTINATIONS {
        let part = format!("held: MODIFY_EVENT to {zone}: ");
        unusable("Artifact", &redirects(zone), &[&part]);
        let mut inner = redirects(zone);
        inner["abilityId"] = json!("inner");
        let granted = grants("held", json!({"op":"ADD_ABILITY","ability":inner}));
        unusable("Artifact", &granted, &[&part]);
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-009, CR 903.9b: the other six zones stay accepted, and a
/// matcher and a selector may name the stack.
#[test]
fn req_ing_008_destinations_that_work_stay_accepted() {
    for zone in [
        "LIBRARY",
        "HAND",
        "BATTLEFIELD",
        "GRAVEYARD",
        "EXILE",
        "COMMAND",
    ] {
        for i in [moves(zone), searches(zone)] {
            for (kind, ability) in holders(&i) {
                let d = card("test.maker", kind, json!([ability]));
                assert_eq!(fault(&d), None, "{ability}");
            }
        }
        assert_eq!(fault_of(&redirects(zone)), None, "{zone}");
    }
    let mut from_stack = redirects("EXILE");
    for (from, to) in [("STACK", "GRAVEYARD"), ("HAND", "STACK")] {
        from_stack["match"]["filters"] = json!({"from":from,"to":to,"castFrom":"HAND"});
        assert_eq!(fault_of(&from_stack), None);
    }
    // Play passes over another name than that of a zone.
    let mut named = redirects("EXILE");
    named["replaceWith"][0]["set"]["to"] = json!("SOMEWHERE");
    let why = fault_of(&named).expect("no zone");
    assert!(why.contains("this change isn't supported"), "{why}");
    // A spell may be exiled for good.
    let spells = json!({"zones":["STACK"]});
    let exile = json!({"op":"MOVE","objects":spells,"toZone":"EXILE"});
    assert_eq!(fault_of(&spell("held", exile)), None);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-010, CR 610.3, 112.1: a spell can't return to the stack, so its
/// exile with an end is a fault wherever the selector or the target slot names the stack.
#[test]
fn req_ing_008_exiling_a_spell_until_something_is_a_fault() {
    let part = "held: EXILE_UNTIL from STACK: ";
    for zones in [json!(["STACK"]), json!(["BATTLEFIELD", "STACK"])] {
        let i = exiles(json!({"zones":zones}), "UNTIL_END_OF_TURN");
        for (kind, ability) in holders(&i) {
            unusable(kind, &ability, &[part]);
        }
        for nested in nestings(&i) {
            assert!(fault_of(&spell("held", nested)).is_some());
        }
        let zones: Vec<_> = zones
            .as_array()
            .expect("list")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for mut held in [
            spell("held", aimed(3)),
            activated("held", aimed(3)),
            triggered("held", aimed(3)),
        ] {
            held["targets"] = json!([slot(0, &["BATTLEFIELD"]), slot(3, &zones)]);
            let kind = if held["kind"] == "SPELL" {
                "Sorcery"
            } else {
                "Artifact"
            };
            unusable(kind, &held, &[part]);
            held["effect"] = json!([aimed(0)]);
            assert_eq!(fault_of(&held), None);
            // An exile that never ends has no return.
            for duration in ["PERMANENT", "PERPETUAL"] {
                let forever = |objects| json!([exiles(objects, duration)]);
                held["effect"] = forever(json!({"ref":"TARGET","slot":3}));
                assert_eq!(fault_of(&held), None);
                held["effect"] = forever(json!({"zones":zones}));
                assert_eq!(fault_of(&held), None);
            }
        }
    }
    // Only the zones of the selector itself count.
    let spells = json!({"COUNT":{"zones":["STACK"]}});
    let counted = json!({"zones":["BATTLEFIELD"],"count":spells});
    let compared = json!({"zones":["BATTLEFIELD"],"pred":"COMPARE","cmp":"GE","lhs":spells,
        "rhs":{"LITERAL":1}});
    for objects in [counted, compared] {
        let i = exiles(objects.clone(), "UNTIL_END_OF_TURN");
        assert_eq!(fault_of(&spell("held", i)), None, "{objects}");
        let mut held = spell("held", aimed(0));
        held["targets"] = json!([{"slot":0,"selector":objects,"min":0,"max":1}]);
        assert_eq!(fault_of(&held), None, "{objects}");
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-010, CR 610.3: a spell may not be exiled for any duration that can
/// end, and may be for those that never do. Every kind of the DSL is tried.
#[test]
fn req_ing_008_exiling_a_spell_for_any_duration_that_can_end_is_a_fault() {
    let me = json!({"ref":"CONTROLLER"});
    let one = json!({"LITERAL":1});
    for kind in DurationAST::KINDS {
        let mut duration = json!({"kind":kind});
        match kind {
            "UNTIL" => {
                duration["step"] = json!("END");
                duration["whose"] = me.clone();
            }
            "FOR_AS_LONG_AS" => {
                duration["predicate"] = json!({"pred":"COMPARE","cmp":"EQ","lhs":one,"rhs":one});
            }
            "WHILE_CONTROLLED_BY" | "UNTIL_END_OF_NEXT_TURN_OF" | "UNTIL_BECOMES_MONARCH" => {
                duration["player"] = me.clone();
            }
            "UNTIL_EVENT" => {
                duration["event"] = json!({"kind":"DIES","subject":{"ref":"SELF"}});
            }
            // A new kind with members of its own can't be read here, and the test fails.
            _ => {}
        }
        let read: DurationAST = serde_json::from_value(duration.clone()).expect(kind);
        assert_eq!(read.kind(), kind);
        let held = spell(
            "held",
            json!({"op":"EXILE_UNTIL","objects":{"zones":["STACK"]},"duration":duration}),
        );
        let why = fault_of(&held);
        if ["PERMANENT", "PERPETUAL"].contains(&kind) {
            assert_eq!(why, None, "{kind}");
        } else {
            let part = "held: EXILE_UNTIL from STACK";
            assert!(why.is_some_and(|w| w.starts_with(part)), "{kind}");
        }
    }
}

/// REQ-ING-007, REQ-DSL-010, REQ-DSL-014, CR 610.3: the parameters of a granted keyword belong to the
/// ability that it stands for, so a target in them is none of the ability that grants it.
#[test]
fn req_ing_007_a_granted_keyword_has_no_targets_of_its_giver() {
    let boast = json!({"op":"ADD_KEYWORD","keyword":"BOAST",
        "params":{"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[aimed(0)]}});
    let mut grant = change("6", boast);
    grant["affected"] = json!({"ref":"SELF"});
    let mut held = activated("held", lasting(&json!([grant])));
    held["targets"] = json!([slot(0, &["STACK"])]);
    assert_eq!(fault_of(&held), None);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-010, CR 610.3: a filter writes its predicate beside its zones. One
/// that compares with a target is no target reference, neither as the objects of an exile nor as the
/// selector of a slot.
#[test]
fn req_ing_008_a_predicate_with_a_target_is_no_target() {
    let same = |zones: Value| json!({"zones":zones,"pred":"SAME_AS","ref":"TARGET","slot":0});
    let near = exiles(same(json!(["BATTLEFIELD"])), "UNTIL_END_OF_TURN");
    for (zones, pred) in [
        (json!(["STACK"]), "IS_CARD_OR_TOKEN"),
        (json!(["BATTLEFIELD", "STACK"]), "IS_CREATURE"),
    ] {
        let mut held = activated("held", near.clone());
        held["targets"] =
            json!([{"slot":0,"selector":{"zones":zones,"pred":pred},"min":1,"max":1}]);
        let d = card("test.maker", "Artifact", json!([held]));
        assert_eq!(registered(&d), (SupportStatus::AutoParsed, vec![]));
        // The slot itself is still refused, and so is a filter that lists the stack.
        for objects in [json!({"ref":"TARGET","slot":0}), same(zones)] {
            held["effect"] = json!([exiles(objects, "UNTIL_END_OF_TURN")]);
            unusable("Artifact", &held, &["held: EXILE_UNTIL from STACK: "]);
        }
    }
    let mut held = activated("held", aimed(1));
    held["targets"] = json!([slot(0, &["STACK"]),
        {"slot":1,"selector":same(json!(["BATTLEFIELD"])),"min":0,"max":1}]);
    // Not an exile from the stack, but choices that would be offered without the first target.
    let fault = fault_of(&held).expect("linked slots");
    assert!(fault.contains("target slot 1 names a target"), "{fault}");
}

/// REQ-ING-007, REQ-DSL-010, CR 610.3: a target slot is that of the nearest mode or ability that
/// declares it. Delayed triggers use the targets around them, granted abilities don't.
#[test]
fn req_ing_007_target_slots_are_those_in_scope() {
    let (stack, field) = (|n| slot(n, &["STACK"]), |n| slot(n, &["BATTLEFIELD"]));
    let modal = |own: Value, effect: Value, modes: Value| {
        let mut held = spell("held", aimed(0));
        held["targets"] = own;
        held["effect"] = effect;
        held["modes"] = json!({"min":1,"max":1,"modes":modes});
        if held["targets"] == json!([]) {
            held.as_object_mut().expect("ability").remove("targets");
        }
        held
    };
    let mode = |id: &str, targets: Value, effect: Value| json!({"id":id,"targets":targets,"effect":effect});
    let plain = json!({"id":"p","effect":[]});
    let (none, go) = (json!([]), json!([aimed(0)]));
    for (held, refused) in [
        // The slot of the mode hides that of the ability, in both directions.
        (
            modal(
                json!([field(0)]),
                none.clone(),
                json!([mode("a", json!([stack(0)]), go.clone())]),
            ),
            true,
        ),
        (
            modal(
                json!([stack(0)]),
                none.clone(),
                json!([mode("a", json!([field(0)]), go.clone())]),
            ),
            false,
        ),
        // A mode without the slot uses that of the ability.
        (
            modal(
                json!([stack(0)]),
                none.clone(),
                json!([mode("a", json!([field(1)]), go.clone())]),
            ),
            true,
        ),
        // The effect of the ability uses its own slot, or else that of a mode.
        (
            modal(
                json!([field(0)]),
                go.clone(),
                json!([mode("a", json!([stack(0)]), none.clone())]),
            ),
            false,
        ),
        (
            modal(
                none.clone(),
                go.clone(),
                json!([
                    plain,
                    mode("a", json!([stack(0)]), none.clone()),
                    mode("b", json!([field(0)]), none.clone())
                ]),
            ),
            true,
        ),
        (
            modal(
                json!([stack(1)]),
                go.clone(),
                json!([mode("a", json!([field(0)]), none.clone())]),
            ),
            false,
        ),
        // Nothing declares it.
        (modal(json!([stack(1)]), go.clone(), json!([plain])), false),
    ] {
        // Another shape of these can be a fault too: slots with one number (#474).
        assert_eq!(leaves_stack(&held), refused, "{held}");
    }

    // The same for a mode that is chosen on resolution, below other instructions.
    let choose = |targets: Value| {
        json!({"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
            "modes":[{"id":"m","targets":targets,"effect":[aimed(0)]}]})
    };
    for (outer, inner, refused) in [(field(0), stack(0), true), (stack(0), field(0), false)] {
        for nested in nestings(&choose(json!([inner]))) {
            let mut held = activated("held", nested);
            held["targets"] = json!([outer]);
            // The targets of the mode themselves are a fault (#473), reported after this one.
            assert!(fault_of(&held).is_some(), "{held}");
            assert_eq!(leaves_stack(&held), refused, "{held}");
        }
    }

    // The slot of the ability, from each nesting. The last two are granted abilities.
    let around = nestings(&aimed(0));
    let own = around.len() - 2;
    for (n, nested) in around.into_iter().enumerate() {
        let mut held = activated("held", nested);
        held["targets"] = json!([stack(0)]);
        assert_eq!(fault_of(&held).is_some(), n < own, "{held}");
    }
    // A granted keyword has its own targets too.
    let backup = json!({"op":"ADD_KEYWORD","keyword":"BACKUP",
        "params":{"n":1,"ability":activated("inner", aimed(0))}});
    let mut held = activated("held", resolved("6", backup));
    held["targets"] = json!([stack(0)]);
    assert_eq!(fault_of(&held), None);
}

/// REQ-ING-008, R12: a granted ability is untrusted JSON. Shapes that no ability has don't panic, and a
/// member of a wrong type is no destination.
#[test]
fn req_ing_008_odd_shapes_are_no_destinations() {
    let odd = [
        json!(false),
        json!(1.5),
        json!(-1),
        json!("SOMEWHERE"),
        json!([]),
        json!(["STACK", 1, false]),
        json!({"zones":"STACK"}),
        json!({"modes":[[]]}),
        json!({"ref":"TARGET","slot":-1}),
        json!({"ref":"TARGET","slot":(1u64 << 53) - 1}),
    ];
    for v in &odd {
        let mut seen = vec![];
        for op in ["MOVE", "SEARCH_LIBRARY", "MODIFY_EVENT", "EXILE_UNTIL"] {
            for key in ["toZone", "set", "objects", "duration", "targets", "modes"] {
                let mut i = json!({"op":op,"toZone":"HAND","set":{"to":v},"objects":{"zones":["STACK"]},
                    "duration":{"kind":"PERMANENT"},"targets":[{"slot":v,"selector":v},v],
                    "modes":{"modes":[{"targets":[v]},v]}});
                i[key] = v.clone();
                seen.push(i);
            }
        }
        for i in seen {
            // Only a zone name and a readable selector are judged.
            let named = misplaced(i.as_object().expect("instruction"), |_| true);
            assert!(named.is_none_or(|w| w.starts_with("EXILE_UNTIL from")));
            // The DSL refuses a number with a fraction before the walk.
            if v.is_f64() {
                continue;
            }
            // The ability can't be read, and that is the fault; the walk goes through it first.
            let mut inner = activated("inner", i);
            inner["targets"] = v.clone();
            inner["modes"] = json!({"modes":v});
            let held = grants("held", json!({"op":"ADD_ABILITY","ability":inner}));
            let why = fault_of(&held).expect("unreadable");
            assert!(why.contains("ADD_ABILITY"), "{why}");
        }
    }
}

/// REQ-ING-008, REQ-NFR-006, R12: declarations inside declarations cost work and memory that grow
/// with the size of the definition.
#[test]
fn req_ing_008_nested_target_slots_are_bounded() {
    let many: Vec<_> = (1..400).map(|n| slot(n, &["BATTLEFIELD"])).collect();
    for zone in ["STACK", "BATTLEFIELD"] {
        let mut i = aimed(0);
        for _ in 0..24 {
            i = json!({"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
                "modes":[{"id":"m","targets":many,"effect":vec![i; 1]}, {"id":"n","effect":[aimed(9)]}]});
        }
        let mut held = activated("held", i);
        held["targets"] = json!([slot(0, &[zone])]);
        assert_eq!(leaves_stack(&held), zone == "STACK");
    }
}

/// REQ-ING-008, REQ-DSL-010: the first token fault is still reported before a destination.
#[test]
fn req_ing_008_tokens_are_reported_before_destinations() {
    let mut held = spell("held", moves("STACK"));
    held["effect"] = json!([moves("STACK"), token("double-strike")]);
    let why = fault_of(&held).expect("fault");
    assert!(why.starts_with("held: invalid token: "), "{why}");
}

/// A mode that gains `gain` life, with a cost of 3 life if `costed`.
fn paid(id: &str, gain: u64, costed: bool) -> Value {
    let mut m = json!({"id":id,"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
        "amount":{"LITERAL":gain}}]});
    if costed {
        m["cost"] = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]);
    }
    m
}

/// `ability` with one of `modes` instead of an effect.
pub(super) fn modal(mut ability: Value, modes: &[Value]) -> Value {
    ability["effect"] = json!([]);
    ability["modes"] = json!({"min":1,"max":1,"modes":modes});
    ability
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-006, CR 603.3c, 603.3d: a cost on any mode of a triggered ability
/// is a fault that names the ability and the mode, in print, granted, in the effect of a delayed or
/// reflexive trigger and in a parameter of a keyword. An override with it is refused.
#[test]
fn req_ing_008_costs_on_modes_of_triggered_abilities_are_faults() {
    let any = paid("x", 1, false);
    let first = [paid("free", 7, false), paid("dear", 5, true)];
    let second = [paid("dear", 5, true), paid("free", 7, false)];
    for modes in [&first[..], &second, &first[1..]] {
        let printed = modal(triggered("held", any.clone()), modes);
        unusable("Artifact", &printed, &["ability held", "mode dear", "cost"]);
        let inner = modal(triggered("inner", any.clone()), modes);
        let parts = ["held: ", "ability inner", "mode dear", "cost"];
        for m in [
            json!({"op":"ADD_ABILITY","ability":inner}),
            json!({"op":"ADD_ABILITIES","abilities":[inner]}),
        ] {
            unusable("Artifact", &grants("held", m.clone()), &parts);
            // Also in a delayed and in a reflexive trigger.
            for i in nestings(&resolved("6", m)) {
                unusable("Artifact", &activated("held", i), &parts);
            }
        }
        let backup = json!({"kind":"KEYWORD","abilityId":"held","keyword":"BACKUP",
            "params":{"n":1,"ability":inner}});
        unusable("Artifact", &backup, &parts);
    }
}

/// REQ-ING-008, REQ-DSL-005, REQ-DSL-007, CR 700.2h, 118.8a, 602.2b: a spell and an activated ability
/// charge the cost of a mode, so it stays accepted there, also when the ability is granted. So do the
/// modes of a trigger and of an instruction without one, and a matcher of the same kind.
#[test]
fn req_ing_008_modes_that_work_stay_accepted() {
    let any = paid("x", 1, false);
    let costed = [paid("dear", 5, true), paid("free", 7, false)];
    let free = [paid("a", 5, false), paid("b", 7, false)];
    let mut on_trigger = modal(triggered("held", any.clone()), &free);
    on_trigger["trigger"]["event"] = json!({"kind":"TRIGGERED"});
    let inner = modal(activated("inner", any.clone()), &costed);
    let choose = json!({"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
        "modes":free});
    for held in [
        modal(spell("held", any.clone()), &costed),
        modal(activated("held", any.clone()), &costed),
        modal(triggered("held", any), &free),
        on_trigger,
        grants("held", json!({"op":"ADD_ABILITY","ability":inner})),
        triggered("held", choose),
    ] {
        assert_eq!(fault_of(&held), None, "{held}");
        let d = card(
            "test.maker",
            if held["kind"] == "SPELL" {
                "Sorcery"
            } else {
                "Artifact"
            },
            json!([held]),
        );
        assert_eq!(
            registered(&d),
            (SupportStatus::AutoParsed, vec![]),
            "{held}"
        );
    }
}

/// REQ-ING-008, R12: what only looks like a triggered ability is none. A keyword doesn't read the
/// value of a parameter that it doesn't know, so nothing is judged there.
#[test]
fn req_ing_008_lookalikes_of_triggered_abilities_are_no_faults() {
    let costed = [paid("dear", 5, true)];
    let real = modal(triggered("inner", json!({})), &costed);
    let holding = |v: &Value| json!({"kind":"KEYWORD","abilityId":"held","keyword":"FLYING","params":{"note":v}});
    assert!(fault_of(&holding(&real)).is_some(), "the walk reaches it");
    let mut no_trigger = real.clone();
    no_trigger.as_object_mut().expect("map").remove("trigger");
    let mut extra = real.clone();
    extra["note"] = json!(1);
    let mut unread_cost = real.clone();
    unread_cost["modes"]["modes"][0]["cost"] = json!([]);
    let mut odd_modes = real.clone();
    odd_modes["modes"] = json!([{"cost":1}]);
    let mut odd_list = real.clone();
    odd_list["modes"]["modes"] = json!({"cost":1});
    for v in [no_trigger, extra, unread_cost, odd_modes, odd_list] {
        assert_eq!(fault_of(&holding(&v)), None, "{v}");
    }
}

/// The labels and the costs of the modes in one question.
pub(super) type Offer = (Vec<String>, Vec<String>);

/// The life of the first player, the offered modes and the reasons of the faults of a match with
/// only `ability` under the Warn policy.
pub(super) fn play_modes(kind: &str, ability: &Value) -> (BTreeSet<i64>, Vec<Offer>, Vec<String>) {
    let viewers = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];
    let (mut lives, mut offered, mut why) = (BTreeSet::new(), vec![], vec![]);
    let d = card("test.maker", kind, json!([ability]));
    let (mut e, id, ended) = play(&[d], 30, |e, id| {
        let state = json!(e.get_omniscient_state(id).expect("state"));
        lives.insert(state["players"][0]["life"].as_i64().expect("life"));
        let q = e.get_pending_choice(id).expect("session").expect("choice");
        if let ChoicePayload::ChooseModes {
            labels, mode_costs, ..
        } = q.payload
        {
            offered.push((labels, mode_costs));
        }
        why.extend(reasons(e, id));
        for v in viewers {
            // REQ-CORE-004. Only the trusted host gets the reason.
            let events = json!(e.get_domain_events(id, v).expect("events"));
            for event in events.as_array().expect("list") {
                if event["type"] == "EngineFaultEvent" {
                    assert_eq!(event["kind"], crate::loops::DEFINITION_ERROR);
                    assert_eq!(event["details"], Value::Null);
                }
            }
        }
    });
    assert_eq!(ended, None, "{ability}");
    assert_eq!(save(&mut e, id), Ok(()), "{ability}");
    (lives, offered, why)
}

/// REQ-EVENT-002, REQ-NET-004, REQ-CORE-004, CR 603.3c, 603.3d: under the Warn policy a costed mode of
/// a trigger never happens for free. Another mode can be chosen, and without one the ability is
/// removed. Each time it is reported to the trusted host alone.
#[test]
fn req_event_002_costed_modes_of_a_trigger_never_happen_for_free() {
    let enters = |modes: &[Value]| modal(triggered("enters", json!({})), modes);
    let one_left = enters(&[paid("a", 5, true), paid("b", 7, false)]);
    let (lives, offered, why) = play_modes("Artifact", &one_left);
    assert!(
        lives.contains(&27) && lives.iter().all(|n| (n - 20) % 7 == 0),
        "{lives:?}"
    );
    assert!(!offered.is_empty());
    let only = (vec!["b".to_owned()], vec![]);
    assert!(offered.iter().all(|o| *o == only), "{offered:?}");
    assert!(
        why.iter().all(|w| w.contains(": a; ability=enters")),
        "{why:?}"
    );
    assert!(!why.is_empty());

    let (lives, offered, why) = play_modes("Artifact", &enters(&[paid("a", 5, true)]));
    assert_eq!(lives, [20].into());
    assert!(offered.is_empty());
    assert!(
        !why.is_empty() && why.iter().all(|w| w.contains(": a; ability=enters")),
        "{why:?}"
    );
}

/// REQ-CAST-001, REQ-DSL-007, CR 700.2h, 118.8a, 602.2b: a spell and an activated ability still list
/// the cost of a mode and charge it.
#[test]
fn req_cast_001_costed_modes_of_spells_and_activated_abilities_are_paid() {
    let modes = [paid("a", 5, true), paid("b", 7, false)];
    for (kind, ability) in [
        ("Sorcery", modal(spell("held", json!({})), &modes)),
        ("Artifact", modal(activated("held", json!({})), &modes)),
    ] {
        let (lives, offered, why) = play_modes(kind, &ability);
        assert!(lives.contains(&17) && lives.contains(&22), "{lives:?}");
        assert!(!lives.contains(&25), "{lives:?}");
        assert!(!offered.is_empty());
        for (labels, costs) in &offered {
            assert_eq!(labels, &["a", "b"]);
            assert!(
                costs.len() == 2 && !costs[0].is_empty() && costs[1].is_empty(),
                "{costs:?}"
            );
        }
        assert_eq!(why, Vec::<String>::new());
    }
}

/// REQ-DSL-010, REQ-ING-010a. The token's compiled abilities must be installed
/// before entry. A malformed grant invalidates the whole token at registration.
#[test]
fn req_ing_010a_compiled_token_abilities() {
    let draw = json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}});
    let grant = activated("granted", draw.clone());
    let mut op = token("flying");
    op["inline"]["compiledAbilities"] = json!([grant]);
    let def = card(
        "synthetic-grant",
        "Sorcery",
        json!([spell("creator", op.clone())]),
    );
    assert_eq!(fault(&def), None);
    let instruction: Instruction = serde_json::from_value(op.clone()).unwrap();
    let (w, id) = world(0, 0);
    with_choices(w, move |w, c| {
        let ctx = super::environment::context(P1, id);
        w.instruction(c, &ctx, &instruction).unwrap();
        assert!(faults(w).is_empty(), "{:?}", faults(w));
        let created = w
            .permanents
            .ids()
            .into_iter()
            .find(|o| {
                w.zones
                    .object(*o)
                    .is_some_and(|obj| w.events.markers().is_token(obj.card))
            })
            .expect("created token");
        let token = &w.defs[&w.zones.object(created).unwrap().card];
        assert_eq!(token.faces[0].abilities.len(), 2);
        assert_eq!(token.faces[0].abilities[1].base().ability_id, "granted");
        let copy = w.public_copy_definition(created).expect("copy");
        assert_eq!(copy.faces[0].abilities, token.faces[0].abilities);
    });
    // The outer DSL decoder already rejects null entries.
    op["inline"]["compiledAbilities"] = Value::Null;
    assert!(serde_json::from_value::<Instruction>(op.clone()).is_err());
    for invalid in [
        json!([]),
        json!([{}]),
        json!([spell("spell", draw.clone())]),
        json!([grant, grant]),
        json!([activated("token0", draw.clone())]),
        json!([triggered("bad", token("double-strike"))]),
        json!([triggered("bad", token("ward"))]),
    ] {
        op["inline"]["compiledAbilities"] = invalid.clone();
        let d = card(
            "synthetic-fault",
            "Artifact",
            json!([activated("held", op.clone())]),
        );
        assert!(fault(&d).is_some(), "{invalid}");
    }
}

#[test]
fn req_ing_010a_attached_role_and_copy_token_guards() {
    for op in [
        json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},"count":{"LITERAL":1},"modifiers":{"attachedTo":{"ref":"SELF"}}}),
        json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Enchantment"],"subtypes":["Aura"]},"count":{"LITERAL":1},"modifiers":{"attachedTo":{"ref":"CONTROLLER"}}}),
        json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":{"removeSupertypes":["Artifact"]}}),
        json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":{"compiledAbilities":[]}}),
        json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":{"compiledAbilities":[{"kind":"KEYWORD","keyword":"UNKNOWN","abilityId":"local"}]}}),
    ] {
        let d = card(
            "test.maker",
            "Artifact",
            json!([activated("held", op.clone())]),
        );
        assert!(fault(&d).is_some(), "{op}");
    }
}

#[test]
fn req_cast_002_kicker_target_requires_an_announced_cost() {
    let mut target = slot(0, &["BATTLEFIELD"]);
    target["ifCost"] = json!("KICKED");
    let kicker = json!({"kind":"KEYWORD","abilityId":"extra","keyword":"KICKER",
        "params":{"multi":false,"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}});
    let mut held = spell("held", aimed(0));
    held["targets"] = json!([target]);
    assert!(fault_of(&held).unwrap().contains("ifCost"));
    assert!(fault(&card("test.withfee", "Instant", json!([held, kicker]))).is_none());
    let mut nested = triggered("held", aimed(0));
    nested["targets"] = json!([target]);
    assert!(
        fault(&card("test.misplaced", "Artifact", json!([nested, kicker])))
            .unwrap()
            .contains("ifCost")
    );
}
