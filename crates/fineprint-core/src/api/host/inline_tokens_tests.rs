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
