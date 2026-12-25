// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inline tokens with ability phrases that name no keyword, and granted keywords that no saved match
//! can hold. Synthetic definitions only.
use super::host_tests::{faults, with_choices, world};
use super::inline_tokens::check_inline_tokens;
use super::*;
use crate::api::test_support::{P1, P2, config, defs};
use crate::api::{IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::sandbox::{SandboxCommand, SandboxRequest};
use crate::support::{CardOverride, Change, Selector};
use crate::view::Viewer;
use fineprint_dsl::card::{AbilityAST, FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Names that no keyword can have after a phrase was turned into an id.
const MALFORMED: [&str; 4] = ["", "double-strike", "\u{221e}", "1st"];

fn token(phrase: &str) -> Value {
    json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},
        "inline":{"abilities":[phrase],"cardTypes":["Artifact"]}})
}

fn card(id: &str, kind: &str, abilities: Value) -> CardDefinitionDSL {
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

fn spell(id: &str, effect: Value) -> Value {
    json!({"kind":"SPELL","abilityId":id,"effect":[effect]})
}

fn activated(id: &str, effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"TAP_SOURCE"}],"effect":[effect]})
}

fn triggered(id: &str, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]})
}

/// A static ability with one layer 6 modification of its source.
fn grants(id: &str, modification: Value) -> Value {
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
fn resolved(layer: &str, modification: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"CHAR","layer":layer,"affected":{"zones":["BATTLEFIELD"]},
            "modification":modification}]})
}

/// Instructions that hold `t` at some depth.
fn nestings(t: &Value) -> Vec<Value> {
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

fn fault(d: &CardDefinitionDSL) -> Option<String> {
    let why = check_inline_tokens(d).err();
    if let Some(why) = &why {
        assert!(why.starts_with("held: "), "{why}");
    }
    why
}

/// Registers `d` and returns its status and its faults.
fn registered(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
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
fn play(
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
fn reasons(e: &RulesEngine, id: MatchSessionId) -> Vec<String> {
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

/// REQ-ING-008: a compiled database can't declare a card with a malformed grant usable.
#[test]
fn req_ing_008_database_with_a_malformed_grant_is_refused() {
    use crate::api::CardDatabaseArtifact;
    use crate::api::artifact::CompiledDatabase;
    for (name, accepted) in [("FLYING", 1), ("double-strike", 0)] {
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
        assert_eq!(report.accepted.len(), accepted, "{name}: {report:?}");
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
fn unusable(kind: &'static str, ability: &Value, parts: &[&str]) {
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
    assert!(report.rejected[0].reason.contains(&why), "{report:?}");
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
    let unplayable = ["INFINITY", "MAX_SPEED", "POWER_UP", "AURA_SWAP"];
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
        assert_eq!(registered(&d).0, SupportStatus::AutoParsed, "{phrase}");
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

/// REQ-ING-008, REQ-DSL-014, CR 701, 702: nothing that a keyword or a keyword action stands for is
/// refused, the tokens it creates from phrases and the keywords it grants included.
#[test]
fn req_dsl_014_every_expansion_passes_the_check() {
    let holding = |abilities: Vec<AbilityAST>| {
        let mut d = card("test.maker", "Artifact", json!([]));
        d.faces[0].abilities = abilities;
        check_inline_tokens(&d)
    };
    let mut untested = Vec::new();
    for m in super::combat::ALL_KEYWORDS.iter() {
        let mut expanded = 0;
        for k in instances(m.id, m.params) {
            let Ok(e) = super::combat::ALL_KEYWORDS.expand(&k) else {
                continue;
            };
            expanded += 1;
            assert_eq!(holding(e.abilities), Ok(()), "{k:?}");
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
            assert_eq!(holding(vec![ability]), Ok(()), "{k:?}");
        }
        if expanded == 0 {
            untested.push(id);
        }
    }
    assert_eq!(untested, Vec::<&str>::new());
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
    use crate::replay::{ReplayError, ReplayLog, load_replay_log};
    let ability = activated("held", token("ward 2"));
    let usable = card("test.maker", "Artifact", json!([ability]));
    let (mut e, id) = create(std::slice::from_ref(&usable));
    for _ in 0..3 {
        step(&mut e, id);
    }
    let mut log = e.export_replay_log(id).expect("log");
    let pin = log.header.definition_hashes.get_mut("test.maker");
    // As the engine wrote it while the card was AUTO_PARSED.
    *pin.expect("pin") = usable.definition_hash.clone();
    let database = [usable];
    let load = |log: &ReplayLog| load_replay_log(&mut RulesEngine::new(), log, &database, None);
    let refused = load(&log).expect_err("refused");
    assert!(
        matches!(
            refused,
            ReplayError::Malformed(_) | ReplayError::Diverged { .. }
        ),
        "{refused}"
    );
    log.header.format.card_policy.on_unsupported = PolicyAction::Reject;
    log.header.format_hash = crate::replay::format_hash(&log.header.format).expect("hash");
    let refused = load(&log).expect_err("refused");
    assert!(matches!(refused, ReplayError::Api(_)), "{refused}");
}
