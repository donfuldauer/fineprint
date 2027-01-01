// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A card that an opponent plays under another player's control, spells cast face down that are
//! turned face up by damage and tapping, and offers with their conditions (REQ-DSL-010,
//! REQ-TURN-003, REQ-CAST-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceType, Status};
use crate::events::{GameEvent, Step};
use crate::interp::{EvalContext, InterpEnv};
use crate::mana::{ManaType, ManaUnit};
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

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

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

/// Pays with the mana of the pool, or first activates every mana ability that is offered.
fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    let ChoicePayload::PayManaAndCosts {
        mana_abilities,
        auto_pay,
        ..
    } = &q.payload
    else {
        return None;
    };
    if !auto_pay && mana_abilities.is_empty() {
        return Some(ChoiceResponse::CancelAndRollback);
    }
    let first = (!auto_pay).then(|| mana_abilities.clone());
    Some(ChoiceResponse::PayCosts {
        auto_pay: *auto_pay,
        methods: vec![],
        mana_abilities: first.unwrap_or_default(),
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

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn bound(name: &str) -> Value {
    json!({"ref":"BOUND","var":name})
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":n}})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn zone(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).unwrap();
    w.zones.object(id).unwrap().zone
}

fn tapped(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).unwrap().status().tapped
}

fn face_down(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).unwrap().status().face_down
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

/// The opponent plays the sorcery in their hand, if able.
fn forced(card_type: &str) -> Value {
    let cards = json!({"zones":["HAND"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}},
        {"pred":"HAS_CARD_TYPE","value":{"name":card_type}}]});
    native(
        "native.control.play_card",
        json!({"player":{"ref":"EACH_OPPONENT"},"objects":cards}),
    )
}

fn taps_for(mana: &str) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.mana","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[native("native.mana.add",
            json!({"amount":1,"mana":mana,"player":me()}))]}])
}

/// P2 has a sorcery for {B} in hand, and a permanent of `card_type` that taps for `mana`.
fn with_sorcery(card_type: &str, mana: &str) -> (World, ObjectId, CardId, ObjectId) {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P2, ZoneKind::Hand, "Sorcery");
    set(&mut w, held, spell(json!([gain(3)])));
    cost(&mut w, held, "{B}");
    let maker = put(&mut w, P2, ZoneKind::Battlefield, card_type);
    set(&mut w, maker, taps_for(mana));
    let card = w.zones.object(held).unwrap().card;
    (w, source, card, maker)
}

fn run_paid(w: &World, source: ObjectId, step: Value) -> World {
    answered(
        w,
        move |w, c| {
            let ctx = super::environment::context(P1, source);
            w.instruction(c, &ctx, &op(step.clone()))
        },
        pay,
    )
}

/// REQ-DSL-010. CR 608.2g. The card is cast with mana of its player's lands, and of nothing else.
#[test]
fn req_dsl_010_opponent_plays_a_card_with_lands_only() {
    assert!(!refused("Sorcery", spell(json!([forced("Sorcery")]))));
    let wrong = native("native.control.play_card", json!({"player":me()}));
    assert!(refused("Sorcery", spell(json!([wrong]))));
    let (w, source, card, land) = with_sorcery("Land", "{B}");
    let after = run_paid(&w, source, forced("Sorcery"));
    assert_eq!(zone(&after, card), ZoneId::Stack);
    assert!(tapped(&after, land));
    assert_eq!(after.play.stack.last().unwrap().controller, P2);
    let (w, source, card, rock) = with_sorcery("Artifact", "{B}");
    let mut after = run_paid(&w, source, forced("Sorcery"));
    assert_eq!(zone(&after, card), ZoneId::Hand(P2));
    assert!(!tapped(&after, rock));
    // The limit is gone afterwards.
    after.play.control.end_resolution();
    assert_eq!(after.mana_abilities(P2).len(), 1);
    // Mana that isn't spent on the card: the ability can't be activated.
    let (w, source, card, land) = with_sorcery("Land", "{B}{B}");
    let after = run_paid(&w, source, forced("Sorcery"));
    assert_eq!(zone(&after, card), ZoneId::Hand(P2));
    assert!(!tapped(&after, land));
}

/// REQ-DSL-010. CR 305.3. A land is played only during its player's own turn.
#[test]
fn req_dsl_010_opponent_plays_a_land_in_their_turn() {
    for turn in [P1, P2] {
        let (mut w, source) = main_phase();
        let held = put(&mut w, P2, ZoneKind::Hand, "Land");
        let card = w.zones.object(held).unwrap().card;
        w.game.set_active_player(Some(turn)).unwrap();
        live(&mut w);
        let after = run_paid(&w, source, forced("Land"));
        assert_eq!(zone(&after, card) == ZoneId::Battlefield, turn == P2);
    }
}

