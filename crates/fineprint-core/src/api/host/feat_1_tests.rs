// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies with exceptions, cast keywords that a rule gives to spells, reflexive triggers that know
//! what was moved and mana that copies a spell (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::{ActivateState, CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::{ChoiceSession, Status};
use crate::interp::InterpEnv;
use crate::permanent::AttachTarget;
use crate::triggers::EventField;
use fineprint_dsl::card::{CardFaceDSL, ColorBitmask};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

/// A new 2/2 creature card of `owner` in `zone`, with the abilities `abilities`.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, abilities: Value) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.faces[0].abilities = serde_json::from_value(abilities).unwrap();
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
    id
}

/// A world in the first main phase of P1's turn.
fn main_phase() -> World {
    let (mut w, _) = world(3, 0);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w
}

fn refresh(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
}

/// `w` after `f`, with the default answer to every question.
fn by_default(
    w: World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
) -> World {
    let mut session = ChoiceSession::start(w, f).unwrap();
    while let Some(request) = session.pending().cloned() {
        session.submit_default(request.request_id).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("finished");
    };
    state.clone()
}

fn fault(ability: Value) -> Option<String> {
    let mut def = defs().remove(0);
    def.faces[0].abilities = vec![serde_json::from_value(ability).unwrap()];
    check_inline_tokens(&def).err()
}

fn spell(effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[effect]})
}

fn becomes(more: Value) -> Value {
    let mut params = json!({"objects":{"ref":"SELF"},"of":{"ref":"BOUND","var":"$it"},
        "duration":{"kind":"UNTIL_END_OF_TURN"}});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    json!({"op":"NATIVE_EFFECT","id":"native.permanent.become_copy","version":1,"params":params})
}

/// REQ-DSL-015. CR 707.9a, 707.9b. A permanent becomes a copy with exceptions, and keeps the
/// ability that makes it one.
#[test]
fn req_dsl_015_become_a_copy_with_exceptions() {
    let mut w = main_phase();
    let step = becomes(
        json!({"keepThisAbility":true,"except":{"removeSupertypes":["Legendary"],
        "addCardTypes":["Artifact"],"addColors":["black"]}}),
    );
    let own = spell(step.clone());
    assert_eq!(fault(own.clone()), None);
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([own]));
    let other = put(&mut w, P2, ZoneKind::Battlefield, json!([]));
    let face = face_mut(&mut w, other);
    face.name = "test.other".into();
    face.supertypes = vec!["Legendary".into()];
    refresh(&mut w);
    for _ in 0..2 {
        // The second time the source is a copy already, and still has the ability.
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$it".into(), vec![crate::interp::Referent::Object(other)]);
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step.clone()))
            .unwrap();
        let c = w.object(source).unwrap().characteristics;
        assert!(c.names.contains("test.other"));
        assert!(c.supertypes.is_empty());
        assert!(c.card_types.contains("Artifact") && c.card_types.contains("Creature"));
        assert_eq!(
            c.colors.bits(),
            ColorBitmask::GREEN.bits() | ColorBitmask::BLACK.bits()
        );
        assert_eq!(c.abilities.len(), 1);
    }
    let original = w.object(other).unwrap().characteristics;
    assert!(original.supertypes.contains("Legendary") && original.abilities.is_empty());
}

/// REQ-ING-008. Exceptions of another kind of copy, and unknown ones, are refused.
#[test]
fn req_ing_008_exceptions_that_a_copy_cannot_have() {
    for (more, good) in [
        (json!({}), true),
        (json!({"except":{"addSubtypes":["Elf"]}}), true),
        (json!({"except":{"tapped":true}}), false),
        (json!({"except":{"attachedTo":{"ref":"SELF"}}}), false),
        (json!({"except":{"addColors":["purple"]}}), false),
        (json!({"except":{"addColors":[]}}), false),
        (json!({"except":{}}), false),
        (json!({"keepThisAbility":false}), false),
        (json!({"unknown":true}), false),
    ] {
        assert_eq!(
            fault(spell(becomes(more.clone()))).is_none(),
            good,
            "{more}"
        );
    }
    for (except, good) in [
        (json!({"removeSupertypes":["Legendary"]}), true),
        (json!({"addColors":["red"]}), true),
        (json!({"noManaCost":true}), false),
        (json!({"counters":{"+1/+1":1}}), false),
    ] {
        let copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"},"except":except});
        assert_eq!(fault(spell(copy)).is_none(), good, "{except}");
    }
}

