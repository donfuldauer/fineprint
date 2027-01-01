// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Prismatic: mana of any color casts the spell (REQ-FMT-004, REQ-CAST-001). Synthetic cards only
//! (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

/// Whether a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn refused(card_type: &str, abilities: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let Ok(mut def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    live(w);
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    live(&mut w);
    (w, source)
}

/// A new card without abilities: a 2/2 creature, or a card of another type without a size.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, card_type: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec![card_type.into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    f.mana_cost = None;
    let size = (card_type == "Creature").then_some(ValueExpressionAST::Literal(2));
    (f.power, f.toughness) = (size.clone(), size);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    live(w);
    id
}

/// What `f` makes of `w`. Each question gets the answer of `answer`, or its default.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut session = ChoiceSession::start(w.clone(), f).unwrap();
    while let Some(q) = session.pending().cloned() {
        let response = answer(&q).unwrap_or(q.default_on_timeout);
        session.submit(q.request_id, response).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    state.clone()
}

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

fn cast_of(object: ObjectId, face_index: u32, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index,
        cast_mode: mode.into(),
    }
}

/// As [`act`], with the answers of `answer`.
fn act_with(
    w: &World,
    action: ChoiceResponse,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        answer,
    );
    live(&mut w);
    w
}

fn prismatic() -> Value {
    json!([{"kind":"KEYWORD","abilityId":"test.any","keyword":"PRISMATIC"}])
}

fn open(w: &World, id: ObjectId) -> bool {
    w.priority_actions(P1).contains(&cast_of(id, 0, "NORMAL"))
}

fn digital(w: &mut World, source: ObjectId, params: Value) {
    let step = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params});
    let ctx = super::environment::context(P1, source);
    let step = serde_json::from_value(step).unwrap();
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &step)
        .unwrap();
    live(w);
}

/// REQ-FMT-004, REQ-CAST-001. CR 609.4b. The wrong colors pay for the spell, from the hand and from
/// another zone, and so does colorless mana. Colored mana doesn't pay for {C}.
#[test]
fn req_fmt_004_prismatic_spell_for_the_wrong_colors() {
    assert!(!refused("Creature", prismatic()));
    let mut more = prismatic();
    more[0]["params"] = json!({"n":{"LITERAL":1}});
    assert!(refused("Creature", more));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{C}");
    set(&mut w, card, prismatic());
    add_mana(&mut w, ManaType::Red, 3);
    assert!(!open(&w, card), "it isn't mana of any type");
    w.mana_pool_mut(P1).empty();
    cost(&mut w, card, "{1}{G}{W}");
    add_mana(&mut w, ManaType::Colorless, 3);
    assert!(open(&w, card));
    w.mana_pool_mut(P1).empty();
    assert!(!open(&w, card));
    add_mana(&mut w, ManaType::Red, 3);
    assert!(open(&w, card));
    let after = act_with(&w, cast_of(card, 0, "NORMAL"), pay);
    assert_eq!(after.play.stack.len(), 1);
    assert!(after.mana_pool(P1).is_empty());

    // From exile, with a permission that says nothing about mana.
    let away = put(&mut w, P1, ZoneKind::Exile, "Creature");
    cost(&mut w, away, "{G}");
    set(&mut w, away, prismatic());
    assert!(!open(&w, away));
    let allow = json!({"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],
        "pred":"IS_CREATURE"},"who":{"ref":"CONTROLLER"},"duration":{"kind":"UNTIL_END_OF_TURN"}});
    let ctx = super::environment::context(P1, card);
    let allow = serde_json::from_value(allow).unwrap();
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &allow)
        .unwrap();
    live(&mut w);
    assert!(open(&w, away));
}

