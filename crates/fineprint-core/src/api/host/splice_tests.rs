// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Splice (REQ-DSL-014, REQ-CAST-001, CR 702.47): which cards offer their text to a spell, what
//! the spell does then, and how the costs are paid. Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, CastState, PayState};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, Status};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

/// What becomes of `w` as P1 casts `id` with the additional costs `extra`. Each target slot takes
/// the next of `targets`.
fn cast(w: &World, id: ObjectId, extra: &[u32], targets: &[ObjectId]) -> World {
    let action = ChoiceResponse::InitiateCast {
        object: id,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let act = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.try_take_action(P1, &action, c).map(|_| ())
    };
    let mut session = ChoiceSession::start(w.clone(), act).unwrap();
    while let Some(q) = session.pending().cloned() {
        let answer = match &q.payload {
            ChoicePayload::PayManaAndCosts { .. } => ChoiceResponse::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
            ChoicePayload::ChooseCostsAndX { .. } => ChoiceResponse::ConfigureCosts {
                alternative: None,
                additional: extra.to_vec(),
                x: None,
                symbol_options: vec![],
                harmonize: None,
            },
            ChoicePayload::ChooseTargets { slots, .. } => {
                assert_eq!(slots.len(), targets.len());
                let targets = targets.iter().map(|&t| vec![ChoiceTarget::Object(t)]);
                ChoiceResponse::SelectTargets {
                    targets: targets.collect(),
                }
            }
            _ => q.default_on_timeout,
        };
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    let mut w = state.clone();
    live(&mut w);
    w
}

fn resolve(w: &mut World) {
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

/// A spell ability that deals `n` damage to target creature.
fn burn(n: i64) -> Value {
    json!({"kind":"SPELL","abilityId":"test.burn",
        "targets":[{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
            "recipients":{"ref":"TARGET","slot":0},"amount":{"LITERAL":n}}]})
}

fn gain(n: i64) -> Value {
    json!({"kind":"SPELL","abilityId":"test.gain",
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]})
}

/// Splice onto Lesson, for `cost`.
fn splice(cost: Value) -> Value {
    splice_onto(
        json!({"pred":"HAS_SUBTYPE","value":{"name":"Lesson"}}),
        cost,
    )
}

fn splice_onto(quality: Value, cost: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"test.splice","keyword":"SPLICE",
        "params":{"quality":quality,"cost":cost}})
}

fn one() -> Value {
    json!({"cost":"PAY_MANA","mana":"{1}"})
}

/// An instant in P1's hand, a Lesson if `chant`.
fn spell(w: &mut World, name: &str, chant: bool, abilities: Value) -> ObjectId {
    let id = put(w, P1, ZoneKind::Hand, "Instant");
    let f = face(w, id);
    f.name = name.into();
    f.subtypes = if chant { vec!["Lesson".into()] } else { vec![] };
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    set(w, id, abilities);
    id
}

fn add_mana(w: &mut World, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1)
            .add(ManaUnit::new(ManaType::Colorless, source));
    }
}