/// REQ-DSL-015. CR 707.9b, 707.9d. A token copy has a color in addition to its others.
#[test]
fn req_dsl_015_copy_token_with_an_additional_color() {
    let mut w = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    refresh(&mut w);
    let before = w.zones.contents(ZoneId::Battlefield);
    run(
        &mut w,
        source,
        json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},
            "except":{"addColors":["black"],"addSubtypes":["Zombie"]}}),
    );
    let made: Vec<_> = w
        .zones
        .contents(ZoneId::Battlefield)
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect();
    let [token] = made.as_slice() else {
        panic!("one token");
    };
    let c = w.object(*token).unwrap().characteristics;
    assert_eq!(
        c.colors.bits(),
        ColorBitmask::GREEN.bits() | ColorBitmask::BLACK.bits()
    );
    assert!(c.subtypes.contains("Zombie"));
}

/// REQ-EVENT-002. CR 603.12, 608.2h. A reflexive trigger targets one of the cards that its action
/// moved, and knows how many there were.
#[test]
fn req_event_002_reflexive_trigger_knows_the_group_moved() {
    let mut w = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    for _ in 0..2 {
        put(&mut w, P2, ZoneKind::Graveyard, json!([]));
    }
    // Not one of the cards exiled this way.
    let older = put(&mut w, P1, ZoneKind::Exile, json!([]));
    refresh(&mut w);
    let group = json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"BOUND","var":"$moved"});
    run(
        &mut w,
        source,
        json!({"op":"FOLLOW_MOVE","bind":"$moved","body":[
            {"op":"MOVE","toZone":"EXILE","objects":{"zones":["GRAVEYARD"],"pred":"OWNED_BY",
                "player":{"ref":"EACH_OPPONENT"}}},
            {"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":group},
                "rhs":{"LITERAL":0}},
             "then":[{"op":"REFLEXIVE_TRIGGER",
                "ifActionTaken":[{"op":"REMEMBER","key":"clause.happened","into":"MEMORY",
                    "value":{"LITERAL":1}}],
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["EXILE"],"op":"AND",
                    "conditions":[{"pred":"IS_CREATURE"},
                        {"pred":"SAME_AS","ref":"BOUND","var":"$moved"}]}}],
                "effect":[
                    {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                        "amount":{"MEMORY":"resolution.movedCount"}},
                    {"op":"CREATE_COPY_TOKEN","of":{"ref":"TARGET","slot":0}}]}]}]}),
    );
    assert_eq!(w.play.waiting.len(), 1);
    let Some(EventField::Objects(moved)) = w.play.waiting[0].0.bindings.get("$moved") else {
        panic!("the whole group");
    };
    assert_eq!(moved.len(), 2);
    assert!(!moved.contains(&older));
    let before = w.zones.contents(ZoneId::Battlefield).len();
    let w = by_default(w, |w, c| {
        assert_eq!(w.place_triggers(&[P1, P2], c)?.stacked.len(), 1);
        w.resolve_host_top(c).map(|_| ())
    });
    assert_eq!(w.game.player(P1).unwrap().life(), 22);
    assert_eq!(w.zones.contents(ZoneId::Battlefield).len(), before + 1);
}

fn request(object: ObjectId) -> CastRequest {
    CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    }
}

/// REQ-CAST-003. CR 707.9, 707.10f. The copy of a permanent spell isn't legendary, and neither is
/// the token that it becomes.
#[test]
fn req_cast_003_copied_spell_with_exceptions() {
    let mut w = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    let held = put(&mut w, P1, ZoneKind::Hand, json!([]));
    face_mut(&mut w, held).supertypes = vec!["Legendary".into()];
    refresh(&mut w);
    let req = request(held);
    let original = w.put_on_stack(&req);
    w.finish_entry(&req, original, &Proposal::default())
        .unwrap();
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings.insert(
        "$it".into(),
        vec![crate::interp::Referent::Object(original)],
    );
    w.instruction(
        &mut ChoiceContext::auto_default(),
        &ctx,
        &op(
            json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"BOUND","var":"$it"},
            "except":{"removeSupertypes":["Legendary"]}}),
        ),
    )
    .unwrap();
    let copy = w.play.stack.last().unwrap().id;
    assert_ne!(copy, original);
    let legendary = |w: &World, id| {
        let c = w.object(id).unwrap().characteristics;
        c.supertypes.contains("Legendary")
    };
    assert!(legendary(&w, original) && !legendary(&w, copy));
    let card = w.zones.object(copy).unwrap().card;
    let w = by_default(w, |w, c| w.resolve_host_top(c).map(|_| ()));
    let token = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(token).unwrap().zone, ZoneId::Battlefield);
    assert!(!legendary(&w, token));
}

