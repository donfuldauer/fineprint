// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inline tokens with ability phrases that name no keyword. Synthetic definitions only.
use super::host_tests::{faults, with_choices, world};
use super::inline_tokens::check_inline_tokens;
use super::*;
use crate::api::test_support::{P1, config, defs};
use crate::api::{IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R};
use crate::format::{DeckEntry, DeckSubmission, PolicyAction, TimeoutPolicy};
use crate::support::{CardOverride, Change};
use crate::view::Viewer;
use fineprint_dsl::card::{AbilityAST, FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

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

/// Plays a match with `cards` for up to `decisions` decisions, taking every offered action, and calls
/// `seen` before each. Returns the error that ended it, if one did.
fn play(
    cards: &[CardDefinitionDSL],
    decisions: usize,
    mut seen: impl FnMut(&mut RulesEngine, MatchSessionId),
) -> Option<String> {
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
    for _ in 0..decisions {
        seen(&mut e, id);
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
        if let Err(e) = e.submit_action(id, q.chooser, action) {
            return Some(e.to_string());
        }
    }
    None
}

/// REQ-API-002, REQ-DSL-010: a match with an unsupported card goes on, for each kind of ability
/// that resolves. The token is not created.
#[test]
fn req_api_002_playing_an_unsupported_token_maker_goes_on() {
    for (kind, ability) in holders(&token("")).into_iter().take(3) {
        let d = card("test.maker", kind, json!([ability]));
        let mut resolved = false;
        let ended = play(&[d], 60, |e, id| {
            let state = e.get_omniscient_state(id).expect("state");
            let board = &state.zones;
            let used = board.graveyards.values().any(|g| !g.is_empty());
            resolved |= used || !board.battlefield.is_empty();
        });
        assert_eq!(ended, None, "{ability}");
        assert!(resolved, "{ability}");
    }
}

/// REQ-API-002, REQ-API-005: a static or resolved ADD_KEYWORD whose name no keyword can have is no
/// panic in play, in views, in a saved state or for a copy of the permanent.
#[test]
fn req_api_002_malformed_granted_keyword_does_not_panic() {
    for name in MALFORMED {
        let grant = json!({"op":"ADD_KEYWORD","keyword":name});
        let maker = json!([grants("held", grant.clone())]);
        let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"zones":["BATTLEFIELD"]}});
        let resolved = json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"]},
                "modification":grant}]});
        let user = json!([{"kind":"SPELL","abilityId":"use","effect":[copy, resolved]}]);
        let cards = [
            card("test.maker", "Artifact", maker),
            card("test.user", "Sorcery", user),
        ];
        let mut most = 0;
        let ended = play(&cards, 30, |e, id| {
            e.get_player_view(id, Viewer::Player(P1)).expect("view");
            let state = e.get_omniscient_state(id).expect("state");
            most = most.max(state.zones.battlefield.len());
            // Saving may report an error, but must not panic.
            if let Ok(saved) = e.serialize_state(id) {
                e.deserialize_state(&saved).expect("restored");
            }
        });
        // An effect without a name is left out; the copy is made all the same.
        assert_eq!(ended, None);
        assert!(most > 1, "{name}: a copy was made");
    }
}