/// REQ-TURN-003. CR 724.5. The opponent is controlled until the spell has resolved, and again while
/// the card that they cast resolves; between the two they decide for themselves.
#[test]
fn req_turn_003_control_while_a_spell_resolves() {
    let (mut w, _) = main_phase();
    let held = put(&mut w, P2, ZoneKind::Hand, "Sorcery");
    let may = json!([{"op":"MAY","player":me(),"body":[gain(3)]}]);
    set(&mut w, held, spell(may));
    cost(&mut w, held, "{B}");
    let land = put(&mut w, P2, ZoneKind::Battlefield, "Land");
    set(&mut w, land, taps_for("{B}"));
    let word = put(&mut w, P1, ZoneKind::Hand, "Instant");
    set(&mut w, word, spell(json!([forced("Sorcery")])));
    let request = CastRequest {
        caster: P1,
        object: word,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let id = w.put_on_stack(&request);
    w.finish_entry(&request, id, &Proposal::default()).unwrap();
    w.scheduler = Some(TurnScheduler::new(P1));
    let before = life(&w, P2);
    let tap = Tap::default();
    let mut session = ChoiceSession::start(w, procedure(Arc::clone(&tap))).unwrap();
    let mut asked = Vec::new();
    for _ in 0..20 {
        let Some(q) = session.pending().cloned() else {
            break;
        };
        let who = decided(&tap, q.chooser);
        asked.push((q.choice_type, q.chooser, who.decider));
        let seen = read_tap(&tap).unwrap().play.control.viewing_players(P1);
        if q.chooser == P2 {
            assert_eq!(seen.contains(&P2), who.decider == P1);
        }
        let yes = q.choice_type == ChoiceType::ChooseOptionalTrigger;
        let answer = match q.choice_type {
            ChoiceType::PriorityAction => ChoiceResponse::PassPriority,
            _ if yes => ChoiceResponse::Yes,
            _ => pay(&q).unwrap_or(q.default_on_timeout),
        };
        session.submit(q.request_id, answer).unwrap();
        if yes {
            break;
        }
    }
    let of_p2: Vec<_> = asked
        .iter()
        .filter(|(_, chooser, _)| *chooser == P2)
        .collect();
    let kinds = |t: ChoiceType| of_p2.iter().filter(move |(kind, ..)| *kind == t);
    assert!(kinds(ChoiceType::PayManaAndCosts).all(|(.., by)| *by == P1));
    // The land is tapped first, then its mana is spent.
    assert_eq!(kinds(ChoiceType::PayManaAndCosts).count(), 2, "{asked:?}");
    assert!(kinds(ChoiceType::PriorityAction).all(|(.., by)| *by == P2));
    assert!(kinds(ChoiceType::PriorityAction).count() >= 2, "{asked:?}");
    assert_eq!(
        asked.last(),
        Some(&(ChoiceType::ChooseOptionalTrigger, P2, P1))
    );
    let now = read_tap(&tap).unwrap();
    assert_eq!(life(&now, P2), before + 3);
    assert_eq!(now.play.control.controller_of(P2), P2);
}

fn masking(unmasked: bool) -> Value {
    let cards = json!({"zones":["HAND"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"IS_CREATURE"}]});
    let mut params = json!({"objects":cards,"paidBy":"ACTIVATION"});
    if unmasked {
        params["unmasked"] = json!(true);
    }
    json!([{"kind":"ACTIVATED","abilityId":"test.mask","cost":[{"cost":"PAY_MANA","mana":"{X}"}],
        "timing":"SORCERY","effect":[native("native.spell.cast_face_down", params)]}])
}

/// P1's artifact with [`masking`], and a 5/4 creature card in hand with this mana cost.
fn with_mask(mana: &str) -> (World, ObjectId, ObjectId) {
    let (mut w, _) = main_phase();
    let mask = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, mask, masking(true));
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, held, mana);
    let f = face(&mut w, held);
    f.power = Some(ValueExpressionAST::Literal(5));
    f.toughness = Some(ValueExpressionAST::Literal(4));
    live(&mut w);
    (w, mask, held)
}

/// Activates the ability of `mask` with all mana of P1's pool for X and resolves it, choosing
/// `held`. Whether the card was offered.
fn use_mask(w: &World, mask: ObjectId, held: ObjectId) -> (World, bool) {
    let x = w.mana_pool(P1).len() as u64;
    let mut offered = false;
    let action = ChoiceResponse::Activate {
        object: mask,
        ability_id: "test.mask".into(),
    };
    let after = answered(
        w,
        move |w, c| {
            w.try_take_action(P1, &action, c)?;
            w.resolve_top(c)
        },
        |q| match &q.payload {
            ChoicePayload::ChooseCostsAndX { .. } => Some(ChoiceResponse::ConfigureCosts {
                x: Some(x),
                alternative: None,
                additional: vec![],
                symbol_options: vec![],
                harmonize: None,
            }),
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                assert!(q.hidden);
                offered = candidates.contains(&held);
                offered.then(|| ChoiceResponse::SubmitObjectSelection {
                    objects: vec![held],
                })
            }
            _ => pay(q),
        },
    );
    (after, offered)
}