/// REQ-DSL-015. CR 303.4, 707.2. A copy of an Aura enters attached to the creature named, and
/// without one there is no copy.
#[test]
fn req_dsl_015_copy_token_enters_attached() {
    let mut w = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    let other = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    let aura = put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([{"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
            "params":{"what":"CREATURE"}}]),
    );
    let face = face_mut(&mut w, aura);
    face.card_types = vec!["Enchantment".into()];
    face.subtypes = vec!["Aura".into()];
    (face.power, face.toughness) = (None, None);
    w.permanents
        .attach(aura, AttachTarget::Permanent(host))
        .unwrap();
    refresh(&mut w);
    let make = |w: &World, bound: Vec<crate::interp::Referent>| {
        let mut w = w.clone();
        let mut ctx = super::environment::context(P1, aura);
        ctx.bindings.insert("$it".into(), bound);
        let before = w.zones.contents(ZoneId::Battlefield);
        w.instruction(
            &mut ChoiceContext::auto_default(),
            &ctx,
            &op(json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},
                "except":{"attachedTo":{"ref":"BOUND","var":"$it"}}})),
        )
        .unwrap();
        w.zones
            .contents(ZoneId::Battlefield)
            .into_iter()
            .filter(|id| !before.contains(id))
            .map(|id| w.permanents.attached_to(id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        make(&w, vec![crate::interp::Referent::Object(other)]),
        [Some(AttachTarget::Permanent(other))]
    );
    assert!(make(&w, vec![]).is_empty());
}

fn grant(more: Value) -> Value {
    let mut rule = json!({"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER",
        "players":{"ref":"CONTROLLER"},"spells":{"zones":["STACK"],"pred":"IS_CREATURE"}});
    for (key, value) in more.as_object().unwrap() {
        rule[key] = value.clone();
    }
    json!({"kind":"STATIC","abilityId":"test.grant","effects":[rule]})
}

/// Casts `held` with the additional costs `paid` and returns the number of triggers that wait.
fn cast_with(w: &mut World, held: ObjectId, paid: &[u32]) -> usize {
    let req = request(held);
    let mut proposal = Proposal::default();
    proposal.costs.additional = paid.to_vec();
    let history = w.base_history(&req, held, &proposal);
    let id = w.put_on_stack(&req);
    w.finish_entry(&req, id, &proposal).unwrap();
    w.record_cast(P1, id, history);
    let before = w.play.waiting.len();
    w.queue_cast_triggers(P1, id);
    w.play.waiting.len() - before
}

/// REQ-DSL-014. CR 702.56a, 702.78a, 702.153a. A keyword with an additional cost that a rule gives
/// to spells triggers only if its cost was paid.
#[test]
fn req_dsl_014_granted_keywords_with_a_cost() {
    for (more, name) in [
        (json!({"keyword":"CASUALTY","params":{"n":2}}), "CASUALTY"),
        (json!({"keyword":"CONSPIRE"}), "CONSPIRE"),
        (
            json!({"keyword":"REPLICATE","params":{"cost":{"cost":"PAY_MANA","mana":"{2}"}}}),
            "REPLICATE",
        ),
        (
            json!({"keyword":"REPLICATE","params":{"costIsManaCost":true}}),
            "REPLICATE",
        ),
    ] {
        let ability = grant(more.clone());
        assert_eq!(fault(ability.clone()), None, "{more}");
        let mut w = main_phase();
        put(&mut w, P1, ZoneKind::Battlefield, json!([ability]));
        let held = put(&mut w, P1, ZoneKind::Hand, json!([]));
        refresh(&mut w);
        let spec = w.cost_spec(&request(held), &[]);
        assert_eq!(spec.additional_costs, [name], "{more}");
        assert_eq!(cast_with(&mut w.clone(), held, &[]), 0, "{more}");
        assert_eq!(cast_with(&mut w.clone(), held, &[0]), 1, "{more}");
        // Another kind of spell doesn't have the keyword.
        face_mut(&mut w, held).card_types = vec!["Artifact".into()];
        refresh(&mut w);
        assert!(w.cost_spec(&request(held), &[]).additional_costs.is_empty());
    }
}

/// REQ-DSL-014. CR 702.153a, 702.144a. "The first ... each turn" and "from anywhere other than your
/// hand".
#[test]
fn req_dsl_014_granted_keywords_by_order_and_origin() {
    let mut w = main_phase();
    put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([grant(
            json!({"keyword":"CASUALTY","params":{"n":1},"castOrdinal":1})
        )]),
    );
    let held = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Hand, json!([])));
    refresh(&mut w);
    assert_eq!(cast_with(&mut w, held[0], &[0]), 1);
    assert!(
        w.cost_spec(&request(held[1]), &[])
            .additional_costs
            .is_empty()
    );

    let mut w = main_phase();
    put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([grant(
            json!({"keyword":"DEMONSTRATE","castOrigin":"NOT_HAND","castOrdinal":1})
        )]),
    );
    let hand = put(&mut w, P1, ZoneKind::Hand, json!([]));
    let graves = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Graveyard, json!([])));
    refresh(&mut w);
    assert_eq!(cast_with(&mut w, hand, &[]), 0);
    assert_eq!(cast_with(&mut w, graves[0], &[]), 1);
    assert_eq!(cast_with(&mut w, graves[1], &[]), 0);
}