/// REQ-FMT-004, REQ-CAST-001. Another card, and an ability of a card that has it, still need the
/// printed colors, also while a spell or permanent has it.
#[test]
fn req_fmt_004_prismatic_is_about_its_own_spell() {
    let (mut w, source) = main_phase();
    let mut with = prismatic();
    with.as_array_mut()
        .unwrap()
        .push(json!({"kind":"ACTIVATED","abilityId":"test.act",
        "cost":[{"cost":"PAY_MANA","mana":"{G}"}],
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}));
    set(&mut w, source, with);
    let plain = put(&mut w, P1, ZoneKind::Hand, "Instant");
    cost(&mut w, plain, "{G}");
    let card = put(&mut w, P1, ZoneKind::Hand, "Instant");
    cost(&mut w, card, "{G}");
    set(&mut w, card, prismatic());
    add_mana(&mut w, ManaType::Red, 2);
    let activation = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.act".into(),
    };
    let only_it = |w: &World| !open(w, plain) && !w.priority_actions(P1).contains(&activation);
    assert!(open(&w, card) && only_it(&w));
    let after = act_with(&w, cast_of(card, 0, "NORMAL"), pay);
    assert_eq!(after.play.stack.len(), 1);
    assert!(only_it(&after));
    add_mana(&mut w, ManaType::Green, 1);
    assert!(open(&w, plain) && w.priority_actions(P1).contains(&activation));
}

/// REQ-FMT-004. A duplicate that perpetually gains it has it in every zone; the card that it is a
/// duplicate of doesn't.
#[test]
fn req_fmt_004_prismatic_gained_perpetually() {
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    let theirs = put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    cost(&mut w, theirs, "{U}{U}");
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, held, "{W}");
    add_mana(&mut w, ManaType::Red, 2);
    let before = w.zones.contents(ZoneId::Hand(P1)).to_vec();
    digital(
        &mut w,
        source,
        json!({"kind":"DUPLICATE","zone":"HAND","objects":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"},
            "thenEdit":{"power":0,"toughness":0,"keywords":["PRISMATIC"]}}),
    );
    let new: Vec<ObjectId> = (w.zones.contents(ZoneId::Hand(P1)).iter())
        .filter(|id| !before.contains(id))
        .copied()
        .collect();
    assert_eq!(new.len(), 1);
    assert!(open(&w, new[0]) && !open(&w, held));
    assert!(!face(&mut w, theirs).abilities.iter().any(|a| matches!(a,
        fineprint_dsl::ability::AbilityAST::Keyword(k) if k.keyword == "PRISMATIC")));
    digital(
        &mut w,
        source,
        json!({"kind":"PERPETUAL","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},"power":0,
            "toughness":0,"keywords":["PRISMATIC"]}),
    );
    assert!(open(&w, held));
    let after = act_with(&w, cast_of(new[0], 0, "NORMAL"), pay);
    assert!(after.mana_pool(P1).is_empty());
}

/// REQ-FMT-004. Each player conjures duplicates of random cards of the player to their right, and
/// only the duplicates gain the keyword.
#[test]
fn req_fmt_004_random_duplicates_for_each_player() {
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    for (owner, mana, n) in [(P1, "{W}", 1), (P2, "{U}", 3)] {
        for _ in 0..n {
            let card = put(&mut w, owner, ZoneKind::Library, "Artifact");
            cost(&mut w, card, mana);
        }
    }
    let hands = |w: &World| [P1, P2].map(|p| w.zones.contents(ZoneId::Hand(p)).to_vec());
    let before = hands(&w);
    digital(
        &mut w,
        source,
        json!({"kind":"DUPLICATE","zone":"HAND","player":{"players":"ALL_PLAYERS"},
            "objects":{"zones":["LIBRARY"],"op":"AND","conditions":[
                {"pred":"OWNED_BY","player":{"players":"PLAYER_ON_RIGHT"}},
                {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]},
            "randomPerPlayer":{"LITERAL":2},
            "thenEdit":{"power":0,"toughness":0,"keywords":["PRISMATIC"]}}),
    );
    let after = hands(&w);
    for (i, mana, n) in [(0, "{U}", 2), (1, "{W}", 1)] {
        let new: Vec<ObjectId> = (after[i].iter())
            .filter(|id| !before[i].contains(id))
            .copied()
            .collect();
        assert_eq!(new.len(), n);
        for id in new {
            let it = face(&mut w, id);
            assert_eq!(it.mana_cost, Some(ManaCostDSL::parse(mana).unwrap()));
            assert_eq!(it.abilities.len(), 1);
        }
    }
}