/// REQ-CAST-001. CR 118.3a, 601.2b. Only a card whose mana cost the mana spent could pay.
#[test]
fn req_cast_001_mana_spent_could_pay_the_card() {
    assert!(!refused("Artifact", masking(true)));
    assert!(!refused("Artifact", masking(false)));
    let mut wrong = masking(true);
    wrong[0]["effect"][0]["params"]["unmasked"] = json!(false);
    assert!(refused("Artifact", wrong));
    for (price, black, green, good) in [
        ("{1}{B}", 1, 1, true),
        ("{1}{B}", 3, 0, true),
        ("{1}{B}", 0, 2, false),
        ("{1}{B}", 1, 0, false),
        ("{B/G}{B/G}", 1, 1, true),
        ("{2/W}", 0, 2, true),
        ("{2/W}", 0, 1, false),
        ("{X}{G}", 0, 1, true),
        ("{R/P}", 1, 1, false),
        ("{C}", 1, 1, false),
        ("{S}", 1, 1, false),
    ] {
        let (mut w, mask, held) = with_mask(price);
        add_mana(&mut w, ManaType::Black, black);
        add_mana(&mut w, ManaType::Green, green);
        let card = w.zones.object(held).unwrap().card;
        let (after, offered) = use_mask(&w, mask, held);
        assert_eq!(offered, good, "{price} {black} {green}");
        assert_eq!(zone(&after, card) == ZoneId::Stack, good, "{price}");
    }
}

/// The masked creature of P1 on the battlefield, face down.
fn masked() -> (World, ObjectId) {
    let (mut w, mask, held) = with_mask("{B}");
    add_mana(&mut w, ManaType::Black, 1);
    let card = w.zones.object(held).unwrap().card;
    let (mut w, _) = use_mask(&w, mask, held);
    assert_eq!(zone(&w, card), ZoneId::Stack);
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(&mut w);
    let id = w.zones.object_of_card(card).unwrap();
    assert!(face_down(&w, id));
    let view = InterpEnv::object(&w, id).unwrap();
    assert_eq!((view.power, view.toughness), (Some(2), Some(2)));
    (w, id)
}

fn hit(w: &mut World, from: ObjectId, to: ObjectId, n: i64) {
    let mut ctx = super::environment::context(P1, from);
    for (name, id) in [("$from", from), ("$to", to)] {
        (ctx.bindings).insert(name.into(), vec![crate::interp::Referent::Object(id)]);
    }
    let step = json!({"op":"DEAL_DAMAGE","source":bound("$from"),
        "recipients":bound("$to"),"amount":{"LITERAL":n}});
    run_as(w, &ctx, step);
}

/// REQ-DSL-010. CR 614.1a, 708.8. It is turned face up as it becomes tapped or deals or is dealt
/// damage, and that happens to the face-up creature.
#[test]
fn req_dsl_010_masked_creature_is_turned_face_up() {
    let (w, id) = masked();
    let mut a = w.clone();
    a.execute_one(GameEvent::Tap { object: id }).unwrap();
    assert!(tapped(&a, id) && !face_down(&a, id));
    let mut b = w.clone();
    let other = put(&mut b, P2, ZoneKind::Battlefield, "Creature");
    hit(&mut b, other, id, 3);
    assert!(!face_down(&b, id));
    let mut c = w.clone();
    let other = put(&mut c, P2, ZoneKind::Battlefield, "Creature");
    hit(&mut c, id, other, 1);
    assert!(!face_down(&c, id));
    // Nothing else does it, and an ordinary face-down creature stays as it is.
    let mut d = w.clone();
    d.execute_one(GameEvent::Untap { object: id }).unwrap();
    assert!(face_down(&d, id));
    d.permanents
        .set_designation(
            id,
            "faceDownProfile",
            crate::state::DesignationValue::Text("MORPH".into()),
        )
        .unwrap();
    d.execute_one(GameEvent::Tap { object: id }).unwrap();
    assert!(face_down(&d, id));
}

/// REQ-TURN-002. CR 510.1a. In combat it assigns the damage of the face-up creature.
#[test]
fn req_turn_002_masked_creature_assigns_damage_face_up() {
    let (mut w, id) = masked();
    let attack = AttackState::Attacking(Some(AttackTarget::Player(P2)));
    w.permanents.set_attack(id, attack).unwrap();
    let before = life(&w, P2);
    let after = answered(
        &w,
        |w, c| w.combat_step(Step::CombatDamage, P1, c),
        |_| None,
    );
    assert!(!face_down(&after, id));
    assert_eq!(life(&after, P2), before - 5);
}