/// REQ-DSL-014, REQ-CAST-003. CR 702.144a. The controller and the opponent they choose copy the
/// spell.
#[test]
fn req_dsl_014_granted_demonstrate_copies_for_both() {
    let mut w = main_phase();
    put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([grant(json!({"keyword":"DEMONSTRATE"}))]),
    );
    let held = put(&mut w, P1, ZoneKind::Hand, json!([]));
    refresh(&mut w);
    assert_eq!(cast_with(&mut w, held, &[]), 1);
    let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.place_triggers(&[P1, P2], c)?;
        w.resolve_host_top(c)
    })
    .unwrap();
    while let Some(request) = session.pending().cloned() {
        let answer = match &request.default_on_timeout {
            ChoiceResponse::No | ChoiceResponse::Yes => ChoiceResponse::Yes,
            other => other.clone(),
        };
        session.submit(request.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("resolved");
    };
    let players: Vec<_> = state.play.stack.iter().map(|e| e.controller).collect();
    assert_eq!(players, [P1, P1, P2]);
}

/// REQ-ING-008. A grant without what its keyword needs is refused.
#[test]
fn req_ing_008_granted_keywords_that_cannot_work() {
    for more in [
        json!({"keyword":"CASUALTY"}),
        json!({"keyword":"CASUALTY","params":{"n":0}}),
        json!({"keyword":"CASUALTY","params":{"n":1},"count":2}),
        json!({"keyword":"CONSPIRE","params":{"costIsManaCost":true}}),
        json!({"keyword":"REPLICATE"}),
        json!({"keyword":"STORM","params":{"n":1}}),
        json!({"keyword":"FLYING"}),
        json!({"keyword":"DEMONSTRATE","castOrigin":"LIBRARY"}),
        json!({"keyword":"DEMONSTRATE","castOrdinal":3}),
        json!({"keyword":"DEMONSTRATE","unknown":true}),
    ] {
        assert!(fault(grant(more.clone())).is_some(), "{more}");
    }
    for keyword in ["STORM", "CASCADE", "GRAVESTORM", "DEMONSTRATE"] {
        assert_eq!(fault(grant(json!({"keyword":keyword}))), None, "{keyword}");
    }
}

/// REQ-CAST-003. CR 106.6, 707.10. Mana spent on a green instant or sorcery spell copies it, and
/// that spent on another spell doesn't.
#[test]
fn req_cast_003_mana_that_copies_the_spell_it_is_spent_on() {
    let benefit =
        |color: &str| format!("trigger:copy:1:spell:color:{color}+spell:instant-or-sorcery");
    for (color, copies) in [("green", 1), ("red", 0)] {
        let mut w = main_phase();
        let source = put(
            &mut w,
            P1,
            ZoneKind::Battlefield,
            json!([{"kind":"ACTIVATED","abilityId":"test.mana","isManaAbility":true,
                "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                    "params":{"mana":"{G}","spellBenefit":benefit(color)}}]}]),
        );
        let held = put(&mut w, P1, ZoneKind::Hand, json!([]));
        let face = face_mut(&mut w, held);
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{G}").ok();
        (face.power, face.toughness) = (None, None);
        refresh(&mut w);
        w.activate_mana_ability(P1, source, "test.mana").unwrap();
        let w = by_default(w, move |w, c| {
            let cast = ChoiceResponse::InitiateCast {
                object: held,
                face_index: 0,
                cast_mode: "NORMAL".into(),
            };
            w.take_action(P1, &cast, c)?;
            assert_eq!(w.play.waiting.len(), copies);
            w.place_triggers(&[P1, P2], c)?;
            if copies > 0 {
                w.resolve_top(c)?;
            }
            Ok(())
        });
        assert_eq!(w.play.stack.len(), 1 + copies);
    }
    let read = |text: &str| {
        let mut call = fineprint_dsl::effect::NativeEffectAST::new("native.mana.add", 1);
        call.params.insert("mana".into(), json!("{G}"));
        call.params.insert("spellBenefit".into(), json!(text));
        World::mana_benefit(&call).is_some()
    };
    assert!(read(&benefit("blue")));
    for bad in [
        "trigger:copy:2:spell",
        "trigger:copy:1:spell:color:purple",
        "trigger:copy:1:spell:instant+spell:instant",
        "trigger:copy:1:spell:instant+",
        "trigger:copy:1:ability",
    ] {
        assert!(!read(bad), "{bad}");
    }
}