fn offered(w: &World, id: ObjectId) -> Vec<String> {
    let req = CastRequest {
        caster: P1,
        object: id,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    w.cost_spec(&req, &[]).additional_costs
}

/// REQ-DSL-014. CR 702.47a. Each other card in hand offers its text to the spells it names, if that
/// text has legal targets. A permanent spell follows no such text.
#[test]
fn req_dsl_014_splice_is_offered_to_the_spells_it_names() {
    let (mut w, _) = main_phase();
    let chant = spell(&mut w, "Low Chant", true, json!([gain(1)]));
    let other = spell(&mut w, "Plain Word", false, json!([gain(1)]));
    let bolt = json!([burn(2), splice(one())]);
    let held = spell(&mut w, "Ember Chant", true, bolt);
    let again = spell(&mut w, "Still Chant", true, json!([gain(4), splice(one())]));
    let (ember, still) = ("Splice Ember Chant ({1})", "Splice Still Chant ({1})");
    assert_eq!(offered(&w, chant), [ember, still]);
    assert_eq!(offered(&w, held), [still]);
    assert_eq!(offered(&w, again), [ember]);
    assert!(offered(&w, other).is_empty());
    for id in w.permanents.ids() {
        face(&mut w, id).card_types = vec!["Artifact".into()];
    }
    live(&mut w);
    assert!(offered(&w, again).is_empty());

    let free = json!({"pred":"MANA_VALUE","cmp":"EQ","value":{"LITERAL":0}});
    set(&mut w, again, json!([gain(4), splice_onto(free, one())]));
    assert_eq!(offered(&w, other), [still]);
    face(&mut w, other).card_types = vec!["Artifact".into()];
    live(&mut w);
    assert!(offered(&w, other).is_empty());
}

/// REQ-DSL-014, REQ-CAST-001. CR 702.47a. The spell does what it says, and then what the
/// spliced cards say, to targets of its own. The cards are revealed and stay in hand.
#[test]
fn req_dsl_014_splice_adds_text_and_targets() {
    let (mut w, _) = main_phase();
    let foes = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    for id in foes {
        face(&mut w, id).toughness = Some(ValueExpressionAST::Literal(9));
    }
    let chant = spell(&mut w, "Low Chant", true, json!([burn(1)]));
    let bolt = json!([burn(3), splice(one())]);
    let held = spell(&mut w, "Ember Chant", true, bolt);
    let still = spell(&mut w, "Still Chant", true, json!([gain(4), splice(one())]));
    add_mana(&mut w, 2);
    let damage = |w: &World| foes.map(|id| w.events.markers().damage(id));
    let before = life(&w, P1);

    let mut alone = cast(&w, chant, &[], &foes[..1]);
    resolve(&mut alone);
    assert_eq!(damage(&alone), [1, 0]);
    assert_eq!(alone.mana_pool_mut(P1).len(), 2);

    let mut both = cast(&w, chant, &[0, 1], &foes);
    assert!(both.play.spliced.is_empty());
    assert_eq!(both.mana_pool_mut(P1).len(), 0);
    resolve(&mut both);
    assert_eq!(damage(&both), [1, 3]);
    assert_eq!(life(&both, P1), before + 4);
    for id in [held, still] {
        assert_eq!(both.zones.object(id).unwrap().zone, ZoneId::Hand(P1));
        assert!(!w.play.knowledge.can_identify(&w.zones, P2, id).unwrap());
        assert!(
            both.play
                .knowledge
                .can_identify(&both.zones, P2, id)
                .unwrap()
        );
    }
}

/// REQ-CAST-001. CR 601.2b, 601.2h. A spliced card that the payment takes out of the hand still
/// gives its text.
#[test]
fn req_cast_001_splice_cost_can_take_the_card_itself() {
    let (mut w, _) = main_phase();
    let chant = spell(&mut w, "Low Chant", true, json!([gain(1)]));
    let discard = json!({"cost":"DISCARD","count":{"LITERAL":1},
        "selector":{"zones":["HAND"],"pred":"HAS_SUBTYPE","value":{"name":"Lesson"}}});
    let held = spell(
        &mut w,
        "Still Chant",
        true,
        json!([gain(4), splice(discard)]),
    );
    let before = life(&w, P1);
    let mut w = cast(&w, chant, &[0], &[]);
    assert!(w.zones.object(held).is_none());
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 5);
}

/// REQ-DSL-014. CR 702.47a. The spell gets the other abilities of the card too, and stays what it is.
#[test]
fn req_dsl_014_splice_gives_keyword_abilities() {
    let (mut w, _) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let chant = spell(&mut w, "Low Chant", true, json!([burn(1)]));
    let held = spell(
        &mut w,
        "Leech",
        false,
        json!([{"kind":"KEYWORD","abilityId":"test.link","keyword":"LIFELINK"}, splice(one())]),
    );
    face(&mut w, held).card_types = vec!["Creature".into()];
    live(&mut w);
    add_mana(&mut w, 1);
    let before = life(&w, P1);
    let mut w = cast(&w, chant, &[0], &[foe]);
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 1);
}
