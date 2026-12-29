// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Casting and targeting regressions in the live host: targets that depend on X, permissions to
//! cast from the library, a warped card, a granted equip ability and a waterbend payment made
//! during a resolution. Synthetic definitions only.
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, Status};
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use crate::mana::{ManaType, ManaUnit};
use crate::resolve::ResolveState;
use fineprint_dsl::ability::{AbilityAST, Layer};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).expect("object").card;
    &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition")
        .faces[0]
}

/// The main phase of player 1's first turn.
fn main_phase(w: &mut World) {
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(1);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    w.play.rules = w.live_rules().expect("rules");
}

/// Makes the front face of `id` one of type `ty` with this cost and these abilities.
fn become_card(w: &mut World, id: ObjectId, ty: &str, cost: &str, abilities: Value) {
    let f = face_mut(w, id);
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    f.mana_cost = ManaCostDSL::parse(cost).ok();
    f.abilities = serde_json::from_value::<Vec<AbilityAST>>(abilities).expect("abilities");
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
}

/// A new card of `owner` in `zone`, a 2/2 creature until it is changed.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .expect("object");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).expect("enters");
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .expect("stamp");
    }
    id
}

fn add_mana(w: &mut World, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1)
            .add(ManaUnit::new(ManaType::Colorless, source));
    }
}

fn casts(w: &World, p: PlayerId, object: ObjectId) -> Vec<String> {
    w.priority_actions(p)
        .into_iter()
        .filter_map(|a| match a {
            ChoiceResponse::InitiateCast {
                object: o,
                cast_mode,
                ..
            } if o == object => Some(cast_mode),
            _ => None,
        })
        .collect()
}

fn cast(object: ObjectId, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: mode.into(),
    }
}

/// REQ-DSL-014, REQ-DSL-015. CR 701.30a-d, 608.2m. The reveal
/// determines the result even after both cards go to the bottom. A
/// spell returning itself is not also moved to its owner's graveyard.
#[test]
fn req_dsl_014_clash_return_on_win_and_tie() {
    for (mine, theirs, win) in [
        ("{6}", "{3}", true),
        ("{3}", "{3}", false),
        ("{2}", "{4}", false),
    ] {
        let (mut w, _) = world(3, 0);
        let a = w.library(P1);
        let b = w.library(P2);
        become_card(&mut w, a[0], "Creature", mine, json!([]));
        become_card(&mut w, b[0], "Creature", theirs, json!([]));
        let spell = put(&mut w, P1, ZoneKind::Hand);
        let key = w.zones.object(spell).unwrap().card;
        become_card(
            &mut w,
            spell,
            "Instant",
            "{0}",
            json!([{"kind":"SPELL","abilityId":"clash",
            "effect":[{"op":"NATIVE_EFFECT","id":"native.action.clash","version":1,"params":{}},
                {"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"action.clash.won"},"rhs":{"LITERAL":1}},
                "then":[{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"HAND"}]}]}]),
        );
        main_phase(&mut w);
        let active = act(w, cast(spell, "NORMAL"), 0, |_, _| {});
        assert_eq!(active.play.stack.len(), 1);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.resolve_top(c);
        let mut session = ChoiceSession::start(active.clone(), run).unwrap();
        for player in [P1, P2] {
            let q = session.pending().unwrap();
            assert_eq!(q.chooser, player);
            session.submit(q.request_id, ChoiceResponse::Yes).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected clash choice")
        };
        assert_eq!(state.library(P1), vec![a[1], a[2], a[0]]);
        assert_eq!(state.library(P2), vec![b[1], b[2], b[0]]);
        assert!(state.play.stack.is_empty());
        let current = state.zones.object_of_card(key).unwrap();
        assert_eq!(
            state.zones.object(current).unwrap().zone,
            if win {
                ZoneId::Hand(P1)
            } else {
                ZoneId::Graveyard(P1)
            }
        );
        let replay = ChoiceSession::replay(active, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-CAST-001, REQ-CAST-002. CR 118.3, 118.9, 601.2h. A group
/// return is one payment even though there are several eligible subsets.
#[test]
fn req_cast_001_counted_return_rejects_duplicate_or_ineligible_selections() {
    use fineprint_dsl::ability::CostAST;
    let (mut w, source) = world(1, 0);
    let cost: CostAST = serde_json::from_value(json!({
        "cost":"RETURN_TO_HAND","selector":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
        "count":{"LITERAL":2}
    }))
    .unwrap();
    let add = |w: &mut World, owner| {
        let id = put(w, owner, ZoneKind::Battlefield);
        become_card(w, id, "Land", "", json!([]));
        id
    };
    become_card(&mut w, source, "Artifact", "{3}", json!([]));
    let first = add(&mut w, P1);
    let opponent = add(&mut w, P2);
    assert!(w.pay_cost_item(P1, source, &cost).is_err());
    assert!(w.zones.contents(ZoneId::Hand(P1)).is_empty());
    assert!(w.permanents.get(first).is_some());
    let second = add(&mut w, P1);
    let third = add(&mut w, P1);
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.pay_cost_item_with_choices(c, P1, source, &cost)?.unwrap();
        Ok::<(), Interrupt>(())
    };
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let request = session.pending().unwrap();
    assert_eq!((request.min, request.max), (2, 2));
    let id = request.request_id;
    for objects in [
        vec![first],
        vec![first, first],
        vec![first, opponent],
        vec![first, second, third],
    ] {
        assert!(
            request
                .validate(&ChoiceResponse::SubmitObjectSelection { objects })
                .is_err()
        );
    }
    session
        .submit(
            id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![third, first],
            },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected split payment")
    };
    assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 2);
    assert!(state.permanents.get(first).is_none());
    assert!(state.permanents.get(third).is_none());
    assert!(state.permanents.get(second).is_some());
    assert!(state.permanents.get(opponent).is_some());
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
}

/// REQ-CAST-001. CR 118.9, 601.2f. The free alternative requires
/// a matching live permanent and does not waive mandatory payments.
#[test]
fn req_cast_001_conditional_free_alternative_requires_live_control() {
    let (mut w, _) = world(1, 0);
    let object = put(&mut w, P1, ZoneKind::Hand);
    become_card(
        &mut w,
        object,
        "Instant",
        "{8}",
        json!([
            {"kind":"STATIC","abilityId":"free","functionsIn":["STACK"],
             "condition":{"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"}},
             "effects":[{"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
                "cost":[{"cost":"PAY_MANA","mana":"{0}"}]}]},
            {"kind":"STATIC","abilityId":"life","functionsIn":["STACK"],
             "effects":[{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.life",
                "optional":false,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}]},
            {"kind":"SPELL","abilityId":"body","effect":[
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}
        ]),
    );
    main_phase(&mut w);
    assert!(casts(&w, P1, object).is_empty());
    let land = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(&mut w, land, "Land", "", json!([]));
    assert_eq!(casts(&w, P1, object), ["ALTERNATIVE"]);
    let state = act(w.clone(), cast(object, "ALTERNATIVE"), 0, |_, _| {});
    assert_eq!(state.game.player(P1).unwrap().life(), 18);
    assert_eq!(state.play.stack.len(), 1);
    w.move_card(land, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert!(casts(&w, P1, object).is_empty());
}

/// REQ-ING-006, REQ-CAST-001. CR 601.2h, 602.2b, 701.9. A conjunction
/// must hold on a single card in the activating player's own hand.
#[test]
fn req_cast_001_typed_discard_cost_is_one_matching_card() {
    use fineprint_dsl::card::ColorBitmask;
    let (mut w, source) = world(1, 0);
    become_card(
        &mut w,
        source,
        "Artifact",
        "{4}",
        json!([{
            "kind":"ACTIVATED","abilityId":"filter",
            "cost":[{"cost":"DISCARD","count":{"LITERAL":1},"selector":{"zones":["HAND"],"op":"AND","conditions":[
                {"pred":"HAS_COLOR","value":{"name":"green"}},
                {"pred":"HAS_SUBTYPE","value":{"name":"Wizard"}}
            ]}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }]),
    );
    let card = |w: &mut World, p, green: bool, wizard: bool| {
        let id = put(w, p, ZoneKind::Hand);
        become_card(w, id, "Creature", "{2}", json!([]));
        let f = face_mut(w, id);
        f.color_indicator = Some(if green {
            ColorBitmask::GREEN
        } else {
            ColorBitmask::RED
        });
        f.subtypes = vec![(if wizard { "Wizard" } else { "Elf" }).into()];
        id
    };
    let color = card(&mut w, P1, true, false);
    let subtype = card(&mut w, P1, false, true);
    let other = card(&mut w, P2, true, true);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "filter".into(),
    };
    main_phase(&mut w);
    assert!(!w.priority_actions(P1).contains(&action));
    let eligible = card(&mut w, P1, true, true);
    let identity = w.zones.object(eligible).unwrap().card;
    assert!(w.priority_actions(P1).contains(&action));
    let mut w = act(w, action.clone(), 0, |_, _| {});
    assert!(!w.play.reversed);
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)), [color, subtype]);
    assert_eq!(w.zones.contents(ZoneId::Hand(P2)), [other]);
    let yard = w.zones.contents(ZoneId::Graveyard(P1));
    assert_eq!(yard.len(), 1);
    assert_eq!(w.zones.object(yard[0]).unwrap().card, identity);
    assert!(!w.priority_actions(P1).contains(&action));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(w.game.player(P1).unwrap().life(), 21);
}

/// REQ-CAST-001, REQ-CAST-002. CR 118.3, 303.4e, 303.4m. Control
/// of the Aura and control of the permanent need not agree.
#[test]
fn req_cast_001_enchanted_tap_is_bound_to_the_live_attachment() {
    use crate::permanent::AttachTarget;
    let (mut w, source) = world(1, 0);
    let target = put(&mut w, P2, ZoneKind::Battlefield);
    become_card(
        &mut w,
        source,
        "Enchantment",
        "{3}",
        json!([{
            "kind":"ACTIVATED","abilityId":"tapHost",
            "cost":[{"cost":"TAP_OBJECTS","selector":{"ref":"ENCHANTED"},"count":{"LITERAL":1}}],
            "activateOnlyIf":{"pred":"COMPARE","cmp":"EQ","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
                "conditions":[{"pred":"SAME_AS","ref":"ENCHANTED"},{"pred":"UNTAPPED"}]}},"rhs":{"LITERAL":1}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }]),
    );
    face_mut(&mut w, source).subtypes = vec!["Aura".into()];
    main_phase(&mut w);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "tapHost".into(),
    };
    assert!(!w.priority_actions(P1).contains(&action));
    w.permanents
        .attach(source, AttachTarget::Permanent(target))
        .unwrap();
    assert!(w.priority_actions(P1).contains(&action));
    let mut state = act(w.clone(), action.clone(), 0, |_, _| {});
    assert!(state.permanents.get(target).unwrap().status().tapped);
    assert_eq!(state.play.stack.len(), 1);
    assert!(!state.priority_actions(P1).contains(&action));
    state
        .resolve_top(&mut ChoiceContext::auto_default())
        .unwrap();
    assert_eq!(state.game.player(P1).unwrap().life(), 21);
    w.permanents.detach(source).unwrap();
    assert!(!w.priority_actions(P1).contains(&action));
}

/// REQ-CAST-001, REQ-CAST-002. CR 118.3, 601.2h, 602.2b, 701.43.
/// Exert is paid before the ability resolves. Only the next untap of
/// the paying player consumes the restriction.
#[test]
fn req_cast_001_exert_source_is_paid_and_expires_for_the_payer() {
    for mana in [false, true] {
        let (mut w, source) = world(2, 0);
        let effect = if mana {
            json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}{R}"}})
        } else {
            json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}})
        };
        become_card(
            &mut w,
            source,
            "Artifact",
            "{3}",
            json!([{
                "kind":"ACTIVATED","abilityId":"strain","isManaAbility":mana,
                "cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"TAP_SOURCE"},{"cost":"EXERT_SOURCE"}],
                "effect":[effect]
            }]),
        );
        main_phase(&mut w);
        w.permanents.set_tapped(source, false).unwrap();
        let action = ChoiceResponse::Activate {
            object: source,
            ability_id: "strain".into(),
        };
        assert!(!w.priority_actions(P1).contains(&action));
        assert!(!w.permanents.get(source).unwrap().status().tapped);
        add_mana(&mut w, 1);
        let mut paid = if mana {
            let mut c = ChoiceContext::auto_default();
            w.activate_mana_atomically(&mut c, P1, source, "strain", None)
                .unwrap()
                .unwrap();
            assert_eq!(w.mana_pool(P1).len(), 2);
            assert!(w.play.stack.is_empty());
            w
        } else {
            assert!(w.priority_actions(P1).contains(&action));
            let s = act(w, action, 0, |_, _| {});
            assert_eq!(s.play.stack.len(), 1);
            assert_eq!(s.game.player(P1).unwrap().life(), 20);
            assert!(s.mana_pool(P1).is_empty());
            s
        };
        assert!(paid.permanents.get(source).unwrap().status().tapped);
        assert!(!paid.untap_options(P1).forced.contains(&source));
        let mut c = ChoiceContext::auto_default();
        paid.untap(P2, &[], &mut c).unwrap();
        assert!(!paid.untap_options(P1).forced.contains(&source));
        paid.untap(P1, &[], &mut c).unwrap();
        assert!(paid.permanents.get(source).unwrap().status().tapped);
        assert!(paid.untap_options(P1).forced.contains(&source));
    }
}

fn window_spell(w: &mut World, window: &str) -> ObjectId {
    let object = put(w, P1, ZoneKind::Hand);
    become_card(
        w,
        object,
        "Instant",
        "{0}",
        json!([
            {"kind":"STATIC","abilityId":"window","functionsIn":["STACK"],
                "effects":[{"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},"castOnly":window}]},
            {"kind":"SPELL","abilityId":"body","effect":[
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}
        ]),
    );
    object
}

/// REQ-CAST-001, REQ-CAST-002. CR 508.1b, 508.4, 601.3. Declaring
/// against a permanent and attacking its controller are distinct events.
#[test]
fn req_cast_001_attacked_this_step_is_not_a_live_attacker_check() {
    use crate::combat::{AttackState, Declaration};
    use crate::permanent::AttackTarget;
    let (mut w, permanent) = world(3, 0);
    let attacker = put(&mut w, P2, ZoneKind::Battlefield);
    let id = window_spell(&mut w, "ATTACKED_THIS_STEP");
    w.game.set_active_player(Some(P2)).unwrap();
    w.game.set_turn_number(2);
    w.begin_turn(P2).unwrap();
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::DeclareAttackers).unwrap();
    w.play.rules = w.live_rules().unwrap();
    assert!(casts(&w, P1, id).is_empty());
    let mut other = w.clone();
    other.queue_attack_triggers(&Declaration::from([(
        attacker,
        AttackTarget::Permanent(permanent),
    )]));
    assert!(casts(&other, P1, id).is_empty());
    w.queue_attack_triggers(&Declaration::from([(attacker, AttackTarget::Player(P1))]));
    assert_eq!(casts(&w, P1, id), ["NORMAL"]);
    w.move_card(attacker, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert_eq!(casts(&w, P1, id), ["NORMAL"]);
    let paid = act(w.clone(), cast(id, "NORMAL"), 0, |_, _| {});
    assert_eq!(paid.play.stack.len(), 1);
    w.begin_step(Step::DeclareBlockers).unwrap();
    assert!(casts(&w, P1, id).is_empty());
    w.begin_step(Step::DeclareAttackers).unwrap();
    assert!(casts(&w, P1, id).is_empty());
}

/// REQ-CAST-001, CR 506.8c–e. Unqualified windows refer to the
/// first combat. Combat-qualified windows reopen in additional combat.
#[test]
fn req_cast_001_first_combat_windows() {
    let (mut w, _) = world(1, 0);
    let before = window_spell(&mut w, "BEFORE_BLOCKERS");
    let damage = window_spell(&mut w, "BEFORE_COMBAT_DAMAGE");
    let repeat = window_spell(&mut w, "YOUR_COMBAT_BEFORE_BLOCKERS");
    let after = window_spell(&mut w, "AFTER_COMBAT");
    main_phase(&mut w);
    assert_eq!(casts(&w, P1, before), ["NORMAL"]);
    assert!(casts(&w, P1, repeat).is_empty());
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::DeclareAttackers).unwrap();
    assert_eq!(casts(&w, P1, repeat), ["NORMAL"]);
    w.begin_step(Step::DeclareBlockers).unwrap();
    assert!(casts(&w, P1, before).is_empty());
    assert_eq!(casts(&w, P1, damage), ["NORMAL"]);
    w.begin_step(Step::FirstStrikeDamage).unwrap();
    assert!(casts(&w, P1, damage).is_empty());
    assert!(casts(&w, P1, after).is_empty());
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::BeginningOfCombat).unwrap();
    assert_eq!(casts(&w, P1, repeat), ["NORMAL"]);
    assert_eq!(casts(&w, P1, after), ["NORMAL"]);
    assert!(casts(&w, P1, before).is_empty());
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    assert_eq!(casts(&w, P1, before), ["NORMAL"]);
}

/// REQ-CAST-001. A condition on the printed spell applies during
/// both permission discovery and actual announcement.
#[test]
fn req_cast_001_printed_condition_on_spell() {
    let (mut w, _) = world(1, 0);
    let object = window_spell(&mut w, "CONDITION");
    main_phase(&mut w);
    assert!(casts(&w, P1, object).is_empty());
    let AbilityAST::Static(a) = &mut face_mut(&mut w, object).abilities[0] else {
        unreachable!()
    };
    let fineprint_dsl::ability::StaticEffect::Rule(rule) = &mut a.effects[0] else {
        unreachable!()
    };
    rule.params.insert("castCondition".into(),json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}},"rhs":{"LITERAL":1}}));
    assert!(casts(&w, P1, object).is_empty());
    let id = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(&mut w, id, "Artifact", "{1}", json!([]));
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    let live = act(w, cast(object, "NORMAL"), 0, |_, _| {});
    assert_eq!(live.play.stack.len(), 1);
}

/// REQ-CAST-001. CR 500.1, 508, 509, 601.3. The attack and block
/// declarations take place before the first priority in each step.
#[test]
fn req_cast_001_combat_windows_and_prior_spells() {
    let (mut w, _) = world(2, 0);
    let before = window_spell(&mut w, "COMBAT_BEFORE_BLOCKERS");
    let after = window_spell(&mut w, "COMBAT_AFTER_BLOCKERS");
    let opponent = window_spell(&mut w, "OPPONENT_COMBAT");
    let follow = window_spell(&mut w, "CAST_ANOTHER");
    main_phase(&mut w);
    assert!(casts(&w, P1, before).is_empty());
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::DeclareAttackers).unwrap();
    assert_eq!(casts(&w, P1, before), ["NORMAL"]);
    assert!(casts(&w, P1, after).is_empty());
    assert!(casts(&w, P1, opponent).is_empty());
    assert!(casts(&w, P1, follow).is_empty());
    let mut skipped = w.clone();
    skipped.begin_step(Step::EndOfCombat).unwrap();
    assert!(casts(&skipped, P1, after).is_empty());
    w.begin_step(Step::DeclareBlockers).unwrap();
    assert!(casts(&w, P1, before).is_empty());
    assert_eq!(casts(&w, P1, after), ["NORMAL"]);
    let state = act(w.clone(), cast(after, "NORMAL"), 0, |_, _| {});
    assert_eq!(casts(&state, P1, follow), ["NORMAL"]);
    let peak = serde_json::from_value(json!({"MEMORY":"opponent.maxSpellsCastThisTurn"})).unwrap();
    for (p, want) in [(P1, 0), (P2, 1)] {
        let ctx = crate::interp::EvalContext::new(p);
        assert_eq!(crate::interp::eval_value(&state, &ctx, &peak), Ok(want));
    }
    w.begin_step(Step::EndOfCombat).unwrap();
    assert_eq!(casts(&w, P1, after), ["NORMAL"]);
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert!(casts(&w, P1, after).is_empty());
}

/// Performs `action` for player 1. The announced X is `x` and the alternative cost the first one
/// there is; every other question gets its default.
/// `seen` looks at the state and the player asked at every question.
fn act(
    w: World,
    action: ChoiceResponse,
    x: u64,
    mut seen: impl FnMut(&World, &ChoicePayload),
) -> World {
    let tap = Tap::default();
    let cell = tap.clone();
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        // Start a fresh priority action, including after a rollback.
        let result = w.try_take_action(P1, &action, c).map(|_| ());
        write_tap(&cell, Some(w.clone()));
        result
    })
    .expect("starts");
    while let Some(request) = session.pending().cloned() {
        seen(&read_tap(&tap).expect("state"), &request.payload);
        let mut answer = request.default_on_timeout.clone();
        if let ChoicePayload::ChooseCostsAndX {
            alternative_costs, ..
        } = &request.payload
            && let ChoiceResponse::ConfigureCosts {
                alternative,
                x: value,
                ..
            } = &mut answer
        {
            *alternative = (!alternative_costs.is_empty()).then_some(0);
            *value = value.map(|_| x);
        }
        session.submit(request.request_id, answer).expect("answer");
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not finished")
    };
    state.clone()
}

/// One target creature whose power is compared with X.
fn x_target(cmp: &str) -> Value {
    json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"POWER","cmp":cmp,"value":"X"}]}}])
}

fn destroy() -> Value {
    json!([{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}])
}

fn x_spell() -> Value {
    json!([{"kind":"SPELL","abilityId":"run","targets":x_target("LE"),"effect":destroy()}])
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 601.2c, 107.3a: a spell whose target depends on X is
/// offered exactly while one payable X gives it a legal target; choosing another X reverses it.
#[test]
fn req_cast_001_spell_with_a_target_that_depends_on_x() {
    let (mut w, own) = world(1, 1);
    become_card(&mut w, own, "Artifact", "{0}", json!([]));
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).expect("card").card;
    become_card(&mut w, object, "Instant", "{X}{1}", x_spell());
    let victim = put(&mut w, P2, ZoneKind::Battlefield);
    let victim_card = w.zones.object(victim).expect("victim").card;
    main_phase(&mut w);
    add_mana(&mut w, 2);
    // X can be at most 1 here, and the creature has power 2.
    assert!(casts(&w, P1, object).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);

    let failed = act(w.clone(), cast(object, "NORMAL"), 1, |_, _| {});
    assert!(failed.play.reversed);
    let back = failed.zones.object_of_card(card).expect("card");
    assert_eq!(
        failed.zones.object(back).expect("card").zone,
        ZoneId::Hand(P1)
    );
    assert_eq!(failed.mana_pool(P1).len(), 3);

    let done = act(w, cast(object, "NORMAL"), 2, |_, _| {});
    assert!(!done.play.reversed);
    let spell = done.play.stack.last().expect("spell").id;
    assert_eq!(done.play.stack[0].targets.len(), 1);
    // CR 608.2b: the target is judged again with the announced X.
    for grows in [false, true] {
        let mut w = done.clone();
        if grows {
            let f = face_mut(&mut w, victim);
            f.power = Some(fineprint_dsl::card::ValueExpressionAST::Literal(3));
        }
        let mut c = ChoiceContext::auto_default();
        assert_eq!(w.stack_top(), Some(spell));
        w.resolve_top(&mut c).expect("resolves");
        let id = w.zones.object_of_card(victim_card).expect("card");
        let alive = w.zones.object(id).expect("card").zone == ZoneId::Battlefield;
        assert_eq!(alive, grows);
    }
}

/// REQ-CAST-001, REQ-API-002; CR 602.2b, 601.2c, 107.3k: the same for an activated ability.
#[test]
fn req_cast_001_ability_with_a_target_that_depends_on_x() {
    let (mut w, source) = world(1, 0);
    let ability = json!([{"kind":"ACTIVATED","abilityId":"zap",
        "cost":[{"cost":"PAY_MANA","mana":"{X}"}],"targets":x_target("EQ"),"effect":destroy()}]);
    become_card(&mut w, source, "Artifact", "{0}", ability);
    let victim = put(&mut w, P2, ZoneKind::Battlefield);
    main_phase(&mut w);
    let zap = ChoiceResponse::Activate {
        object: source,
        ability_id: "zap".into(),
    };
    add_mana(&mut w, 1);
    assert!(!w.priority_actions(P1).contains(&zap));
    add_mana(&mut w, 2);
    assert!(w.priority_actions(P1).contains(&zap));
    assert!(act(w.clone(), zap.clone(), 3, |_, _| {}).play.reversed);
    let mut w = act(w, zap, 2, |_, _| {});
    assert!(!w.play.reversed);
    assert_eq!(w.mana_pool(P1).len(), 1);
    w.resolve_top(&mut ChoiceContext::auto_default())
        .expect("resolves");
    assert!(w.permanents.get(victim).is_none());
}

/// REQ-CAST-001, REQ-API-002; CR 107.3b, 107.3f, 601.2b: without paying the mana cost X is only 0
/// for a spell with an {X} in it, and any number for a spell without one.
#[test]
fn req_cast_001_x_is_zero_when_the_mana_cost_is_not_paid() {
    for (cmp, cost, offered, range) in [
        ("GE", "{X}", true, (0, 0)),
        ("LE", "{X}", false, (0, 0)),
        ("GE", "{1}", true, (0, 255)),
    ] {
        let (mut w, own) = world(1, 1);
        become_card(&mut w, own, "Artifact", "{0}", json!([]));
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let run = json!([{"kind":"SPELL","abilityId":"run","targets":x_target(cmp),
            "effect":destroy()}]);
        become_card(&mut w, object, "Instant", cost, run);
        put(&mut w, P2, ZoneKind::Battlefield);
        main_phase(&mut w);
        add_mana(&mut w, 5);
        assert_eq!(casts(&w, P1, object), ["NORMAL"]);
        let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.cast_nested(c, P1, object, Some(vec![]))
        })
        .expect("starts");
        let mut ranges = vec![];
        let mut session = session;
        while let Some(request) = session.pending().cloned() {
            if let ChoicePayload::ChooseCostsAndX { x_range, .. } = &request.payload {
                ranges.push(*x_range);
            }
            session
                .submit_default(request.request_id)
                .expect("answered");
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("not finished")
        };
        assert_eq!(state.play.stack.len(), usize::from(offered), "{cmp} {cost}");
        assert!(ranges.iter().all(|r| *r == Some(range)), "{ranges:?}");
    }
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 700.2a: a mode whose target depends on X counts as
/// legal with the X that makes it so, if its own cost is payable with that X.
#[test]
fn req_cast_001_modes_with_targets_that_depend_on_x() {
    for (mana, offered) in [(2, false), (3, true)] {
        let (mut w, own) = world(1, 1);
        become_card(&mut w, own, "Artifact", "{0}", json!([]));
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let mut dead = x_target("LE");
        dead[0]["selector"]["conditions"][1] =
            json!({"pred":"POWER","cmp":"LT","value":{"LITERAL":0}});
        let run = json!([{"kind":"SPELL","abilityId":"run","effect":[],"modes":{"min":1,"max":1,
            "modes":[{"id":"free","targets":dead,"effect":destroy()},
                {"id":"taxed","targets":x_target("LE"),"effect":destroy(),
                 "cost":[{"cost":"PAY_MANA","mana":"{1}"}]}]}}]);
        become_card(&mut w, object, "Instant", "{X}", run);
        put(&mut w, P2, ZoneKind::Battlefield);
        main_phase(&mut w);
        add_mana(&mut w, mana);
        assert_eq!(!casts(&w, P1, object).is_empty(), offered, "{mana}");
    }
}

/// REQ-CAST-001, REQ-API-002; CR 601.2b, 734.1: a range of more than 4096 values is not searched
/// (CR-014). The spell is offered while it is payable at all; the announcement decides.
#[test]
fn req_cast_001_x_range_over_the_budget_is_offered() {
    let (mut w, own) = world(1, 1);
    become_card(&mut w, own, "Artifact", "{0}", json!([]));
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    become_card(&mut w, object, "Instant", "{X}", x_spell());
    main_phase(&mut w);
    // No creature at all: no X helps.
    add_mana(&mut w, 4095);
    assert!(casts(&w, P1, object).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    face_mut(&mut w, object).mana_cost = ManaCostDSL::parse("{X}{G}").ok();
    assert!(casts(&w, P1, object).is_empty());
}

/// The state as it is when a player receives priority (CR 117.5).
fn settle(w: &mut World) {
    let placed = w.place_triggers(&[P1, P2], &mut ChoiceContext::auto_default());
    assert_eq!(placed.expect("placed").stacked.len(), 0);
}

fn library_rules(what: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"top","effects":what}])
}

fn cast_rule() -> Value {
    json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"LIBRARY"})
}

fn land_rule() -> Value {
    json!({"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":"LIBRARY"})
}

/// What `viewer` sees of the library of player 1, and whether anything they see names `def`.
fn seen_library(w: &World, viewer: crate::view::Viewer, def: &str) -> (Value, bool) {
    let source = crate::view::ViewSource::new(
        &w.game,
        &w.zones,
        &w.permanents,
        &w.memories,
        &w.play.knowledge,
        &w.defs,
    )
    .with_stack(w.stack_entries())
    .with_events(&w.events)
    .with_control(&w.play.control);
    let view = crate::view::project_view(&source, viewer).expect("view");
    let json = serde_json::to_value(&view).expect("json");
    let names = json.to_string().contains(def);
    let known = &view.zones.libraries["PLAYER_1"].known_positions;
    (serde_json::to_value(known).expect("json"), names)
}

/// Player 1's main phase with a source of `rules` and a library of `n` cards named
/// "test.top.0" (the top), "test.top.1" and so on. Every one is an instant for {1}.
fn library_world(rules: Value, n: u32) -> (World, ObjectId, Vec<ObjectId>) {
    let (mut w, source) = world(n, 0);
    become_card(&mut w, source, "Artifact", "{0}", rules);
    let library = w.library(P1);
    for (i, &id) in library.iter().enumerate() {
        let run = json!([{"kind":"SPELL","abilityId":"run","effect":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]);
        become_card(&mut w, id, "Instant", "{1}", run);
        let card = w.zones.object(id).expect("card").card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).expect("card");
        def.card_def_id = format!("test.top.{i}");
    }
    main_phase(&mut w);
    settle(&mut w);
    (w, source, library)
}

/// REQ-DSL-010, REQ-CORE-004, REQ-NET-001; CR 601.3, 401.2, 401.5: a permission covers the top
/// card of the player's own library, which that player alone sees. The next card stays unknown
/// until the cast is finished.
#[test]
fn req_dsl_010_cast_the_top_card_of_the_library() {
    use crate::view::Viewer;
    let (mut w, source, library) = library_world(library_rules(json!([cast_rule()])), 3);
    assert_eq!(casts(&w, P1, library[0]), Vec::<String>::new());
    add_mana(&mut w, 2);
    assert_eq!(casts(&w, P1, library[0]), ["NORMAL"]);
    for &other in w.library(P2).iter().chain(&library[1..]) {
        assert!(casts(&w, P1, other).is_empty());
    }
    assert!(casts(&w, P2, library[0]).is_empty());
    assert!(casts(&w, P2, w.library(P2)[0]).is_empty());
    let own = seen_library(&w, Viewer::Player(P1), "test.top.1");
    assert_eq!(own, (json!({"0":"test.top.0"}), false));
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        assert_eq!(seen_library(&w, viewer, "test.top"), (Value::Null, false));
    }
    let mut asked = 0;
    let mut w = act(w, cast(library[0], "NORMAL"), 0, |w, _| {
        asked += 1;
        assert!(!seen_library(w, Viewer::Player(P1), "test.top.1").1);
    });
    assert!(asked > 0);
    assert_eq!(w.library(P1), &library[1..]);
    assert!(!seen_library(&w, Viewer::Player(P1), "test.top.1").1);
    assert!(casts(&w, P1, library[1]).is_empty());
    settle(&mut w);
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({"0":"test.top.1"}), false));
    assert_eq!(casts(&w, P1, library[1]), ["NORMAL"]);
    // Without the permission nothing is offered. The card was seen, so it stays known until the
    // library changes; the next one is not.
    w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .expect("moved");
    settle(&mut w);
    assert!(casts(&w, P1, library[1]).is_empty());
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({"0":"test.top.1"}), false));
    w.execute_one(GameEvent::Draw { player: P1 }).expect("draw");
    settle(&mut w);
    let own = seen_library(&w, Viewer::Player(P1), "test.top.2");
    assert_eq!(own, (json!({}), false));
}

/// REQ-DSL-010, REQ-CORE-004; CR 734.1, 601.2: a reversed cast puts the card back on top, also
/// when a mana ability drew cards meanwhile and is not reversed.
#[test]
fn req_dsl_010_reversed_cast_from_the_library() {
    let (mut w, _, library) = library_world(library_rules(json!([cast_rule()])), 3);
    let device = put(&mut w, P1, ZoneKind::Battlefield);
    let make = json!([{"kind":"ACTIVATED","abilityId":"make","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
        "id":"native.mana.reveal_top","version":1,"params":{"mana":"{G}","life":0}}]}]);
    become_card(&mut w, device, "Artifact", "{0}", make);
    settle(&mut w);
    let top = library[0];
    let card = w.zones.object(top).expect("card").card;
    for draw in [false, true] {
        let mut w = w.clone();
        if !draw {
            add_mana(&mut w, 1);
        }
        assert_eq!(casts(&w, P1, top), ["NORMAL"]);
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.take_action(P1, &cast(top, "NORMAL"), c)
            })
            .expect("starts");
        let mut used = !draw;
        while let Some(request) = session.pending().cloned() {
            let answer = if let ChoicePayload::PayManaAndCosts { .. } = &request.payload {
                if std::mem::replace(&mut used, true) {
                    ChoiceResponse::CancelAndRollback
                } else {
                    ChoiceResponse::PayCosts {
                        mana_abilities: vec![(device, "make".into())],
                        methods: vec![],
                        auto_pay: false,
                    }
                }
            } else {
                request.default_on_timeout.clone()
            };
            session.submit(request.request_id, answer).expect("answer");
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("not finished")
        };
        assert!(state.play.reversed);
        let now = state.library(P1);
        assert_eq!(now[0], top, "draw {draw}");
        assert_eq!(state.zones.object(top).expect("card").card, card);
        assert_eq!(now.len(), if draw { 2 } else { 3 });
        let hand = state.zones.contents(ZoneId::Hand(P1));
        assert_eq!(hand.len(), usize::from(draw));
        let mut state = state.clone();
        settle(&mut state);
        let known = state.play.knowledge.position_known(&state.zones, P1, P1);
        assert_eq!(known.get(&0), Some(&top));
    }
}

/// REQ-DSL-010; CR 601.3b, 601.3e, 702.8a, 118.9: the filter describes the spell as it would be
/// cast, the timing is that of the card, and an alternative cost not bound to a zone may be paid.
#[test]
fn req_dsl_010_library_permission_filter_timing_and_costs() {
    let only = |kind: &str| {
        let mut rule = cast_rule();
        rule["objects"] = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":kind}});
        library_rules(json!([rule]))
    };
    let mana = |s: &str| json!({"cost":[{"cost":"PAY_MANA","mana":s}]});
    let keyword = |k: &str, params: Value| json!([{"kind":"KEYWORD","abilityId":"k","keyword":k,"params":params}]);
    let morph = keyword("MORPH", json!({"cost":{"cost":"PAY_MANA","mana":"{1}"}}));
    for (filter, ty, abilities, own_turn, offered) in [
        ("Creature", "Creature", json!([]), true, vec!["NORMAL"]),
        ("Creature", "Creature", json!([]), false, vec![]),
        (
            "Creature",
            "Creature",
            keyword("FLASH", json!({})),
            false,
            vec!["NORMAL"],
        ),
        ("Instant", "Creature", json!([]), true, vec![]),
        // Face down it is a creature spell, whatever the card is.
        ("Creature", "Enchantment", morph, true, vec!["MORPH"]),
        // Bestowed it is not.
        (
            "Creature",
            "Creature",
            keyword("BESTOW", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
        (
            "Creature",
            "Creature",
            keyword("DASH", mana("{1}")),
            true,
            vec!["DASH", "NORMAL"],
        ),
        // These costs are bound to the hand and to the graveyard.
        (
            "Creature",
            "Creature",
            keyword("WARP", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
        (
            "Creature",
            "Creature",
            keyword("FLASHBACK", mana("{1}")),
            true,
            vec!["NORMAL"],
        ),
    ] {
        let (mut w, _, library) = library_world(only(filter), 2);
        become_card(&mut w, library[0], ty, "{2}", abilities.clone());
        put(&mut w, P2, ZoneKind::Battlefield);
        add_mana(&mut w, 5);
        if !own_turn {
            w.game.set_active_player(Some(P2)).expect("player");
        }
        settle(&mut w);
        assert_eq!(
            casts(&w, P1, library[0]),
            offered,
            "{filter} {ty} {abilities} {own_turn}"
        );
    }
}

/// REQ-DSL-010, REQ-CORE-004; CR 116.2a, 305.2, 401.5: a land is played from the top at the
/// normal time and within the normal number; the new top card is known only afterwards.
#[test]
fn req_dsl_010_play_the_top_land_of_the_library() {
    let (mut w, _, library) = library_world(library_rules(json!([land_rule()])), 3);
    let plays = |w: &World, id| {
        w.priority_actions(P1)
            .iter()
            .any(|a| matches!(a, ChoiceResponse::PlayLand { object, .. } if *object == id))
    };
    assert!(!plays(&w, library[0]));
    for &id in &library {
        become_card(&mut w, id, "Land", "{0}", json!([]));
    }
    assert!(plays(&w, library[0]) && !plays(&w, library[1]));
    w.game.set_active_player(Some(P2)).expect("player");
    assert!(!plays(&w, library[0]));
    w.game.set_active_player(Some(P1)).expect("player");
    let play = ChoiceResponse::PlayLand {
        object: library[0],
        face_index: 0,
    };
    let mut w = act(w, play, 0, |_, _| {});
    assert!(w.play.knowledge.position_known(&w.zones, P1, P1).is_empty());
    settle(&mut w);
    assert_eq!(
        w.play
            .knowledge
            .position_known(&w.zones, P1, P1)
            .get(&0)
            .copied(),
        Some(library[1])
    );
    assert!(!plays(&w, library[1]));
    w.play.lands.clear();
    assert!(plays(&w, library[1]));
}

/// REQ-DSL-010, REQ-CORE-006; CR 601.3: a permission that names no zone does not reach the
/// library, and without one for the library nothing is recorded.
#[test]
fn req_dsl_010_permission_without_the_library() {
    for zone in [None, Some("EXILE")] {
        let mut rule = cast_rule();
        let map = rule.as_object_mut().expect("rule");
        map.remove("zone");
        if let Some(zone) = zone {
            map.insert("zone".into(), zone.into());
        }
        let (mut w, _, library) = library_world(library_rules(json!([rule])), 2);
        let before = w.state_hash();
        settle(&mut w);
        assert_eq!(w.state_hash(), before);
        add_mana(&mut w, 1);
        assert!(casts(&w, P1, library[0]).is_empty());
        assert!(w.play.knowledge.position_known(&w.zones, P1, P1).is_empty());
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.185a, 118.9, 118.9a: a warped card in exile is cast for its
/// mana cost or an alternative cost that is not bound to a zone, never for its warp cost. A
/// permission with a cost of its own offers nothing else.
#[test]
fn req_dsl_014_warped_card_offers_its_other_costs() {
    let mana = |s: &str| json!({"cost":[{"cost":"PAY_MANA","mana":s}]});
    for (kind, ago, mana_pool, offered) in [
        ("WARPED", 1, 5, vec!["DASH", "WARPED"]),
        ("WARPED", 1, 1, vec!["DASH"]),
        ("WARPED", 0, 5, vec![]),
        ("PLOT", 1, 5, vec!["PLOT"]),
        ("FORETELL", 1, 5, vec!["FORETELL"]),
        ("AIRBEND", 1, 5, vec!["AIRBEND"]),
    ] {
        let (mut w, _) = world(1, 0);
        let object = put(&mut w, P1, ZoneKind::Exile);
        let keyword = |id: &str, k: &str, cost: &str| json!({"kind":"KEYWORD","abilityId":id,"keyword":k,"params":mana(cost)});
        let list = json!([
            keyword("a", "WARP", "{0}"),
            keyword("b", "DASH", "{1}"),
            keyword("c", "FLASHBACK", "{0}"),
            keyword("d", "FORETELL", "{2}")
        ]);
        become_card(&mut w, object, "Creature", "{3}", list);
        main_phase(&mut w);
        let turn = w.game.turn().turn_number() - ago;
        w.play.exiled.insert(object, (P1, turn, kind.into()));
        add_mana(&mut w, mana_pool);
        assert_eq!(casts(&w, P1, object), offered, "{kind} {ago} {mana_pool}");
        if offered.contains(&"DASH") {
            let done = act(w, cast(object, "DASH"), 0, |_, _| {});
            assert!(!done.play.reversed);
            assert_eq!(done.mana_pool(P1).len(), mana_pool - 1);
        }
    }
}

fn equip(id: &str, luminary: bool) -> Value {
    json!({"kind":"KEYWORD","abilityId":id,"keyword":"EQUIP","params":
        {"cost":[{"cost":"PAY_MANA","mana":"{0}"}],"luminary":luminary}})
}

fn change_abilities(w: &mut World, id: ObjectId, modification: LayerModification) {
    let timestamp = w.game.stamp_resolved_effect().expect("timestamp");
    w.game
        .register_effect(
            ContinuousEffect {
                source: None,
                controller: P2,
                timestamp,
                layer: Layer::L6,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects([id].into()),
                modification,
            },
            None,
        )
        .expect("effect");
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.6d, 702.6e, 113.2c, 602.2a, 704.5n: the ability that is
/// activated, printed or granted, decides whether it attaches to a luminary, and keeps that when
/// its source loses it. The attachment then follows the ordinary rules.
#[test]
fn req_dsl_014_equip_luminary_follows_the_activated_ability() {
    // The printed equip abilities, whether they are lost, the granted one, the activated id, and
    // whether that one is an "equip luminary".
    for (printed, lost, granted, id, special) in [
        (json!([equip("e", true)]), false, None, "e.k0", true),
        (json!([]), false, Some(equip("g", true)), "g.k0", true),
        (
            json!([equip("e", false)]),
            false,
            Some(equip("g", true)),
            "g.k0",
            true,
        ),
        (
            json!([equip("e", false)]),
            false,
            Some(equip("e", true)),
            "e.k0.instance.1",
            true,
        ),
        (
            json!([equip("e", true)]),
            false,
            Some(equip("e", false)),
            "e.k0.instance.1",
            false,
        ),
        (
            json!([equip("e", true)]),
            true,
            Some(equip("e", false)),
            "e.k0",
            false,
        ),
    ] {
        let (mut w, equipment) = world(1, 0);
        become_card(&mut w, equipment, "Artifact", "{0}", printed.clone());
        face_mut(&mut w, equipment).subtypes = vec!["Equipment".into()];
        let luminary = put(&mut w, P1, ZoneKind::Battlefield);
        become_card(&mut w, luminary, "Luminary", "{0}", json!([]));
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Object(luminary),
            kind: "loyalty".into(),
            amount: 3,
        })
        .expect("loyalty");
        let creature = put(&mut w, P1, ZoneKind::Battlefield);
        main_phase(&mut w);
        if lost {
            change_abilities(&mut w, equipment, LayerModification::RemoveAllAbilities);
        }
        if let Some(ability) = &granted {
            let ability = serde_json::from_value(ability.clone()).expect("ability");
            change_abilities(&mut w, equipment, LayerModification::AddAbility(ability));
        }
        let label = format!("{printed} {lost} {granted:?}");
        let activate = ChoiceResponse::Activate {
            object: equipment,
            ability_id: id.into(),
        };
        assert!(w.priority_actions(P1).contains(&activate), "{label}");
        let mut w = act(w, activate, 0, |_, _| {});
        let targets: Vec<_> = w.play.stack[0].targets.iter().map(|t| t.target).collect();
        let host = if special { luminary } else { creature };
        assert_eq!(targets, [ChoiceTarget::Object(host)], "{label}");
        // Losing every ability now changes nothing.
        change_abilities(&mut w, equipment, LayerModification::RemoveAllAbilities);
        let mut c = ChoiceContext::auto_default();
        w.resolve_top(&mut c).expect("resolves");
        let attached = |w: &World| w.permanents.attached_to(equipment);
        let expected = Some(crate::permanent::AttachTarget::Permanent(host));
        assert_eq!(attached(&w), expected, "{label}");
        assert!(w.play.equip_luminaries.is_empty());
        // CR 704.5n. The exception does not outlast the ability.
        w.sba_pass(&mut c).expect("checked");
        assert_eq!(attached(&w).is_none(), special, "{label}");
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 118.12, 118.12a, 106.6, 701.67a, 701.67c: what is paid while
/// something resolves is spent neither on casting a spell nor on activating an ability. The
/// generic part of a waterbend cost can still be paid by tapping, and paying it waterbends.
#[test]
fn req_cast_001_payments_on_resolution_have_a_neutral_purpose() {
    use crate::mana::ManaRestriction;
    let water = |mana: &str| json!({"cost":"WATERBEND","mana":mana});
    let plain = json!({"cost":"PAY_MANA","mana":"{1}"});
    let watcher = json!([{"kind":"TRIGGERED","abilityId":"saw","trigger":{"mode":"EVENT",
        "event":{"kind":"WATERBEND"}},"effect":[]}]);
    // The cost, the tag each mana unit may be spent on, the permanents that can be tapped, whether
    // it can be paid, and how often it waterbends.
    let cases = [
        (json!([plain]), vec![Some("spell")], 0, false, 0),
        (json!([plain]), vec![Some("ability")], 0, false, 0),
        (json!([plain]), vec![None], 0, true, 0),
        (json!([plain]), vec![Some("other")], 0, true, 0),
        (json!([water("{1}")]), vec![Some("spell")], 0, false, 0),
        (json!([water("{1}")]), vec![Some("ability")], 0, false, 0),
        (json!([water("{1}")]), vec![None], 0, true, 1),
        (json!([water("{2}")]), vec![Some("ability")], 2, true, 1),
        (json!([water("{2}")]), vec![None], 1, true, 1),
        (json!([water("{C}")]), vec![Some("ability")], 2, false, 0),
        (json!([plain, water("{1}")]), vec![None, None], 0, true, 1),
        (
            json!([plain, water("{1}")]),
            vec![None, Some("ability")],
            0,
            false,
            0,
        ),
        (
            json!([{"cost":"COMPOSITE","costs":[water("{1}"),
                {"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}]),
            vec![None],
            0,
            true,
            1,
        ),
    ];
    for (cost, mana, tappers, payable, waterbends) in cases {
        let (mut w, source) = world(1, 0);
        become_card(&mut w, source, "Enchantment", "{0}", watcher.clone());
        let mut untapped = vec![];
        for i in 0..tappers {
            let id = put(&mut w, P1, ZoneKind::Battlefield);
            if i == 0 {
                become_card(&mut w, id, "Artifact", "{0}", json!([]));
            }
            untapped.push(id);
        }
        main_phase(&mut w);
        for tag in &mana {
            let mut unit = ManaUnit::new(ManaType::Colorless, source);
            if let Some(tag) = tag {
                unit = unit.restricted(ManaRestriction::only_for([*tag]));
            }
            w.mana_pool_mut(P1).add(unit);
        }
        let label = format!("{cost} {mana:?} {tappers}");
        let run: fineprint_dsl::effect::Instruction = serde_json::from_value(json!({
            "op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
            "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}}]
        }))
        .expect("instruction");
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.instruction(c, &environment::context(P1, source), &run)
            })
            .expect("starts");
        while let Some(request) = session.pending().cloned() {
            let ChoicePayload::PayManaAndCosts { auto_pay, .. } = request.payload else {
                panic!("unexpected question")
            };
            assert_eq!(auto_pay, payable, "{label}");
            let pay = ChoiceResponse::PayCosts {
                auto_pay,
                methods: vec![],
                mana_abilities: vec![],
            };
            session.submit(request.request_id, pay).expect("answer");
        }
        let Status::Done { state: w, .. } = session.status() else {
            panic!("not finished")
        };
        let life = w.game.player(P1).expect("player").life();
        assert_eq!(life < 16, !payable, "{label}");
        assert_eq!(w.play.waiting.len(), waterbends, "{label}");
        let tapped = |id: &ObjectId| w.permanents.get(*id).is_some_and(|p| p.status().tapped);
        let all = payable && tappers > 0;
        assert!(untapped.iter().all(|id| tapped(id) == all), "{label}");
        assert_eq!(
            w.mana_pool(P1).len(),
            if payable && !(tappers == 2) {
                0
            } else {
                mana.len()
            },
            "{label}"
        );
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 701.67c, 602.2b: a waterbend cost of an activated ability
/// waterbends too, once, and only when the activation is not reversed.
#[test]
fn req_cast_001_a_waterbend_activation_cost_waterbends() {
    for (mana, waterbends) in [(1, 1), (0, 0)] {
        let (mut w, source) = world(1, 0);
        let abilities = json!([
            {"kind":"TRIGGERED","abilityId":"saw","trigger":{"mode":"EVENT",
                "event":{"kind":"WATERBEND"}},"effect":[]},
            {"kind":"ACTIVATED","abilityId":"bend","cost":[{"cost":"WATERBEND","mana":"{1}"}],
                "effect":[]}
        ]);
        become_card(&mut w, source, "Enchantment", "{0}", abilities);
        main_phase(&mut w);
        add_mana(&mut w, mana);
        let activate = ChoiceResponse::Activate {
            object: source,
            ability_id: "bend".into(),
        };
        let w = act(w, activate, 0, |_, _| {});
        assert_eq!(w.play.reversed, mana == 0);
        assert_eq!(w.play.waiting.len(), waterbends);
    }
}

// REQ-CORE-004, REQ-DSL-010. CR 401.5, 402.3, 701.20a.
#[test]
fn req_dsl_010_reveal_top_and_hands_does_not_grant_casting() {
    use crate::view::Viewer;
    let (mut w, source, cards) = library_world(
        library_rules(json!([
            {"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_TOP","zone":"LIBRARY","players":{"ref":"CONTROLLER"}},
            {"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_HAND","zone":"HAND","players":{"ref":"EACH_OPPONENT"}}
        ])),
        3,
    );
    let theirs = put(&mut w, P2, ZoneKind::Hand);
    let ours = put(&mut w, P1, ZoneKind::Hand);
    settle(&mut w);
    add_mana(&mut w, 3);
    assert!(casts(&w, P1, cards[0]).is_empty());
    assert!(
        w.play
            .knowledge
            .known_to(&w.zones, theirs)
            .unwrap()
            .contains(&P1)
    );
    assert!(
        !w.play
            .knowledge
            .known_to(&w.zones, ours)
            .unwrap()
            .contains(&P2)
    );
    for p in [P1, P2] {
        // SRS 2.4. Both seats see the revealed identity. Only the
        // owner's redacted library view includes the position map.
        let positions = if p == P1 {
            json!({"0":"test.top.0"})
        } else {
            Value::Null
        };
        assert_eq!(
            seen_library(&w, Viewer::Player(p), "test.top.0"),
            (positions, true)
        );
        assert!(!seen_library(&w, Viewer::Player(p), "test.top.1").1);
        assert_eq!(
            w.play.knowledge.position_known(&w.zones, p, P1).get(&0),
            Some(&cards[0])
        );
    }
    become_card(&mut w, source, "Artifact", "{0}", json!([]));
    let fresh = put(&mut w, P2, ZoneKind::Hand);
    settle(&mut w);
    assert!(
        !w.play
            .knowledge
            .known_to(&w.zones, fresh)
            .unwrap()
            .contains(&P1)
    );
}

// REQ-EVENT-002, REQ-CORE-006. CR 103.6b, 603.7b. Only a
// revealed card registers a delayed trigger. It survives a move.
#[test]
fn req_event_002_opening_reveal_waits_for_the_right_first_upkeep() {
    use fineprint_dsl::ability::StepId;
    for all in [false, true] {
        let (mut w, _) = world(0, 0);
        let shown = put(&mut w, P1, ZoneKind::Hand);
        let hidden = put(&mut w, P1, ZoneKind::Hand);
        let who = if all {
            json!({"players":"ALL_PLAYERS"})
        } else {
            json!({"ref":"CONTROLLER"})
        };
        let abilities = json!([{"kind":"KEYWORD","abilityId":"start","keyword":"REVEAL_FROM_OPENING_HAND",
            "params":{"delayed":{"kind":"TRIGGERED","abilityId":"start.pending","trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":who},
             "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}}}]);
        for id in [shown, hidden] {
            become_card(&mut w, id, "Creature", "{3}", abilities.clone());
        }
        let mut ctx = ChoiceContext::auto_default();
        assert!(
            w.clone()
                .pregame_action(P1, &[shown, shown], &mut ctx)
                .is_err()
        );
        w.pregame_action(P1, &[shown], &mut ctx).unwrap();
        assert_eq!(w.zones.object(shown).unwrap().zone, ZoneId::Hand(P1));
        w.zones
            .move_object(&mut w.ids, shown, MoveRequest::new(ZoneKind::Graveyard))
            .unwrap();
        w.game.set_active_player(Some(P2)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P2).unwrap();
        w.phase_triggers(StepId::Upkeep);
        if !all {
            assert!(w.play.waiting.is_empty());
            w.game.set_active_player(Some(P1)).unwrap();
            w.begin_turn(P1).unwrap();
            w.phase_triggers(StepId::Upkeep);
        }
        assert_eq!(w.play.waiting.len(), 1);
        w.place_triggers(&[P1, P2], &mut ctx).unwrap();
        w.resolve_top(&mut ctx).unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 24);
        assert_eq!(w.game.player(P2).unwrap().life(), 20);
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
    }
}

// REQ-CAST-001, REQ-NET-001. CR 401.5, 601.3. A single grant
// can offer a choice of zones without granting any additional casts.
#[test]
fn req_cast_001_limited_permission_hand_or_top_shares_the_same_limit() {
    use crate::view::Viewer;
    let grant = |zone: &str| {
        json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":{"ref":"CONTROLLER"},
        "zone":zone,"onlyMode":"WITHOUT_PAYING","onceOnYourTurn":true,"objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}}})
    };
    let (mut w, _, library) =
        library_world(library_rules(json!([grant("LIBRARY"), grant("HAND")])), 2);
    let hand = put(&mut w, P1, ZoneKind::Hand);
    let other = put(&mut w, P1, ZoneKind::Hand);
    let run = json!([{"kind":"SPELL","abilityId":"run","effect":[
        {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]);
    become_card(&mut w, hand, "Instant", "{6}", run);
    become_card(&mut w, other, "Creature", "{6}", json!([]));
    w.refresh_rules().unwrap();
    assert!(casts(&w, P1, other).is_empty());
    for id in [library[0], hand] {
        assert_eq!(casts(&w, P1, id), ["WITHOUT_PAYING"]);
        assert!(casts(&w, P2, id).is_empty());
        assert!(casts(&w, P1, library[1]).is_empty());
        let mut live = act(w.clone(), cast(id, "WITHOUT_PAYING"), 0, |_, _| {});
        live.refresh_rules().unwrap();
        assert_eq!(live.zones.contents(ZoneId::Stack).len(), 1);
        assert!(casts(&live, P1, hand).is_empty());
        assert!(casts(&live, P1, live.library(P1)[0]).is_empty());
        for viewer in [Viewer::Spectator, Viewer::Player(P2), Viewer::Player(P1)] {
            assert!(!seen_library(&live, viewer, "test.top.1").1);
        }
    }
}

// REQ-CAST-001, REQ-EVENT-001. CR 601.3. Only spells cast using
// the limited grant carry its exile rider.
#[test]
fn req_cast_001_limited_permission_preserves_the_exile_rider() {
    let (mut w, source) = world(0, 0);
    become_card(
        &mut w,
        source,
        "Artifact",
        "{1}",
        library_rules(json!([{"type":"RULE","kind":"CAST_PERMISSION",
        "action":"CAST","players":{"ref":"CONTROLLER"},"zone":"GRAVEYARD","onceOnYourTurn":true,
        "exileOnGraveyard":true,"objects":{"zones":["STACK"]}}])),
    );
    let spell = put(&mut w, P1, ZoneKind::Graveyard);
    let card = w.zones.object(spell).unwrap().card;
    become_card(
        &mut w,
        spell,
        "Instant",
        "{0}",
        json!([{"kind":"SPELL","abilityId":"run","effect":[
        {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]),
    );
    main_phase(&mut w);
    assert_eq!(casts(&w, P1, spell), ["NORMAL"]);
    let mut live = act(w, cast(spell, "NORMAL"), 0, |_, _| {});
    live.resolve_top(&mut ChoiceContext::auto_default())
        .unwrap();
    let after = live.zones.object_of_card(card).unwrap();
    assert_eq!(live.zones.object(after).unwrap().zone, ZoneId::Exile);
}

// REQ-CAST-001, REQ-LAYER-003. CR 601.3, 400.7. Each source
// grants one cast, and an unrestricted cast need not use the grant.
#[test]
fn req_cast_001_limited_permission_chooses_source_before_payment() {
    for (grants, plain) in [(1, false), (2, false), (1, true)] {
        let (mut w, _) = world(0, 0);
        let mut ids = Vec::new();
        for i in 0..(grants + usize::from(plain)) {
            let source = put(&mut w, P1, ZoneKind::Battlefield);
            ids.push(source);
            let mut effect = json!({"type":"RULE","kind":"CAST_PERMISSION","zone":"GRAVEYARD","action":"CAST",
                "players":{"ref":"CONTROLLER"},"objects":{"zones":["STACK"],"pred":"IS_CREATURE"}});
            if i < grants {
                effect["onceOnYourTurn"] = json!(true);
            }
            become_card(
                &mut w,
                source,
                "Artifact",
                "{2}",
                json!([{"kind":"STATIC","abilityId":"test.grant","effects":[effect]}]),
            );
        }
        let a = put(&mut w, P1, ZoneKind::Graveyard);
        let b = put(&mut w, P1, ZoneKind::Graveyard);
        for id in [a, b] {
            become_card(&mut w, id, "Creature", "{1}", json!([]));
        }
        main_phase(&mut w);
        assert!(casts(&w, P1, a).is_empty());
        add_mana(&mut w, 3);
        assert_eq!(casts(&w, P1, a), ["NORMAL"]);
        let mut selected = false;
        let mut w = act(w, cast(a, "NORMAL"), 0, |_, payload| {
            if let ChoicePayload::ChooseModes { labels, .. } = payload {
                assert_eq!(labels.len(), 2);
                selected = true;
            }
        });
        assert_eq!(selected, grants > 1 || plain);
        w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
        w.refresh_rules().unwrap();
        assert_eq!(!casts(&w, P1, b).is_empty(), grants > 1 || plain);
        let spent = ids
            .into_iter()
            .filter(|id| {
                w.play
                    .used_turn
                    .contains_key(&(*id, "turn.accepted.cast.test.grant.grant".to_owned()))
            })
            .count();
        assert_eq!(spent, usize::from(!plain));
        w.game.set_active_player(Some(P2)).unwrap();
        w.refresh_rules().unwrap();
        assert!(
            !w.play
                .rules
                .entries(fineprint_dsl::ability::RuleKind::CastPermission)
                .iter()
                .any(|r| r.modification.params.contains_key("usageKey"))
        );
        main_phase(&mut w);
        add_mana(&mut w, 1);
        assert_eq!(casts(&w, P1, b), ["NORMAL"]);
    }
}

// REQ-DSL-010, REQ-CORE-006. CR 113.6, 601.3.
#[test]
fn req_dsl_010_self_graveyard_permission_only_casts_its_source() {
    let (mut w, _) = world(0, 0);
    let own = put(&mut w, P1, ZoneKind::Graveyard);
    let other = put(&mut w, P1, ZoneKind::Graveyard);
    become_card(
        &mut w,
        own,
        "Creature",
        "{1}",
        json!([{"kind":"STATIC","abilityId":"test.own","functionsIn":["GRAVEYARD"],
        "effects":[{"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD","objects":{"ref":"SELF"}}]}]),
    );
    become_card(&mut w, other, "Creature", "{1}", json!([]));
    main_phase(&mut w);
    assert!(casts(&w, P1, own).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, own), ["NORMAL"]);
    assert!(casts(&w, P1, other).is_empty());
    assert!(casts(&w, P2, own).is_empty());
    let cast = act(w, cast(own, "NORMAL"), 0, |_, _| {});
    assert_eq!(cast.zones.contents(ZoneId::Graveyard(P1)), vec![other]);
    assert_eq!(cast.zones.contents(ZoneId::Stack).len(), 1);
}

// REQ-CAST-001, REQ-DSL-010. CR 113.6, 118.9. The permission
// identifies its own front face and may require exactly one mode.
#[test]
fn req_dsl_010_self_graveyard_named_cost_and_visible_exile() {
    for mode in ["BLITZ", "WARP"] {
        let (mut w, _) = world(0, 0);
        let card = put(&mut w, P1, ZoneKind::Graveyard);
        let grant = json!({"kind":"STATIC","abilityId":"test.mode","functionsIn":["GRAVEYARD"],
            "effects":[{"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD","objects":{"ref":"SELF"},"onlyMode":mode}]});
        become_card(&mut w, card, "Creature", "{0}", json!([grant]));
        main_phase(&mut w);
        assert!(casts(&w, P1, card).is_empty());
        let alternative = json!({"kind":"KEYWORD","abilityId":"test.keyword","keyword":mode,
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}});
        become_card(&mut w, card, "Creature", "{0}", json!([grant, alternative]));
        assert!(casts(&w, P1, card).is_empty());
        add_mana(&mut w, 1);
        assert_eq!(casts(&w, P1, card), [mode]);
        let live = act(w, cast(card, mode), 0, |_, _| {});
        assert_eq!(live.zones.contents(ZoneId::Stack).len(), 1);
    }
    let (mut w, _) = world(0, 0);
    let own = put(&mut w, P1, ZoneKind::Exile);
    let other = put(&mut w, P2, ZoneKind::Exile);
    let key = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(key, defs().remove(0));
    let mut hidden = MoveRequest::new(ZoneKind::Exile);
    hidden.face_down = true;
    let hidden = w.zones.create_object(&mut w.ids, key, P1, hidden).unwrap();
    for card in [own, other, hidden] {
        become_card(
            &mut w,
            card,
            "Creature",
            "{0}",
            json!([{"kind":"STATIC","abilityId":"test.exile","functionsIn":["EXILE"],
            "effects":[{"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"EXILE","objects":{"ref":"SELF"}}]}]),
        );
    }
    main_phase(&mut w);
    assert!(casts(&w, P1, hidden).is_empty());
    assert!(casts(&w, P1, other).is_empty());
    assert_eq!(casts(&w, P1, own), ["NORMAL"]);
    let live = act(w, cast(own, "NORMAL"), 0, |_, _| {});
    assert_eq!(live.zones.contents(ZoneId::Stack).len(), 1);
}

// REQ-CAST-001, REQ-LAYER-003. CR 601.2a, 601.2f. Preserve the
// originating zone through the transition from preview to price lock.
#[test]
fn req_dsl_010_self_graveyard_origin_discount() {
    for origin in ["YOUR_GRAVEYARD", "OUTSIDE_YOUR_HAND"] {
        let (mut w, source) = world(0, 0);
        let hand = put(&mut w, P1, ZoneKind::Hand);
        let yard = put(&mut w, P1, ZoneKind::Graveyard);
        for card in [hand, yard] {
            become_card(
                &mut w,
                card,
                "Creature",
                "{2}",
                json!([{"kind":"STATIC","abilityId":"test.origin","functionsIn":["GRAVEYARD"],
            "effects":[{"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD","objects":{"ref":"SELF"}}]}]),
            );
        }
        become_card(
            &mut w,
            source,
            "Enchantment",
            "{1}",
            json!([{"kind":"STATIC","abilityId":"test.price","effects":[
        {"type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
            "genericAmount":{"LITERAL":2},"castFrom":origin}]}]),
        );
        main_phase(&mut w);
        assert!(casts(&w, P1, hand).is_empty());
        assert_eq!(casts(&w, P1, yard), ["NORMAL"]);
        let live = act(w, cast(yard, "NORMAL"), 0, |_, _| {});
        assert!(!live.play.reversed);
        assert_eq!(live.zones.contents(ZoneId::Stack).len(), 1);
        assert_eq!(live.zones.contents(ZoneId::Hand(P1)), vec![hand]);
    }
}

// REQ-CAST-001. CR 601.2b, 601.3d. Outside the main phase, the
// conditional timing grant requires an announced and payable addition.
#[test]
fn req_dsl_010_paid_flash_is_a_real_payment() {
    let (mut w, _) = world(0, 0);
    let card = put(&mut w, P1, ZoneKind::Hand);
    become_card(
        &mut w,
        card,
        "Creature",
        "{1}",
        json!([{"kind":"STATIC","abilityId":"test.flash","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.test.flash","optional":true,
                "cost":[{"cost":"PAY_MANA","mana":"{3}"}]},
            {"type":"RULE","kind":"TIMING_PERMISSION","objects":{"ref":"SELF"},"action":"CAST","timing":"INSTANT",
                "ifAdditional":"ADDITIONAL.test.flash","player":{"ref":"CONTROLLER"}}
        ]}]),
    );
    main_phase(&mut w);
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, card), ["NORMAL"]);
    let normal = act(w.clone(), cast(card, "NORMAL"), 0, |_, _| {});
    assert!(normal.stack_top().is_some());
    w.game.set_active_player(Some(P2)).unwrap();
    assert!(casts(&w, P1, card).is_empty());
    add_mana(&mut w, 3);
    assert_eq!(casts(&w, P1, card), ["NORMAL"]);
    for pay in [false, true] {
        let mut session = ChoiceSession::start(
            w.clone(),
            move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.take_action(P1, &cast(card, "NORMAL"), c)
            },
        )
        .unwrap();
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout;
            if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                *additional = if pay { vec![0] } else { vec![] };
            }
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert_eq!(state.stack_top().is_some(), pay);
        assert_eq!(state.zones.contents(ZoneId::Hand(P1)).contains(&card), !pay);
        assert_eq!(state.mana_pool(P1).len(), if pay { 0 } else { 4 });
    }
}

// REQ-CAST-001, REQ-EVENT-002. CR 307.5a, 514.3a, 603.7.
#[test]
fn req_dsl_010_cleanup_flash_captures_the_permanent() {
    use fineprint_dsl::ability::StepId;
    for main in [true, false] {
        let (mut w, _) = world(0, 0);
        let card = put(&mut w, P1, ZoneKind::Hand);
        let key = w.zones.object(card).unwrap().card;
        become_card(
            &mut w,
            card,
            "Creature",
            "{1}",
            json!([{"kind":"STATIC","abilityId":"test.flash","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"TIMING_PERMISSION","objects":{"ref":"SELF"},"action":"CAST","timing":"INSTANT",
                    "sacrificeAtCleanup":true,"player":{"ref":"CONTROLLER"}}
            ]}]),
        );
        main_phase(&mut w);
        add_mana(&mut w, 1);
        if !main {
            w.game.set_active_player(Some(P2)).unwrap();
        }
        assert_eq!(casts(&w, P1, card), ["NORMAL"]);
        let mut w = act(w, cast(card, "NORMAL"), 0, |_, _| {});
        assert_eq!(
            w.play.cleanup_spells.contains(&w.stack_top().unwrap()),
            !main
        );
        let mut c = ChoiceContext::auto_default();
        w.resolve_top(&mut c).unwrap();
        assert!(w.play.cleanup_spells.is_empty());
        let permanent = w.zones.object_of_card(key).unwrap();
        w.permanents.set_controller(permanent, P2, 3).unwrap();
        w.phase_triggers(StepId::End);
        assert!(w.play.waiting.is_empty());
        w.phase_triggers(StepId::Cleanup);
        if main {
            assert!(w.play.waiting.is_empty());
            continue;
        }
        assert_eq!(
            w.place_triggers(&[P2, P1], &mut c).unwrap().stacked.len(),
            1
        );
        w.resolve_top(&mut c).unwrap();
        assert!(w.permanents.get(permanent).is_none());
        w.phase_triggers(StepId::Cleanup);
        assert!(w.play.waiting.is_empty());
    }
}

/// REQ-CAST-001, REQ-LAYER-003. CR 601.2c, 601.2f, 602.2b, 702.6.
/// The menu can offer a discounted option. The announced target must
/// qualify independently when the activation cost is locked.
#[test]
fn req_cast_001_equip_price_depends_on_announced_target() {
    let (mut w, equipment) = world(1, 0);
    let mut keyword = equip("equip", false);
    keyword["params"]["cost"][0]["mana"] = json!("{2}");
    become_card(&mut w, equipment, "Artifact", "{0}", json!([keyword]));
    face_mut(&mut w, equipment).subtypes = vec!["Equipment".into()];
    let cheap = put(&mut w, P1, ZoneKind::Battlefield);
    let full = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(
        &mut w,
        cheap,
        "Creature",
        "{0}",
        json!([{
            "kind":"STATIC","abilityId":"test.discount","effects":[{
                "type":"RULE","kind":"COST_REDUCTION","activationOnly":true,
                "activationKeyword":"EQUIP","players":{"ref":"CONTROLLER"},
                "ifTargetMatches":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"},
                "genericAmount":{"LITERAL":2}
            }]
        }]),
    );
    main_phase(&mut w);
    let action = ChoiceResponse::Activate {
        object: equipment,
        ability_id: "equip.k0".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    for (target, can_pay) in [(cheap, true), (full, false)] {
        let mut session =
            ChoiceSession::start(w.clone(), |state: &mut World, c: &mut ChoiceContext<'_>| {
                state.perform(P1, &action, c)
            })
            .unwrap();
        let mut selected = false;
        while let Some(req) = session.pending().cloned() {
            let mut answer = req.default_on_timeout;
            if let ChoiceResponse::SelectTargets { targets } = &mut answer {
                *targets = vec![vec![ChoiceTarget::Object(target)]];
                selected = true;
            }
            session.submit(req.request_id, answer).unwrap();
        }
        assert!(selected);
        let Status::Done { state, .. } = session.status() else {
            panic!("incomplete activation")
        };
        assert_eq!(state.play.stack.is_empty(), !can_pay);
        assert_eq!(state.play.reversed, !can_pay);
        if can_pay {
            let mut live = state.clone();
            live.resolve_top(&mut ChoiceContext::auto_default())
                .unwrap();
            assert_eq!(
                live.permanents.attached_to(equipment),
                Some(crate::permanent::AttachTarget::Permanent(cheap))
            );
        }
    }
}

// REQ-CAST-001, REQ-CAST-002. CR 118.8, 118.9, 601.2f.
// Additional prices retain the printed mana. Alternatives replace it.
// Both charges are confined to the actual graveyard permission.
#[test]
fn req_cast_001_graveyard_permission_collects_only_its_own_price() {
    for (mode, price) in [("GRAVEYARD_ALTERNATIVE", 1), ("GRAVEYARD_ADDITIONAL", 3)] {
        for hand in [false, true] {
            let (mut w, _) = world(0, 0);
            let card = put(
                &mut w,
                P1,
                if hand {
                    ZoneKind::Hand
                } else {
                    ZoneKind::Graveyard
                },
            );
            let grant = json!({"kind":"STATIC","abilityId":"test.price","functionsIn":["GRAVEYARD"],
                "effects":[{"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD","objects":{"ref":"SELF"},"onlyMode":mode,
                "cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}]});
            become_card(&mut w, card, "Creature", "{2}", json!([grant]));
            main_phase(&mut w);
            let expected = if hand { "NORMAL" } else { mode };
            add_mana(&mut w, if hand { 1 } else { price - 1 });
            assert!(casts(&w, P1, card).is_empty(), "{expected}");
            add_mana(&mut w, 1);
            assert_eq!(casts(&w, P1, card), [expected]);
            let live = act(w, cast(card, expected), 0, |_, _| {});
            assert_eq!(live.zones.contents(ZoneId::Stack).len(), 1);
            assert_eq!(
                live.game.player(P1).unwrap().life(),
                if hand { 20 } else { 18 }
            );
        }
    }
}

/// REQ-CAST-002. A change of control after announcement cannot change
/// the selected modes of a spell already on the stack.
#[test]
fn req_cast_002_conditional_modes_freeze_at_announcement() {
    for leader in [false, true] {
        let (mut w, own) = world(1, 1);
        let card = w.zones.object(own).unwrap().card;
        if leader {
            w.play.command.leaders.insert(card, P1);
        }
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let run = json!([{"kind":"SPELL","abilityId":"run","effect":[],"modes":{
        "min":1,"max":1,
        "conditional":{"when":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.controlsLeader"},"rhs":{"LITERAL":1}},"min":2,"max":2},
        "modes":[
            {"id":"left","effect":[{"op":"GAIN_LIFE","amount":{"LITERAL":1},"player":{"ref":"CONTROLLER"}}]},
            {"id":"right","effect":[{"op":"GAIN_LIFE","amount":{"LITERAL":2},"player":{"ref":"CONTROLLER"}}]}
        ]}}]);
        become_card(&mut w, object, "Instant", "{0}", run);
        main_phase(&mut w);
        assert_eq!(casts(&w, P1, object), ["NORMAL"]);
        let mut active = act(w, cast(object, "NORMAL"), 0, |_, _| {});
        assert_eq!(active.play.stack.len(), 1);
        assert_eq!(
            active.play.stack[0].instructions.len(),
            if leader { 2 } else { 1 }
        );
        if leader {
            active.play.command.leaders.clear();
        } else {
            active.play.command.leaders.insert(card, P1);
        }
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(
            active.game.player(P1).unwrap().life(),
            if leader { 23 } else { 21 }
        );
    }
}

/// REQ-CAST-001, REQ-CAST-002. Distinct controller partitions are
/// mandatory only for the version that says exactly one per opponent.
#[test]
fn req_cast_001_per_opponent_targets_and_changed_control() {
    use super::host_tests::world_with_seats;
    for required in [false, true] {
        let (mut w, user) = world_with_seats(2, 1, 3);
        let third = w.game.turn_order()[2];
        let target = put(&mut w, P2, ZoneKind::Battlefield);
        let other = put(&mut w, P2, ZoneKind::Battlefield);
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let body = json!([{"kind":"SPELL","abilityId":"each","targets":[{
            "slot":0,"min":u32::from(required),"max":u32::MAX,"perOpponent":true,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"}
        }],"effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
        become_card(&mut w, object, "Instant", "{0}", body);
        main_phase(&mut w);
        assert_eq!(casts(&w, P1, object).is_empty(), required);
        let last = put(&mut w, third, ZoneKind::Battlefield);
        assert_eq!(casts(&w, P1, object), ["NORMAL"]);
        let action = cast(object, "NORMAL");
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.take_action(P1, &action, c)
            })
            .unwrap();
        while let Some(q) = session.pending().cloned() {
            let answer = if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
                let s = &slots[0];
                assert_eq!((s.min, s.max), (if required { 2 } else { 0 }, 2));
                assert!(s.distinct_groups);
                assert!(!s.legal.contains(&ChoiceTarget::Object(user)));
                assert!(!s.compatible(&[target, other].map(ChoiceTarget::Object)));
                ChoiceResponse::SelectTargets {
                    targets: vec![vec![
                        ChoiceTarget::Object(target),
                        ChoiceTarget::Object(last),
                    ]],
                }
            } else {
                q.default_on_timeout
            };
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("cast interrupted")
        };
        let mut active = state.clone();
        assert_eq!(active.play.target_controllers.len(), 1);
        active.permanents.set_controller(target, third, 1).unwrap();
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert!(active.permanents.get(target).is_some());
        assert!(active.permanents.get(last).is_none());
        assert!(active.play.target_controllers.is_empty());
    }
}

/// REQ-CAST-001, REQ-ING-008. CR 400.7j, 601.2i, 611.2a. The mana
/// from a temporary ability can pay for the very cast that ends it.
#[test]
fn req_cast_001_casting_the_exiled_source_ends_a_linked_grant() {
    let granted = json!({"kind":"ACTIVATED","abilityId":"blue","cost":[{"cost":"TAP_SOURCE"}],
        "isManaAbility":true,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]});
    let part = |link: Value| {
        json!({"type":"CHAR","layer":"6","affected":{"ref":"TARGET","slot":0},
        "modification":{"op":"ADD_ABILITY","ability":granted,"untilSourceCastFromExile":link}})
    };
    for value in [json!(false), json!(1), json!("yes")] {
        let effects: Vec<fineprint_dsl::ability::StaticEffect> =
            serde_json::from_value(json!([part(value)])).unwrap();
        assert!(crate::layers::statics::check_resolved(&effects).is_err());
    }
    let (mut w, target) = world(2, 0);
    become_card(&mut w, target, "Artifact", "{1}", json!([]));
    w.permanents.set_tapped(target, false).unwrap();
    let source = put(&mut w, P1, ZoneKind::Hand);
    become_card(
        &mut w,
        source,
        "Creature",
        "{U}",
        json!([{
          "kind":"ACTIVATED","abilityId":"lend","functionsIn":["HAND"],
          "cost":[{"cost":"EXILE_FROM_ZONE","zone":"HAND","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],
          "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}],
          "effect":[{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[part(json!(true))]},
            {"op":"PLAY_PERMISSION_GRANT","objects":{"pred":"SAME_AS","ref":"SELF","zones":["EXILE"]},
              "who":{"ref":"CONTROLLER"},"duration":{"kind":"PERMANENT"},"alsoAs":"CAST_ONLY"}]
        }]),
    );
    main_phase(&mut w);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "lend".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    let mut w = act(w, action, 0, |_, _| {});
    let exiled = w.zones.contents(ZoneId::Exile)[0];
    assert_eq!(w.play.stack.len(), 1);
    assert!(!w.mana_abilities(P1).iter().any(|(id, _)| *id == target));
    let mut fizzle = w.clone();
    let mut choices = ChoiceContext::auto_default();
    fizzle
        .move_card(target, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    fizzle.resolve_top(&mut choices).unwrap();
    assert!(fizzle.play.hooks.grants.is_empty());
    w.resolve_top(&mut choices).unwrap();
    assert!(
        w.play
            .hooks
            .grants
            .iter()
            .any(|(g, _)| g.who == P1 && g.object == exiled)
    );
    let has_grant = |w: &World| w.activation(target, "blue").is_some();
    assert!(has_grant(&w));
    assert!(w.mana_abilities(P1).iter().any(|(id, _)| *id == target));
    assert!(casts(&w, P1, exiled).iter().any(|mode| mode == "NORMAL"));
    assert!(casts(&w, P2, exiled).is_empty());
    let mut moved = w.clone();
    let new = moved
        .move_card(exiled, ZoneKind::Hand, None, ZoneChangeCause::Other)
        .unwrap();
    // CR 601.2g. No mana is in the pool yet. Choosing the default
    // immediately would cancel, so explicitly activate the granted ability.
    let pay_with_grant = |w: World, object| {
        let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.take_action(P1, &cast(object, "NORMAL"), c)
        })
        .unwrap();
        let mut paid = false;
        while let Some(request) = session.pending().cloned() {
            let answer =
                if !paid && matches!(request.payload, ChoicePayload::PayManaAndCosts { .. }) {
                    paid = true;
                    ChoiceResponse::PayCosts {
                        auto_pay: false,
                        methods: vec![],
                        mana_abilities: vec![(target, "blue".into())],
                    }
                } else {
                    request.default_on_timeout
                };
            session.submit(request.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished cast")
        };
        assert!(paid);
        state.clone()
    };
    let moved = pay_with_grant(moved, new);
    assert_eq!(moved.play.stack.len(), 1);
    assert!(has_grant(&moved));
    let w = pay_with_grant(w, exiled);
    assert_eq!(w.play.stack.len(), 1);
    assert!(w.permanents.get(target).unwrap().status().tapped);
    assert!(!has_grant(&w));
}

// REQ-DSL-010, REQ-LAYER-003. CR 601.3b. A timing permission
// depending on control rechecks the current battlefield on every proposal.
#[test]
fn req_dsl_010_conditional_flash_checks_the_caster() {
    let (mut w, _) = world(0, 0);
    let card = put(&mut w, P1, ZoneKind::Hand);
    become_card(
        &mut w,
        card,
        "Creature",
        "{1}",
        json!([{"kind":"STATIC","abilityId":"test.flash","functionsIn":["STACK"],
            "condition":{"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"}},
            "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","objects":{"ref":"SELF"},"action":"CAST",
                "timing":"INSTANT","player":{"ref":"CONTROLLER"}}]
        }]),
    );
    main_phase(&mut w);
    add_mana(&mut w, 1);
    w.game.set_active_player(Some(P2)).unwrap();
    let other = put(&mut w, P2, ZoneKind::Battlefield);
    become_card(&mut w, other, "Land", "", json!([]));
    assert!(casts(&w, P1, card).is_empty());
    let land = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(&mut w, land, "Land", "", json!([]));
    assert_eq!(casts(&w, P1, card), ["NORMAL"]);
    let allowed = act(w.clone(), cast(card, "NORMAL"), 0, |_, _| {});
    assert!(allowed.stack_top().is_some());
    w.move_card(
        land,
        ZoneKind::Graveyard,
        None,
        crate::events::ZoneChangeCause::Other,
    )
    .unwrap();
    assert!(casts(&w, P1, card).is_empty());
}

// REQ-DSL-010. CR 401.5, 601.3b. The timing rider is limited
// to the same face, zone and spell filter as the cast permission.
#[test]
fn req_dsl_010_library_timing_rider_does_not_open_the_hand() {
    let filter = json!({"zones":["STACK"],"pred":"MANA_VALUE","cmp":"GE","value":{"LITERAL":2}});
    let rules = library_rules(json!([
        {"type":"RULE","kind":"CAST_PERMISSION","zone":"LIBRARY","action":"CAST","objects":filter},
        {"type":"RULE","kind":"TIMING_PERMISSION","zone":"LIBRARY","action":"CAST","objects":filter,"timing":"INSTANT"}
    ]));
    let (mut w, _, library) = library_world(rules, 2);
    let hand = put(&mut w, P1, ZoneKind::Hand);
    for card in [hand, library[0], library[1]] {
        become_card(&mut w, card, "Artifact", "{3}", json!([]));
    }
    w.game.set_active_player(Some(P2)).unwrap();
    add_mana(&mut w, 4);
    settle(&mut w);
    assert_eq!(casts(&w, P1, library[0]), ["NORMAL"]);
    assert!(casts(&w, P1, hand).is_empty());
    assert!(casts(&w, P1, library[1]).is_empty());
    let cast_top = act(w.clone(), cast(library[0], "NORMAL"), 0, |_, _| {});
    assert!(cast_top.stack_top().is_some());
    become_card(&mut w, library[0], "Artifact", "{1}", json!([]));
    settle(&mut w);
    assert!(casts(&w, P1, library[0]).is_empty());
}

/// REQ-CAST-001, REQ-CAST-002. CR 115.3 and 608.2b. Each legal
/// selection must satisfy the target relation. Recheck against the
/// original selection, even if the earlier target has disappeared.
#[test]
fn req_cast_001_previous_targets_are_rechecked_independently() {
    for link in ["DIFFERENT", "CONTROLLED_BY", "OWNED_BY"] {
        let (mut w, first) = world(2, 1);
        let player = link != "DIFFERENT";
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let permanent = json!({"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"});
        let anchor = if player {
            json!({"pred":"IS_PLAYER"})
        } else {
            permanent.clone()
        };
        let body = json!([{"kind":"SPELL","abilityId":"paired","targets":[
            {"slot":0,"min":1,"max":1,"selector":anchor},
            {"slot":1,"min":1,"max":1,"selector":permanent,"previous":link}
        ],"effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]}]);
        become_card(&mut w, object, "Instant", "{0}", body);
        main_phase(&mut w);
        assert_eq!(casts(&w, P1, object).is_empty(), !player);
        let second = put(&mut w, P2, ZoneKind::Battlefield);
        assert_eq!(casts(&w, P1, object), ["NORMAL"]);
        let action = cast(object, "NORMAL");
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.take_action(P1, &action, c)
            })
            .unwrap();
        let mut selected = false;
        while let Some(q) = session.pending().cloned() {
            let answer = if matches!(&q.payload, ChoicePayload::ChooseTargets { .. }) {
                selected = true;
                let prior = if player {
                    ChoiceTarget::Player(P2)
                } else {
                    ChoiceTarget::Object(first)
                };
                let pick = |id| ChoiceResponse::SelectTargets {
                    targets: vec![vec![prior], vec![ChoiceTarget::Object(id)]],
                };
                assert!(q.validate(&pick(first)).is_err());
                pick(second)
            } else {
                q.default_on_timeout
            };
            session.submit(q.request_id, answer).unwrap();
        }
        assert!(selected);
        let Status::Done { state, .. } = session.status() else {
            panic!("cast interrupted")
        };
        let mut active = state.clone();
        if player {
            active.permanents.set_controller(second, P1, 1).unwrap();
        } else {
            active
                .move_card(first, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
        }
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(
            active.permanents.get(second).is_some(),
            link == "CONTROLLED_BY",
            "{link}"
        );
    }
}

/// REQ-CAST-001, REQ-CAST-002. CR 115.9a-c. A pair of targets can
/// refer to one and the same object. Its disappearance invalidates a
/// current-state check but does not change the number of occurrences.
#[test]
fn req_cast_001_stack_targets_count_and_current_information() {
    let (mut w, permanent) = world(2, 1);
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let slot = |n| json!({"slot":n,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"}});
    let body = json!([{"kind":"SPELL","abilityId":"twice","targets":[slot(0),slot(1)],"effect":[
        {"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"},
        {"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":1},"action":"UNTAP"}
    ]}]);
    become_card(&mut w, object, "Instant", "{0}", body);
    main_phase(&mut w);
    let mut active = act(w, cast(object, "NORMAL"), 0, |_, _| {});
    let id = active.play.stack[0].id;
    let response = put(&mut active, P1, ZoneKind::Hand);
    let matches = |w: &World, test: Value| {
        let selector = serde_json::from_value(json!({"slot":0,"min":1,"max":1,
             "selector":{"zones":["STACK"]},"stackKind":"SPELL","stackTargets":test}))
        .unwrap();
        w.raw_candidates(&environment::context(P1, response), &selector)
            .contains(&ChoiceTarget::Object(id))
    };
    let only = json!({"only":{"pred":"IS_PERMANENT"}});
    let any = json!({"matches":{"pred":"IS_PERMANENT"}});
    assert!(matches(&active, only.clone()));
    assert!(matches(&active, any.clone()));
    assert!(!matches(&active, json!({"count":1})));
    let mut different = active.clone();
    let other = put(&mut different, P2, ZoneKind::Battlefield);
    different.play.stack[0].targets[1].target = ChoiceTarget::Object(other);
    assert!(!matches(&different, only.clone()));
    assert!(matches(&different, any.clone()));
    active
        .move_card(permanent, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    assert!(!matches(&active, only));
    assert!(!matches(&active, any));
    assert!(matches(&active, json!({"count":2})));
}

/// REQ-CAST-003. CR 115.7a. A mandatory change with another legal
/// player must not allow the original target as a timeout default.
#[test]
fn req_cast_003_stack_targets_mandatory_redirect() {
    let (mut w, _) = world(2, 2);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let (first, response) = (hand[0], hand[1]);
    become_card(
        &mut w,
        first,
        "Instant",
        "{0}",
        json!([{
            "kind":"SPELL","abilityId":"point","targets":[{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
            "effect":[{"op":"DRAW","player":{"ref":"TARGET","slot":0},"count":{"LITERAL":1}}]
        }]),
    );
    become_card(
        &mut w,
        response,
        "Instant",
        "{0}",
        json!([{
            "kind":"SPELL","abilityId":"redirect","targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]},
            "stackKind":"SPELL","stackTargets":{"count":1}}],
            "effect":[{"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0},
               "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":1},"max":{"LITERAL":1}}}]
        }]),
    );
    main_phase(&mut w);
    assert!(casts(&w, P1, response).is_empty());
    let w = act(w, cast(first, "NORMAL"), 0, |_, _| {});
    let before = w.play.stack[0].targets[0].target;
    let mut w = act(w, cast(response, "NORMAL"), 0, |_, _| {});
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(w.play.stack.len(), 1);
    assert_ne!(w.play.stack[0].targets[0].target, before);
}

// REQ-LAYER-003. CR 601.3b, 611.2c, 702.8. Check the proposed face
// each time, including cards drawn after the permission began.
#[test]
fn req_layer_003_spell_timing_observes_recipient_and_duration() {
    use crate::turn::TurnHost;
    let (mut w, _) = world(0, 0);
    let grant = put(&mut w, P2, ZoneKind::Battlefield);
    become_card(
        &mut w,
        grant,
        "Artifact",
        "{2}",
        json!([{
            "kind":"STATIC","abilityId":"public.timing","effects":[{
                "type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
                "timing":"INSTANT","players":{"players":"ALL_PLAYERS"},
                "objects":{"zones":["STACK"],"pred":"IS_CREATURE"}
            }]
        }]),
    );
    let card = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, card, "Creature", "{1}", json!([]));
    let other = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, other, "Artifact", "{1}", json!([]));
    main_phase(&mut w);
    add_mana(&mut w, 1);
    w.game.set_active_player(Some(P2)).unwrap();
    w.rebuild_statics().unwrap();
    assert_eq!(casts(&w, P1, card), ["NORMAL"]);
    assert!(casts(&w, P1, other).is_empty());
    w.move_card(
        grant,
        ZoneKind::Graveyard,
        None,
        crate::events::ZoneChangeCause::Other,
    )
    .unwrap();
    // Simulate each new priority window after the intervening changes.
    w.refresh_rules().unwrap();
    assert!(casts(&w, P1, card).is_empty());
    let effect = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
            "timing":"INSTANT","player":{"ref":"CONTROLLER"},
            "objects":{"zones":["STACK"],"pred":"IS_CREATURE"}}]}))
    .unwrap();
    let ctx = crate::interp::EvalContext::new(P1);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
        .unwrap();
    let later = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, later, "Creature", "{1}", json!([]));
    w.refresh_rules().unwrap();
    assert_eq!(casts(&w, P1, later), ["NORMAL"]);
    assert!(casts(&w, P1, other).is_empty());
    let played = act(w.clone(), cast(later, "NORMAL"), 0, |_, _| {});
    assert!(played.stack_top().is_some());
    w.end_of_turn_cleanup().unwrap();
    add_mana(&mut w, 1);
    w.refresh_rules().unwrap();
    assert!(casts(&w, P1, later).is_empty());
}

/// REQ-CAST-002. CR 115.3, 601.2b–c, 608.2b, 702.33, 707.10.
/// The alternate branch needs a different object. The original cast
/// remains legal without one, and its copy has no active second slot.
#[test]
fn req_cast_002_conditional_distinct_targets() {
    let (mut w, first) = world(2, 1);
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let permanent = json!({"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"});
    let abilities = json!([
        {"kind":"KEYWORD","abilityId":"fee","keyword":"KICKER",
         "params":{"cost":[{"cost":"PAY_MANA","mana":"{G}"}],"multi":false}},
        {"kind":"SPELL","abilityId":"paired","targets":[
          {"slot":0,"selector":permanent,"min":1,"max":1},
          {"slot":1,"selector":permanent,"min":1,"max":1,"previous":"DIFFERENT","ifCost":"KICKED"}
        ],"effect":[
          {"op":"DESTROY","objects":{"ref":"TARGET","slot":0}},
          {"op":"IF","cond":{"pred":"COMPARE","lhs":{"MEMORY":"costPaid.kicker"},"cmp":"GE","rhs":{"LITERAL":1}},
           "then":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]}
        ]}
    ]);
    become_card(&mut w, object, "Instant", "{0}", abilities);
    main_phase(&mut w);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    w.mana_pool_mut(P1)
        .add(ManaUnit::new(ManaType::Green, first));
    let action = cast(object, "NORMAL");
    let run = |world: &mut World, c: &mut ChoiceContext<'_>| world.take_action(P1, &action, c);
    for kicked in [false, true] {
        let mut start = w.clone();
        let second = kicked.then(|| put(&mut start, P2, ZoneKind::Battlefield));
        let mut session = ChoiceSession::start(start.clone(), run).unwrap();
        let mut selected = false;
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout.clone();
            if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                assert!(additional.is_empty());
                if kicked {
                    additional.push(0);
                }
            }
            if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
                selected = true;
                assert_eq!(slots[1].previous.is_some(), kicked);
                assert_eq!(slots[1].min, u64::from(kicked));
                let pick = |other: Option<ObjectId>| ChoiceResponse::SelectTargets {
                    targets: vec![
                        vec![ChoiceTarget::Object(first)],
                        other.into_iter().map(ChoiceTarget::Object).collect(),
                    ],
                };
                assert!(q.validate(&pick(Some(first))).is_err());
                answer = pick(second);
            }
            session.submit(q.request_id, answer).unwrap();
        }
        assert!(selected);
        let replay = ChoiceSession::replay(start, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let Status::Done { state, .. } = session.status() else {
            panic!("interrupted")
        };
        let entry = &state.play.stack[0];
        assert_eq!(entry.targets.len(), 1 + usize::from(kicked));
        let slots = crate::casting::CopyState::target_slots(state, entry.id, P1);
        assert_eq!(slots[1].previous.is_some(), kicked);
        let mut active = state.clone();
        if second.is_some() {
            active
                .move_card(first, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
        }
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert!(active.permanents.get(second.unwrap_or(first)).is_none());
    }
}

/// REQ-CAST-001. A chosen alternative is replayed from the same graveyard object.
fn replay_flashback(w: World, id: ObjectId, option: u32) -> World {
    let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.take_action(P1, &cast(id, "FLASHBACK"), c)
    };
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    while let Some(q) = session.pending().cloned() {
        let mut answer = q.default_on_timeout.clone();
        if let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer {
            *alternative = Some(option);
        }
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unsettled flashback")
    };
    assert_eq!(state.play.stack.len(), 1);
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
    state.clone()
}

/// REQ-CAST-001, CR 118.6, 611.2c, 702.34a. A grant fixes the set of objects,
/// leaves missing mana costs unpayable and expires during cleanup.
#[test]
fn req_cast_001_flashback_grant_freezes_objects_and_charges_mana() {
    use crate::turn::TurnHost;
    let (mut w, source) = world(1, 0);
    let spell = put(&mut w, P1, ZoneKind::Graveyard);
    let key = w.zones.object(spell).unwrap().card;
    let absent = put(&mut w, P1, ZoneKind::Graveyard);
    become_card(&mut w, spell, "Instant", "{2}", json!([]));
    become_card(&mut w, absent, "Instant", "{0}", json!([]));
    face_mut(&mut w, absent).mana_cost = None;
    main_phase(&mut w);
    let grant=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[{"type":"CHAR","layer":"6","affected":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},"modification":{"op":"ADD_KEYWORD","keyword":"FLASHBACK","params":{"costFromMana":true}}}]})).unwrap();
    let ctx = w.linked_context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &grant)
        .unwrap();
    let later = put(&mut w, P1, ZoneKind::Graveyard);
    become_card(&mut w, later, "Instant", "{0}", json!([]));
    add_mana(&mut w, 1);
    assert!(casts(&w, P1, spell).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, spell), ["FLASHBACK"]);
    assert!(casts(&w, P1, absent).is_empty());
    assert!(casts(&w, P1, later).is_empty());
    let mut done = replay_flashback(w.clone(), spell, 0);
    assert!(done.mana_pool(P1).is_empty());
    done.resolve_top(&mut ChoiceContext::auto_default())
        .unwrap();
    assert_eq!(
        done.zones
            .object(done.zones.object_of_card(key).unwrap())
            .unwrap()
            .zone,
        ZoneId::Exile
    );
    w.end_of_turn_cleanup().unwrap();
    add_mana(&mut w, 2);
    assert!(casts(&w, P1, spell).is_empty());
}

/// REQ-CAST-001, CR 118.9a, 601.2f. Compare only appropriate leaders and
/// keep the second price independent of the first instance's discount.
#[test]
fn req_cast_001_flashback_grant_selects_only_its_own_discount() {
    let (mut w, _) = world(1, 0);
    for (owner, zone, mana) in [
        (P1, ZoneKind::Command, "{4}"),
        (P1, ZoneKind::Battlefield, "{2}"),
        (P2, ZoneKind::Command, "{9}"),
    ] {
        let id = put(&mut w, owner, zone);
        become_card(&mut w, id, "Creature", mana, json!([]));
        w.play
            .command
            .leaders
            .insert(w.zones.object(id).unwrap().card, owner);
    }
    let spell = put(&mut w, P1, ZoneKind::Graveyard);
    let price = json!([{"cost":"PAY_MANA","mana":"{6}"}]);
    become_card(
        &mut w,
        spell,
        "Instant",
        "{1}",
        json!([
            {"kind":"KEYWORD","abilityId":"a","keyword":"FLASHBACK","params":{"cost":price,"discountByGreatestManaValue":{
                "zones":["BATTLEFIELD","COMMAND"],"op":"AND","conditions":[
                {"pred":"HAS_DESIGNATION","kind":"LEADER"},
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}}},
            {"kind":"KEYWORD","abilityId":"b","keyword":"FLASHBACK","params":{"cost":price}}
        ]),
    );
    main_phase(&mut w);
    add_mana(&mut w, 1);
    assert!(casts(&w, P1, spell).is_empty());
    add_mana(&mut w, 1);
    assert!(casts(&w, P1, spell).contains(&"FLASHBACK".into()));
    add_mana(&mut w, 4);
    assert_eq!(replay_flashback(w.clone(), spell, 0).mana_pool(P1).len(), 4);
    assert_eq!(replay_flashback(w, spell, 1).mana_pool(P1).len(), 0);
}

/// REQ-CAST-001. CR 106.6, 601.2b, 702.33. The same optional fee
/// qualifies restricted mana during proposal and during actual payment.
#[test]
fn req_cast_001_kicked_spending_rechecks_announced_fee() {
    use crate::mana::ManaRestriction;
    let (mut w, source) = world(1, 0);
    let card = put(&mut w, P1, ZoneKind::Hand);
    become_card(
        &mut w,
        card,
        "Instant",
        "{1}",
        json!([{"kind":"KEYWORD","abilityId":"a","keyword":"KICKER",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}}]),
    );
    main_phase(&mut w);
    let add = |w: &mut World| {
        w.mana_pool_mut(P1).add(
            ManaUnit::new(ManaType::Colorless, source)
                .restricted(ManaRestriction::only_for(["spell:kicked"])),
        )
    };
    add(&mut w);
    assert!(casts(&w, P1, card).is_empty());
    add(&mut w);
    assert_eq!(casts(&w, P1, card), ["NORMAL"]);
    let run =
        move |w: &mut World, c: &mut ChoiceContext<'_>| w.take_action(P1, &cast(card, "NORMAL"), c);
    for kick in [false, true] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let mut seen = false;
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout.clone();
            if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                seen = true;
                *additional = if kick { vec![0] } else { vec![] };
            }
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unsettled spell")
        };
        assert!(seen);
        assert_eq!(state.play.stack.len(), usize::from(kick));
        assert_eq!(state.mana_pool(P1).len(), if kick { 0 } else { 2 });
        assert!(state.play.paying_kicker.is_none());
        assert_eq!(
            ChoiceSession::replay(w.clone(), run, session.answers())
                .unwrap()
                .state_hash(),
            session.state_hash()
        );
    }
}

/// REQ-CAST-001, REQ-CORE-006. CR 106.6a, 400.7a. Payment attaches effects
/// to the spell, not the mana source or other cards with identical faces.
#[test]
fn req_cast_001_spell_benefits_survive_payment_and_preserve_duration() {
    use crate::effects::{EffectHost, Prohibited};
    use crate::turn::TurnHost;
    for (benefit, ty, haste, protected) in [
        ("creature_haste", "Creature", true, false),
        ("creature_haste_turn:elf", "Creature", true, false),
        ("creature_haste_turn:dragon", "Creature", false, false),
        ("instant_or_sorcery_uncounterable", "Instant", false, true),
        ("instant_or_sorcery_uncounterable", "Creature", false, false),
        ("uncounterable", "Creature", false, true),
    ] {
        let (mut w, source) = world(1, 0);
        become_card(
            &mut w,
            source,
            "Artifact",
            "{0}",
            json!([{
            "kind":"ACTIVATED","abilityId":"charge","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
            "version":1,"params":{"mana":"{G}","spellBenefit":benefit}}]}]),
        );
        let spell = put(&mut w, P1, ZoneKind::Hand);
        let key = w.zones.object(spell).unwrap().card;
        become_card(&mut w, spell, ty, "{G}", json!([]));
        if ty == "Creature" {
            face_mut(&mut w, spell).subtypes = vec!["Elf".into()];
        }
        main_phase(&mut w);
        w.permanents.set_tapped(source, false).unwrap();
        assert_eq!(casts(&w, P1, spell), ["NORMAL"]);
        w.activate_mana_ability(P1, source, "charge").unwrap();
        assert_eq!(w.mana_pool(P1).units()[0].riders[0].id, benefit);
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.take_action(P1, &cast(spell, "NORMAL"), c)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        while let Some(q) = session.pending().cloned() {
            session.submit_default(q.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unsettled payment")
        };
        assert_eq!(
            ChoiceSession::replay(w, run, session.answers())
                .unwrap()
                .state_hash(),
            session.state_hash()
        );
        let mut live = state.clone();
        let stack = live.zones.object_of_card(key).unwrap();
        assert!(live.mana_pool(P1).is_empty());
        assert_eq!(
            live.prohibited(&Prohibited::Counter(stack)),
            protected,
            "{benefit} {ty}"
        );
        let view = crate::interp::InterpEnv::object(&live, stack).unwrap();
        let on_stack = view
            .characteristics
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == "HASTE"));
        assert_eq!(on_stack, haste, "{benefit} {ty}");
        live.resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert!(live.play.protected_spells.is_empty());
        if ty == "Creature" {
            let permanent = live.zones.object_of_card(key).unwrap();
            assert_ne!(stack, permanent);
            assert_eq!(live.has_live_haste(permanent), haste, "{benefit}");
            live.end_of_turn_cleanup().unwrap();
            assert_eq!(live.has_live_haste(permanent), benefit == "creature_haste");
        }
    }
}

/// REQ-CAST-001. CR 401.2, 601.2h. A hidden hand payment moves exactly
/// one eligible card to the specified end of its owner's library.
#[test]
fn req_cast_001_library_payment_observes_owner_choice_and_order() {
    for bottom in [false, true] {
        let (mut w, _) = world(2, 0);
        let card = put(&mut w, P1, ZoneKind::Hand);
        let other = put(&mut w, P1, ZoneKind::Hand);
        let opponent = put(&mut w, P2, ZoneKind::Hand);
        become_card(&mut w, other, "Land", "", json!([]));
        become_card(&mut w, opponent, "Artifact", "{1}", json!([]));
        become_card(
            &mut w,
            card,
            "Instant",
            "{0}",
            json!([
                {"kind":"STATIC","abilityId":"extra","functionsIn":["STACK"],
                 "effects":[{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.extra",
                    "optional":false,"cost":[{"cost":"PUT_IN_LIBRARY","zone":"HAND","bottom":bottom,
                     "selector":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]}]},
                {"kind":"SPELL","abilityId":"body","effect":[
                    {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}
            ]),
        );
        main_phase(&mut w);
        assert!(casts(&w, P1, card).is_empty());
        let [first, last] = [0, 1].map(|_| {
            let id = put(&mut w, P1, ZoneKind::Hand);
            become_card(&mut w, id, "Artifact", "{1}", json!([]));
            id
        });
        let key = w.zones.object(last).unwrap().card;
        assert_eq!(casts(&w, P1, card), ["NORMAL"]);
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.take_action(P1, &cast(card, "NORMAL"), c)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let mut selected = false;
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout.clone();
            if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
                assert!(!selected && q.hidden && q.reveal_to.is_empty());
                assert_eq!((q.min, q.max), (1, 1));
                assert_eq!(candidates.len(), 2);
                assert!(candidates.contains(&first) && candidates.contains(&last));
                for objects in [vec![other], vec![opponent], vec![last, last]] {
                    assert!(
                        q.validate(&ChoiceResponse::SubmitObjectSelection { objects })
                            .is_err()
                    );
                }
                answer = ChoiceResponse::SubmitObjectSelection {
                    objects: vec![last],
                };
                selected = true;
            }
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unsettled library payment")
        };
        assert!(selected);
        assert_eq!(state.play.stack.len(), 1);
        let moved = state.zones.object_of_card(key).unwrap();
        assert_ne!(last, moved);
        let mut expected = w.library(P1);
        if bottom {
            expected.push(moved)
        } else {
            expected.insert(0, moved)
        }
        assert_eq!(state.library(P1), expected);
        assert_eq!(
            ChoiceSession::replay(w, run, session.answers())
                .unwrap()
                .state_hash(),
            session.state_hash()
        );
    }
}

/// REQ-LAYER-005, REQ-CORE-006. CR 611.3a, 702.29, 702.84, 702.97.
/// Static grants apply to cards that enter later. Their selectors
/// never give an opponent an activation from another player's hand.
#[test]
fn req_layer_005_granted_zone_activations_follow_owner_and_cost() {
    let (mut w, _) = world(3, 0);
    let grant = put(&mut w, P1, ZoneKind::Battlefield);
    let ability = |id: &str, zone: &str, change: Value| {
        json!({"kind":"STATIC","abilityId":id,
        "effects":[{"type":"CHAR","layer":"6","modification":change,
            "affected":{"zones":[zone],"op":"AND","conditions":[
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},{"pred":"IS_CREATURE"}
            ]}}]})
    };
    let fixed = |keyword: &str| json!({"op":"ADD_KEYWORD","keyword":keyword,"params":{"cost":{"cost":"PAY_MANA","mana":"{1}"}}});
    become_card(
        &mut w,
        grant,
        "Artifact",
        "{3}",
        json!([
            ability("test.cycling", "HAND", fixed("CYCLING")),
            ability("test.unearth", "GRAVEYARD", fixed("UNEARTH")),
            ability(
                "test.scavenge",
                "GRAVEYARD",
                json!({"op":"GRANT_SCAVENGE_AT_MANA_COST"})
            )
        ]),
    );
    main_phase(&mut w);
    w.rebuild_statics().unwrap();
    let card = put(&mut w, P1, ZoneKind::Hand);
    let other = put(&mut w, P2, ZoneKind::Hand);
    let wrong = put(&mut w, P1, ZoneKind::Hand);
    let target = put(&mut w, P1, ZoneKind::Battlefield);
    for id in [card, other, target] {
        become_card(&mut w, id, "Creature", "{2}", json!([]));
    }
    become_card(&mut w, wrong, "Artifact", "{1}", json!([]));
    let actual = w.zones.object(card).unwrap().card;
    let actions = |w: &World, p: PlayerId, id: ObjectId| {
        w.priority_actions(p)
            .into_iter()
            .filter(|a| matches!(a,ChoiceResponse::Activate{object,..} if *object==id))
            .collect::<Vec<_>>()
    };
    assert!(actions(&w, P1, card).is_empty());
    add_mana(&mut w, 1);
    assert!(actions(&w, P1, wrong).is_empty());
    assert!(actions(&w, P2, card).is_empty());
    assert!(w.activated_abilities(other, None).is_empty());
    let [cycle]: [ChoiceResponse; 1] = actions(&w, P1, card).try_into().unwrap();
    let mut c = ChoiceContext::auto_default();
    w.take_action(P1, &cycle, &mut c).unwrap();
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
    w.resolve_top(&mut c).unwrap();
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 2);
    let yard = w.zones.object_of_card(actual).unwrap();
    assert_eq!(
        w.zones.object(yard).unwrap().zone.kind(),
        ZoneKind::Graveyard
    );
    let available = w.activated_abilities(yard, None);
    let scavenge = available
        .iter()
        .find(|a| w.is_keyword_activation(yard, &a.base.ability_id, "SCAVENGE"))
        .expect("granted scavenge");
    assert_eq!(json!(scavenge.cost[0])["mana"], "{2}");
    add_mana(&mut w, 1);
    let [unearth]: [ChoiceResponse; 1] = actions(&w, P1, yard).try_into().unwrap();
    let mut paid = w.clone();
    add_mana(&mut paid, 1);
    assert_eq!(actions(&paid, P1, yard).len(), 2);
    paid.move_card(
        grant,
        ZoneKind::Graveyard,
        None,
        crate::events::ZoneChangeCause::Other,
    )
    .unwrap();
    paid.refresh_rules().unwrap();
    assert!(actions(&paid, P1, yard).is_empty());
    w.take_action(P1, &unearth, &mut c).unwrap();
    w.resolve_top(&mut c).unwrap();
    let returned = w.zones.object_of_card(actual).unwrap();
    assert!(w.permanents.get(returned).is_some());
    assert!(w.activated_abilities(returned, None).is_empty());
}

/// REQ-CAST-001. CR 602.2, 602.2a. The activating player pays and
/// controls the ability. Never draw cards from the controller's hand.
#[test]
fn req_cast_001_shared_activation_uses_only_the_activators_hand() {
    let (mut w, source) = world(1, 1);
    become_card(
        &mut w,
        source,
        "Artifact",
        "{4}",
        json!([{
            "kind":"ACTIVATED","abilityId":"use","activators":"ANY_PLAYER",
            "cost":[{"cost":"DISCARD","selector":{"zones":["HAND"]},"count":{"LITERAL":1}}],
            "limits":[{"perTurn":1}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]
        }]),
    );
    main_phase(&mut w);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "use".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    assert!(!w.priority_actions(P2).contains(&action));
    let mine = w.zones.contents(ZoneId::Hand(P1));
    let first = put(&mut w, P2, ZoneKind::Hand);
    let second = put(&mut w, P2, ZoneKind::Hand);
    assert!(w.priority_actions(P2).contains(&action));
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(P2, &action, c);
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let mut picked = false;
    while let Some(q) = session.pending().cloned() {
        let mut answer = q.default_on_timeout.clone();
        if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
            assert_eq!(q.chooser, P2);
            assert!(q.hidden && q.reveal_to.is_empty());
            assert_eq!(candidates.len(), 2);
            assert!(candidates.contains(&first) && candidates.contains(&second));
            assert!(
                q.validate(&ChoiceResponse::SubmitObjectSelection {
                    objects: mine.clone()
                })
                .is_err()
            );
            answer = ChoiceResponse::SubmitObjectSelection {
                objects: vec![second],
            };
            picked = true;
        }
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("incomplete activation")
    };
    assert!(picked);
    assert_eq!(state.zones.contents(ZoneId::Hand(P1)), mine);
    assert_eq!(state.zones.contents(ZoneId::Hand(P2)), vec![first]);
    assert_eq!(state.live_controller(source), Some(P1));
    let mut state = state.clone();
    state
        .resolve_top(&mut ChoiceContext::auto_default())
        .unwrap();
    assert_eq!(state.game.player(P2).unwrap().life(), 24);
    assert_eq!(state.game.player(P1).unwrap().life(), 20);
    assert!(!state.priority_actions(P1).contains(&action));
    assert_eq!(
        ChoiceSession::replay(w, run, session.answers())
            .unwrap()
            .state_hash(),
        session.state_hash()
    );
}

/// REQ-CAST-001. CR 108.3, 109.4, 602.2. Ownership stays fixed while
/// the enchanted creature's controller is read each time.
#[test]
fn req_cast_001_owner_and_enchanted_activation_permissions_follow_live_control() {
    use crate::permanent::AttachTarget;
    let (mut w, source) = world(2, 0);
    let body = put(&mut w, P2, ZoneKind::Battlefield);
    become_card(&mut w, body, "Creature", "{2}", json!([]));
    let abilities = ["OWNER", "ENCHANTED_CONTROLLER"].map(|who| {
        json!({
            "kind":"ACTIVATED","abilityId":who,"activators":who,
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]
        })
    });
    become_card(&mut w, source, "Enchantment", "{1}", json!(abilities));
    face_mut(&mut w, source).subtypes = vec!["Aura".into()];
    main_phase(&mut w);
    let [owner, enchanted] =
        ["OWNER", "ENCHANTED_CONTROLLER"].map(|who| ChoiceResponse::Activate {
            object: source,
            ability_id: who.into(),
        });
    assert!(w.priority_actions(P1).contains(&owner));
    assert!(!w.priority_actions(P1).contains(&enchanted));
    w.permanents
        .attach(source, AttachTarget::Permanent(body))
        .unwrap();
    assert!(w.priority_actions(P2).contains(&enchanted));
    assert!(!w.priority_actions(P2).contains(&owner));
    for (id, player) in [(source, P2), (body, P1)] {
        let ctx = environment::context(player, id);
        let take: fineprint_dsl::effect::Instruction = serde_json::from_value(
            json!({"op":"GAIN_CONTROL","objects":{"ref":"SELF"},"duration":{"kind":"PERMANENT"}}),
        )
        .unwrap();
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &take)
            .unwrap();
    }
    assert!(w.priority_actions(P1).contains(&owner));
    assert!(w.priority_actions(P1).contains(&enchanted));
    assert!(!w.priority_actions(P2).contains(&owner));
    assert!(!w.priority_actions(P2).contains(&enchanted));
}

/// REQ-DSL-014, REQ-CAST-001. CR 602.5b, 702.6. Timing grants apply
/// only to equip. Activation usage and the intrinsic price stay local.
#[test]
fn req_cast_001_equip_timing_preserves_per_instance_cost_and_usage() {
    let (mut w, id) = world(1, 0);
    let mut restricted = equip("limited", false);
    restricted["params"]["perTurn"] = json!(1);
    restricted["params"]["cost"][0]["mana"] = json!("{1}");
    restricted["params"]["activationPrice"] = json!({"op":"REDUCE","amount":{"LITERAL":1}});
    become_card(
        &mut w,
        id,
        "Artifact",
        "{1}",
        json!([restricted,equip("free",false),
            {"kind":"ACTIVATED","abilityId":"other","timing":"SORCERY",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}
        ]),
    );
    face_mut(&mut w, id).subtypes = vec!["Equipment".into()];
    let target = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(&mut w, target, "Creature", "{1}", json!([]));
    w.game.set_active_player(Some(P2)).unwrap();
    w.game.set_turn_number(2);
    w.begin_turn(P2).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    let [limited, free, other] =
        ["limited.k0", "free.k0", "other"].map(|name| ChoiceResponse::Activate {
            object: id,
            ability_id: name.into(),
        });
    assert!(!w.priority_actions(P1).contains(&limited));
    let grant = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(
        &mut w,
        grant,
        "Enchantment",
        "{2}",
        json!([{
            "kind":"STATIC","abilityId":"permission","effects":[{"type":"RULE",
            "kind":"TIMING_PERMISSION","action":"EQUIP","timing":"INSTANT","players":{"ref":"CONTROLLER"}}]
        }]),
    );
    w.play.rules = w.live_rules().unwrap();
    let actions = w.priority_actions(P1);
    assert!(actions.contains(&limited) && actions.contains(&free));
    assert!(!actions.contains(&other));
    let mut ctx = ChoiceContext::auto_default();
    w.perform(P1, &limited, &mut ctx).unwrap();
    w.resolve_top(&mut ctx).unwrap();
    assert_eq!(
        w.permanents.attached_to(id),
        Some(crate::permanent::AttachTarget::Permanent(target))
    );
    assert!(!w.priority_actions(P1).contains(&limited));
    assert!(w.priority_actions(P1).contains(&free));
}

/// REQ-CAST-001. CR 601.2c/f, 602.2b, 702.6. A second eligible
/// permanent can make equip affordable only when that target is chosen.
#[test]
fn req_cast_001_price_per_target_locks_the_chosen_power() {
    let (mut w, source) = world(1, 0);
    let mut keyword = equip("equip", false);
    keyword["params"]["cost"][0]["mana"] = json!("{4}");
    keyword["params"]["activationPrice"] = json!({"onTarget":true,"op":"REDUCE","amount":{"ATTR":{"ref":"TARGET","slot":0,"attr":"POWER"}}});
    become_card(&mut w, source, "Artifact", "{0}", json!([keyword]));
    face_mut(&mut w, source).subtypes = vec!["Equipment".into()];
    let low = put(&mut w, P1, ZoneKind::Battlefield);
    let high = put(&mut w, P1, ZoneKind::Battlefield);
    for (id, power) in [(low, 1), (high, 3)] {
        face_mut(&mut w, id).power = Some(fineprint_dsl::card::ValueExpressionAST::Literal(power));
    }
    main_phase(&mut w);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "equip.k0".into(),
    };
    assert!(!w.priority_actions(P1).contains(&action));
    add_mana(&mut w, 1);
    assert!(w.priority_actions(P1).contains(&action));
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(P1, &action, c);
    for (id, succeeds) in [(low, false), (high, true)] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let mut picked = false;
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout;
            if let ChoiceResponse::SelectTargets { targets } = &mut answer {
                *targets = vec![vec![ChoiceTarget::Object(id)]];
                picked = true;
            }
            session.submit(q.request_id, answer).unwrap();
        }
        assert!(picked);
        let Status::Done { state, .. } = session.status() else {
            panic!("missing activation")
        };
        assert_eq!(state.play.reversed, !succeeds);
        assert_eq!(state.play.stack.is_empty(), !succeeds);
        assert_eq!(state.mana_pool(P1).is_empty(), succeeds);
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-CAST-001, REQ-EVENT-002. CR 106.6a, 603.7. One delayed
/// trigger per matching unit, placed after the spell is cast even
/// when the source left play. Unspent units stay in the pool.
#[test]
fn req_cast_001_mana_spending_triggers_wait_and_replay() {
    use crate::triggers::TriggerOrigin;
    for (kind, limit, matches) in [
        ("Instant", "spell:instant", true),
        ("Instant", "spell:mv-ge:2", true),
        ("Instant", "spell:mv-ge:3", false),
        ("Sorcery", "spell:instant", false),
    ] {
        let (mut w, source) = world(3, 0);
        let id = put(&mut w, P1, ZoneKind::Hand);
        become_card(&mut w, id, kind, "{G}{G}", json!([]));
        let key = format!("trigger:gain:3:{limit}");
        become_card(
            &mut w,
            source,
            "Artifact",
            "{0}",
            json!([{
            "kind":"ACTIVATED","abilityId":"charge","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
            "version":1,"params":{"mana":"{G}{G}{G}","spellBenefit":key}}]}]),
        );
        main_phase(&mut w);
        w.permanents.set_tapped(source, false).unwrap();
        assert_eq!(casts(&w, P1, id), ["NORMAL"]);
        w.activate_mana_ability(P1, source, "charge").unwrap();
        assert!(w.play.waiting.is_empty());
        assert_eq!(w.mana_pool(P1).len(), 3);
        w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.take_action(P1, &cast(id, "NORMAL"), c)?;
            assert_eq!(w.mana_pool(P1).len(), 1);
            assert_eq!(w.game.player(P1).unwrap().life(), 20);
            let count = if matches { 2 } else { 0 };
            assert_eq!(w.play.waiting.len(), count);
            for (pending, _) in &w.play.waiting {
                assert_eq!(pending.source, Some(source));
                assert_eq!(pending.controller, P1);
                assert_eq!(pending.origin, TriggerOrigin::Delayed);
            }
            assert_eq!(w.place_triggers(&[P1, P2], c)?.stacked.len(), count);
            for i in 0..count {
                assert_eq!(w.play.stack.len(), 1 + count - i);
                w.resolve_top(c)?;
            }
            assert_eq!(w.play.stack.len(), 1);
            assert_eq!(
                w.game.player(P1).unwrap().life(),
                if matches { 26 } else { 20 }
            );
            Ok(())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        while let Some(q) = session.pending().cloned() {
            session.submit_default(q.request_id).unwrap();
        }
        assert!(matches!(session.status(), Status::Done { .. }));
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-015. Native parameters reject partial instructions and
/// nonsensical subjects. A delayed trigger never changes the restriction.
#[test]
fn req_cast_001_mana_spending_triggers_are_validated() {
    use fineprint_dsl::effect::NativeEffectAST;
    for (label, valid) in [
        ("trigger:scry:3:spell:creature:wizard", true),
        ("trigger:surveil:1:spell:artifact", true),
        ("trigger:draw:1:spell:mv-ge:4", true),
        ("trigger:gain:2:ability", false),
        ("trigger:gain:0:spell", false),
        ("trigger:gain:1:spell:mv-ge:-2", false),
        ("trigger:gain:01:spell:instant", false),
        ("trigger:scry:2:spell:creature:invalid_kind", false),
        ("trigger:unknown:1:spell", false),
        ("trigger:gain:2:spell:instant:extra", false),
    ] {
        let mut native = NativeEffectAST::new("native.mana.add", 1);
        native.params.insert("mana".into(), json!("{G}"));
        native.params.insert("spellBenefit".into(), json!(label));
        native
            .params
            .insert("spendOnly".into(), json!("spell:artifact"));
        let parsed = World::mana_restriction(&native, true);
        assert_eq!(parsed.is_ok(), valid, "{label}");
        if valid {
            assert!(parsed.unwrap().unwrap().tags().contains("spell:artifact"));
        }
    }
}

/// REQ-CAST-001, REQ-DSL-015. CR 106.6, 603.7d, 734.1. Spending
/// restrictions and delayed triggers are separate properties. The
/// producing ability's controller need not be the mana recipient.
#[test]
fn req_cast_001_mana_spending_triggers_reject_wrong_payer_and_reversal() {
    use fineprint_dsl::effect::Instruction;
    let (mut w, source) = world(3, 1);
    become_card(&mut w, source, "Artifact", "{0}", json!([]));
    let spell = w.zones.contents(ZoneId::Hand(P1))[0];
    become_card(&mut w, spell, "Instant", "{X}{1}", x_spell());
    let other = put(&mut w, P2, ZoneKind::Battlefield);
    main_phase(&mut w);
    let mut c = ChoiceContext::auto_default();
    let grant: Instruction = serde_json::from_value(json!({
        "op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
        "params":{"mana":"{G}{G}{G}","player":{"ref":"EACH_OPPONENT"},
        "spendOnly":"spell:instant","spellBenefit":"trigger:draw:1:spell:instant"}
    }))
    .unwrap();
    let ctx = w.linked_context(P2, other);
    w.instruction(&mut c, &ctx, &grant).unwrap();
    assert_eq!(w.mana_pool(P1).len(), 3);
    let failed = act(w.clone(), cast(spell, "NORMAL"), 1, |_, _| {});
    assert!(failed.play.reversed);
    assert_eq!(failed.mana_pool(P1), w.mana_pool(P1));
    assert!(failed.play.waiting.is_empty());
    let casted = act(w, cast(spell, "NORMAL"), 2, |_, _| {});
    assert!(!casted.play.reversed);
    assert!(casted.mana_pool(P1).is_empty());
    assert!(casted.play.waiting.is_empty());
}

/// REQ-CAST-001. CR 601.2f, 601.2i, 611.2a.
/// Repeated previews cannot spend a reduction. All matching reductions
/// are spent together, independently from other continuous effects.
#[test]
fn req_cast_001_temporary_prices_follow_the_next_matching_spell() {
    use crate::turn::TurnHost;
    let (mut w, source) = world(1, 0);
    become_card(&mut w, source, "Artifact", "{0}", json!([]));
    main_phase(&mut w);
    // A different effect is already registered when the next-spell
    // prices arrive. It must survive consumption and end-of-turn cleanup.
    let unrelated = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"PERMANENT"},"effects":[{"type":"RULE",
            "kind":"COST_REDUCTION","players":{"ref":"CONTROLLER"},
            "objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
            "genericAmount":{"LITERAL":1},"nextCast":true}]}))
    .unwrap();
    let ctx = w.linked_context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &unrelated)
        .unwrap();
    for next in [true, true, false] {
        let mut rule = json!({"type":"RULE","kind":"COST_REDUCTION","players":{"ref":"CONTROLLER"},
            "objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
            "genericAmount":{"LITERAL":1}});
        if next {
            rule["nextCast"] = json!(true);
        }
        let change=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":if next {"PERMANENT"} else {"UNTIL_END_OF_TURN"}},"effects":[rule]})).unwrap();
        let ctx = w.linked_context(P1, source);
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &change)
            .unwrap();
    }
    let other = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, other, "Sorcery", "{0}", json!([]));
    w.refresh_rules().unwrap();
    let mut w = act(w, cast(other, "NORMAL"), 0, |_, _| {});
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    let first = put(&mut w, P1, ZoneKind::Hand);
    let second = put(&mut w, P1, ZoneKind::Hand);
    let third = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, first, "Instant", "{3}", json!([]));
    become_card(&mut w, second, "Instant", "{2}", json!([]));
    become_card(&mut w, third, "Instant", "{1}", json!([]));
    w.refresh_rules().unwrap();
    assert_eq!(casts(&w, P1, first), ["NORMAL"]);
    assert_eq!(casts(&w, P1, second), ["NORMAL"]);
    let mut w = act(w, cast(first, "NORMAL"), 0, |_, _| {});
    assert!(!w.play.reversed);
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    w.refresh_rules().unwrap();
    assert!(casts(&w, P1, second).is_empty());
    assert_eq!(casts(&w, P1, third), ["NORMAL"]);
    w.end_of_turn_cleanup().unwrap();
    w.refresh_rules().unwrap();
    assert!(casts(&w, P1, third).is_empty());
    let artifact = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, artifact, "Artifact", "{1}", json!([]));
    w.refresh_rules().unwrap();
    assert_eq!(casts(&w, P1, artifact), ["NORMAL"]);
}

/// REQ-CAST-001. CR 601.2, 608.2h, 730. A failed proposal
/// preserves the price and the original resolution's value of X.
#[test]
fn req_cast_001_temporary_prices_survive_reversal_and_freeze_x() {
    let (mut w, source) = world(1, 1);
    become_card(&mut w, source, "Artifact", "{0}", json!([]));
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).unwrap().card;
    become_card(&mut w, object, "Instant", "{X}{1}", x_spell());
    put(&mut w, P2, ZoneKind::Battlefield);
    main_phase(&mut w);
    let change = serde_json::from_value(
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[{
            "type":"RULE","kind":"COST_INCREASE","players":{"ref":"CONTROLLER"},
            "objects":{"zones":["STACK"]},"genericAmount":"X","nextCast":true
        }]}),
    )
    .unwrap();
    let mut ctx = w.linked_context(P1, source);
    ctx.x = Some(1);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &change)
        .unwrap();
    w.refresh_rules().unwrap();
    add_mana(&mut w, 3);
    assert!(casts(&w, P1, object).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    let failed = act(w, cast(object, "NORMAL"), 1, |_, _| {});
    assert!(failed.play.reversed);
    let back = failed.zones.object_of_card(card).unwrap();
    let done = act(failed, cast(back, "NORMAL"), 2, |_, _| {});
    assert!(!done.play.reversed);
    assert!(done.mana_pool(P1).is_empty());
}

/// REQ-CAST-001, REQ-LAYER-003. CR 118.9a, 601.2. A price
/// belongs to its source, not to the card that was cast.
#[test]
fn req_cast_001_temporary_prices_use_each_grant_independently() {
    for grants in [1, 2] {
        let (mut w, _) = world(0, 0);
        let mut ids = Vec::new();
        for _ in 0..grants {
            let source = put(&mut w, P1, ZoneKind::Battlefield);
            ids.push(source);
            become_card(
                &mut w,
                source,
                "Artifact",
                "{1}",
                json!([{
                "kind":"STATIC","abilityId":"intro","effects":[{
                "type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
                "oncePerTurn":"EACH","players":{"ref":"CONTROLLER"},
                "castOrigin":"HAND","spells":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
                "cost":[{"cost":"PAY_MANA","mana":"{0}"}]}]}]),
            );
        }
        let cards = [0, 1, 2].map(|_| put(&mut w, P1, ZoneKind::Hand));
        for id in cards {
            become_card(&mut w, id, "Instant", "{5}", json!([]));
        }
        main_phase(&mut w);
        for (index, id) in cards.iter().copied().take(grants).enumerate() {
            assert_eq!(casts(&w, P1, id), ["ALTERNATIVE"]);
            w = act(w, cast(id, "ALTERNATIVE"), 0, |_, _| {});
            assert!(!w.play.reversed);
            assert_eq!(
                ids.iter()
                    .filter(|&&source| w
                        .play
                        .used_turn
                        .contains_key(&(source, "turn.accepted.price.intro.grant".to_owned())))
                    .count(),
                index + 1
            );
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            w.refresh_rules().unwrap();
        }
        assert!(casts(&w, P1, cards[2]).is_empty());
        main_phase(&mut w);
        assert_eq!(casts(&w, P1, cards[2]), ["ALTERNATIVE"]);
    }
}

/// REQ-CAST-001. CR 107.3b, 202.3, 601.2. Test the exact
/// generic price, as well as a nonmana alternative on the same spell.
#[test]
fn req_cast_001_temporary_prices_read_spell_mana_value() {
    for life in [false, true] {
        let (mut w, source) = world(1, 0);
        let payment = if life {
            json!({"cost":"PAY_LIFE","amount":"X"})
        } else {
            json!({"cost":"PAY_MANA","mana":"{X}"})
        };
        become_card(
            &mut w,
            source,
            "Artifact",
            "{0}",
            json!([{
            "kind":"STATIC","abilityId":"flexible","effects":[{
            "type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
            "players":{"ref":"CONTROLLER"},"spells":{"zones":["STACK"]},
            "useManaValue":true,"cost":[payment]}]}]),
        );
        let id = put(&mut w, P1, ZoneKind::Hand);
        become_card(&mut w, id, "Instant", "{1}{R}{G}", json!([]));
        main_phase(&mut w);
        if !life {
            add_mana(&mut w, 2);
            assert!(casts(&w, P1, id).is_empty());
            add_mana(&mut w, 1);
        }
        assert!(casts(&w, P1, id).iter().any(|mode| mode == "ALTERNATIVE"));
        let before = w.game.player(P1).unwrap().life();
        let w = act(w, cast(id, "ALTERNATIVE"), 0, |_, _| {});
        assert!(!w.play.reversed);
        assert_eq!(
            before - w.game.player(P1).unwrap().life(),
            if life { 3 } else { 0 }
        );
        assert!(w.mana_pool(P1).is_empty());
    }
}

/// REQ-CAST-001, REQ-CORE-006. CR 106.6, 609.4. Flexibility
/// affects what a payment can satisfy. Colorless requirements
/// still distinguish any color from any type.
#[test]
fn req_cast_001_temporary_prices_spending_permissions_keep_scope_and_restrictions() {
    use crate::mana::ManaRestriction;
    for (kind, mana, scope, restricted, allowed) in [
        ("ANY_COLOR", "{R}", "spell:instant", false, true),
        ("ANY_COLOR", "{C}", "spell:instant", false, false),
        ("ANY_TYPE", "{C}", "spell:instant", false, true),
        ("ANY_TYPE", "{C}", "spell:creature", false, false),
        ("ANY_TYPE", "{R}", "spell:instant", true, false),
    ] {
        let (mut w, source) = world(1, 0);
        become_card(
            &mut w,
            source,
            "Artifact",
            "{2}",
            json!([{
            "kind":"STATIC","abilityId":"flexible","effects":[
                {"type":"RULE","kind":"MANA_RULE","action":"SPEND_AS","players":{"ref":"CONTROLLER"},"as":kind,"purposes":scope}]}]),
        );
        let id = put(&mut w, P1, ZoneKind::Hand);
        become_card(&mut w, id, "Instant", mana, json!([]));
        main_phase(&mut w);
        let unit = ManaUnit::new(ManaType::Green, source);
        w.mana_pool_mut(P1).add(if restricted {
            unit.restricted(ManaRestriction::only_for(["ability"]))
        } else {
            unit
        });
        assert_eq!(
            casts(&w, P1, id) == ["NORMAL"],
            allowed,
            "{kind} {mana} {scope}"
        );
        if allowed {
            let done = act(w, cast(id, "NORMAL"), 0, |_, _| {});
            assert!(!done.play.reversed);
            assert!(done.mana_pool(P1).is_empty());
        }
    }
}

/// REQ-CAST-001, CR 115.3, 601.2c, 608.2b. A creature with two
/// subtypes can be selected with either of two otherwise disjoint
/// candidates. A type change can invalidate the selection on resolution.
#[test]
fn req_cast_001_shared_targets_rechecked_at_resolution() {
    let (mut w, first) = world(2, 1);
    let second = put(&mut w, P2, ZoneKind::Battlefield);
    let third = put(&mut w, P1, ZoneKind::Battlefield);
    for (id, ty) in [(first, "Bird"), (second, "Elf"), (third, "Human")] {
        face_mut(&mut w, id).subtypes = vec![ty.into()];
    }
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let body = json!([{"kind":"SPELL","abilityId":"pair","targets":[{
        "slot":0,"min":2,"max":2,"group":"SHARED_CREATURE_TYPE",
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}
    }],"effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    become_card(&mut w, object, "Instant", "{0}", body);
    main_phase(&mut w);
    assert!(casts(&w, P1, object).is_empty());
    face_mut(&mut w, second).subtypes = vec!["Human".into(), "Bird".into()];
    assert_eq!(casts(&w, P1, object), ["NORMAL"]);
    let action = cast(object, "NORMAL");
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.take_action(P1, &action, c)
    })
    .unwrap();
    let mut selected = false;
    while let Some(q) = session.pending().cloned() {
        let answer = if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
            let s = &slots[0];
            assert!(!s.compatible(&[first, third].map(ChoiceTarget::Object)));
            assert!(s.compatible(&[second, third].map(ChoiceTarget::Object)));
            assert!(s.compatible(&[first, second].map(ChoiceTarget::Object)));
            selected = true;
            ChoiceResponse::SelectTargets {
                targets: vec![vec![
                    ChoiceTarget::Object(first),
                    ChoiceTarget::Object(second),
                ]],
            }
        } else {
            q.default_on_timeout
        };
        session.submit(q.request_id, answer).unwrap();
    }
    assert!(selected);
    let Status::Done { state, .. } = session.status() else {
        panic!("cast interrupted")
    };
    for changed in [false, true] {
        let mut active = state.clone();
        if changed {
            face_mut(&mut active, second).subtypes = vec!["Human".into()];
        }
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(active.permanents.get(first).is_some(), changed);
        assert_eq!(active.permanents.get(second).is_some(), changed);
        assert!(active.permanents.get(third).is_some());
    }
}

/// REQ-CAST-001. CR 202.3, 601.2c, 608.2b. Two legal objects need
/// not be legal together. Re-evaluate the sum when a face changes.
#[test]
fn req_cast_001_target_totals_constrain_the_spell_and_resolution() {
    let (mut w, first) = world(2, 1);
    let second = put(&mut w, P2, ZoneKind::Battlefield);
    let third = put(&mut w, P2, ZoneKind::Battlefield);
    let fourth = put(&mut w, P1, ZoneKind::Battlefield);
    for (id, cost) in [
        (first, "{1}"),
        (second, "{2}"),
        (third, "{3}"),
        (fourth, "{4}"),
    ] {
        become_card(&mut w, id, "Creature", cost, json!([]));
    }
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let body = json!([{"kind":"SPELL","abilityId":"limits","targets":[{
        "slot":0,"min":0,"max":3,"total":{"metric":"MANA_VALUE","max":{"LITERAL":3}},
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}
    }],"effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    become_card(&mut w, object, "Instant", "{0}", body);
    main_phase(&mut w);
    let action = cast(object, "NORMAL");
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.take_action(P1, &action, c)
    })
    .unwrap();
    let mut selected = false;
    while let Some(q) = session.pending().cloned() {
        let answer = if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
            let s = &slots[0];
            assert!(!s.legal.contains(&ChoiceTarget::Object(fourth)));
            assert!(s.compatible(&[third].map(ChoiceTarget::Object)));
            assert!(!s.compatible(&[first, third].map(ChoiceTarget::Object)));
            assert!(s.compatible(&[first, second].map(ChoiceTarget::Object)));
            selected = true;
            ChoiceResponse::SelectTargets {
                targets: vec![vec![
                    ChoiceTarget::Object(first),
                    ChoiceTarget::Object(second),
                ]],
            }
        } else {
            q.default_on_timeout
        };
        session.submit(q.request_id, answer).unwrap();
    }
    assert!(selected);
    let Status::Done { state, .. } = session.status() else {
        panic!("cast interrupted")
    };
    for changed in [false, true] {
        let mut active = state.clone();
        if changed {
            face_mut(&mut active, second).mana_cost = ManaCostDSL::parse("{3}").ok();
        }
        active
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(active.permanents.get(first).is_some(), changed);
        assert_eq!(active.permanents.get(second).is_some(), changed);
        assert!(active.permanents.get(third).is_some());
    }
}

/// REQ-CAST-001, REQ-LAYER-005. CR 400.7a, 613.1e, 707.2.
/// Changing a spell persists on its permanent but does not affect copies.
#[test]
fn req_cast_001_mixed_spell_and_permanent_target_tracks_only_the_original() {
    use crate::interp::{InterpEnv, Referent};
    use fineprint_dsl::card::ColorBitmask;
    let (mut w, source) = world(1, 1);
    let original = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(original).unwrap().card;
    become_card(&mut w, original, "Artifact", "{0}", json!([]));
    main_phase(&mut w);
    let mut live = act(w, cast(original, "NORMAL"), 0, |_, _| {});
    let spell = live.zones.object_of_card(card).unwrap();
    let target = serde_json::from_value(json!({"slot":0,"min":1,"max":1,
        "selector":{"zones":["BATTLEFIELD","STACK"],"pred":"IS_CARD_OR_TOKEN"}}))
    .unwrap();
    let mut ctx = environment::context(P2, source);
    let choices = live.raw_candidates(&ctx, &target);
    assert!(choices.contains(&ChoiceTarget::Object(spell)));
    assert!(choices.contains(&ChoiceTarget::Object(source)));
    assert!(
        !live
            .raw_candidates(&environment::context(P1, spell), &target)
            .contains(&ChoiceTarget::Object(spell))
    );
    ctx.targets = vec![Some(Referent::Object(spell))];
    let mut c = ChoiceContext::auto_default();
    let set = serde_json::from_value(
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"CHAR","layer":"5","affected":{"ref":"TARGET","slot":0},
        "modification":{"op":"SET_COLORS","colors":["R"]}}]}),
    )
    .unwrap();
    live.instruction(&mut c, &ctx, &set).unwrap();
    let red = |w: &World, id| {
        InterpEnv::object(w, id).unwrap().characteristics.colors == ColorBitmask::RED
    };
    assert!(red(&live, spell));
    let mut returned = live.clone();
    let bounce = serde_json::from_value(
        json!({"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"HAND"}),
    )
    .unwrap();
    returned.instruction(&mut c, &ctx, &bounce).unwrap();
    assert!(returned.stack_is_empty());
    let hand = returned.zones.object_of_card(card).unwrap();
    assert_eq!(returned.zones.object(hand).unwrap().zone, ZoneId::Hand(P1));
    assert!(!red(&returned, hand));
    let copy = serde_json::from_value(
        json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}),
    )
    .unwrap();
    live.instruction(&mut c, &ctx, &copy).unwrap();
    let duplicate = live.play.stack.last().unwrap().id;
    assert_ne!(duplicate, spell);
    assert!(!red(&live, duplicate));
    live.resolve_top(&mut c).unwrap();
    live.resolve_top(&mut c).unwrap();
    let entered = live.zones.object_of_card(card).unwrap();
    assert_ne!(entered, spell);
    assert!(red(&live, entered));
}

/// REQ-CAST-001. CR 601.2i, 701.6. A failed or unrelated proposal
/// cannot use a next-spell protection. A copied spell is not cast.
#[test]
fn req_cast_001_protected_cast_observes_the_exact_spell() {
    use crate::effects::{EffectHost, Prohibited};
    use crate::interp::Referent;
    for guard in ["nextCast", "castThisTurn"] {
        let (mut w, source) = world(1, 0);
        become_card(&mut w, source, "Artifact", "{0}", json!([]));
        main_phase(&mut w);
        let effect = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[{
            "type":"RULE","kind":"PROHIBITION","players":{"ref":"CONTROLLER"},
            "action":"COUNTER",(guard):true,
            "objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}}}]}))
        .unwrap();
        let mut c = ChoiceContext::auto_default();
        let mut ctx = w.linked_context(P1, source);
        w.instruction(&mut c, &ctx, &effect).unwrap();
        w.refresh_rules().unwrap();
        for (ty, expected) in [
            ("Sorcery", false),
            ("Instant", true),
            ("Instant", guard == "castThisTurn"),
        ] {
            let subject = put(&mut w, P1, ZoneKind::Hand);
            become_card(&mut w, subject, ty, "{0}", json!([]));
            w = act(w, cast(subject, "NORMAL"), 0, |_, _| {});
            let id = w.play.stack.last().unwrap().id;
            assert_eq!(w.prohibited(&Prohibited::Counter(id)), expected);
            ctx.targets = vec![Some(Referent::Object(id))];
            let copy = serde_json::from_value(
                json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}),
            )
            .unwrap();
            w.instruction(&mut c, &ctx, &copy).unwrap();
            let other = w.play.stack.last().unwrap().id;
            assert_ne!(other, id);
            assert!(!w.prohibited(&Prohibited::Counter(other)));
            let fixed = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"PERMANENT"},"effects":[{"type":"RULE","kind":"PROHIBITION",
                "action":"COUNTER","objects":{"ref":"TARGET","slot":0}}]}))
            .unwrap();
            ctx.targets = vec![Some(Referent::Object(other))];
            w.instruction(&mut c, &ctx, &fixed).unwrap();
            assert!(w.prohibited(&Prohibited::Counter(other)));
            assert_eq!(w.prohibited(&Prohibited::Counter(id)), expected);
            w.resolve_top(&mut c).unwrap();
            w.resolve_top(&mut c).unwrap();
            assert!(!w.play.protected_spells.contains(&id));
        }
    }
}

/// REQ-CAST-001. CR 202.3e and 608.2h. A countered spell's controller
/// and mana value with X come from the stack object, not the new card.
#[test]
fn req_cast_001_stack_information_after_countering_retains_x() {
    use crate::interp::{InterpEnv, Referent};
    let (mut w, source) = world(1, 1);
    let hand = w.zones.contents(ZoneId::Hand(P1))[0];
    become_card(&mut w, hand, "Artifact", "{X}{1}", json!([]));
    main_phase(&mut w);
    add_mana(&mut w, 4);
    let mut w = act(w, cast(hand, "NORMAL"), 3, |_, _| {});
    let spell = w.play.stack.last().unwrap().id;
    assert_eq!(InterpEnv::object(&w, spell).unwrap().mana_value, 4);
    let mut ctx = environment::context(P2, source);
    ctx.targets = vec![Some(Referent::Object(spell))];
    let mut c = ChoiceContext::auto_default();
    let mut subject = json!({"ref":"TARGET","slot":0});
    let counter = serde_json::from_value(json!({"op":"COUNTER_SPELL","objects":subject})).unwrap();
    w.instruction(&mut c, &ctx, &counter).unwrap();
    assert!(w.stack_is_empty());
    let card = w.zones.contents(ZoneId::Graveyard(P1))[0];
    assert_ne!(card, spell);
    assert_eq!(InterpEnv::object(&w, card).unwrap().mana_value, 1);
    let player = json!({"ref":"CONTROLLER_OF","of":subject});
    subject["attr"] = json!("MANA_VALUE");
    let loss =
        serde_json::from_value(json!({"op":"LOSE_LIFE","player":player,"amount":{"ATTR":subject}}))
            .unwrap();
    let start = w.game.player(P1).unwrap().life();
    w.instruction(&mut c, &ctx, &loss).unwrap();
    assert_eq!(w.game.player(P1).unwrap().life(), start - 4);
}

/// REQ-DSL-010. CR 400.7, 608.2h, 701.21a. The departure can
/// include the source itself. Moving its new card again cannot change
/// the amount or make the old object a legal destination.
#[test]
fn req_dsl_010_sacrificed_identity_survives_a_second_move() {
    let (mut w, source) = world(1, 0);
    become_card(&mut w, source, "Creature", "{4}", json!([]));
    let card = w.zones.object(source).unwrap().card;
    let ctx = environment::context(P1, source);
    let action = serde_json::from_value(json!({
        "op":"FOLLOW_MOVE","bind":"$newCard","previousBind":"$oldPermanent","body":[
         {"op":"SACRIFICE","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1},
          "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},
         {"op":"MOVE","objects":{"ref":"BOUND","var":"$newCard"},"toZone":"EXILE"},
         {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
          "amount":{"ATTR":{"ref":"BOUND","var":"$oldPermanent","attr":"MANA_VALUE"}}}
        ]
    }))
    .unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &action);
    let session = ChoiceSession::start(w.clone(), run).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("sole permanent")
    };
    assert_eq!(state.game.player(P1).unwrap().life(), 24);
    let next = state.zones.object_of_card(card).unwrap();
    assert_ne!(source, next);
    assert_eq!(state.zones.object(next).unwrap().zone, ZoneId::Exile);
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
    let Status::Done { state: other, .. } = replay.status() else {
        panic!("replay")
    };
    assert_eq!(other.game.player(P1).unwrap().life(), 24);
    assert_eq!(other.zones.object_of_card(card), Some(next));
}

/// REQ-CAST-001, REQ-LAYER-005. CR 118.3, 201.5, 602.2b, 701.3d.
/// Detach exactly one equipment as a cost. Resolution still names the
/// original attachment after another identical grant has taken its place.
#[test]
fn req_cast_001_detach_grant_keeps_the_activated_object() {
    use crate::permanent::AttachTarget;
    let (mut w, creature) = world(2, 0);
    become_card(&mut w, creature, "Creature", "{1}", json!([]));
    let another = put(&mut w, P1, ZoneKind::Battlefield);
    let first = put(&mut w, P2, ZoneKind::Battlefield);
    let second = put(&mut w, P1, ZoneKind::Battlefield);
    let key = w.zones.object(first).unwrap().card;
    for gear in [first, second] {
        become_card(
            &mut w,
            gear,
            "Artifact",
            "{1}",
            json!([{"kind":"STATIC","abilityId":"gift","effects":[
                {"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
                 "modification":{"op":"ADD_ABILITY","ability":{
                    "kind":"ACTIVATED","abilityId":"release",
                    "cost":[{"cost":"DETACH","object":{"ref":"GRANT_SOURCE"}}],
                    "effect":[{"op":"MOVE","objects":{"ref":"GRANT_SOURCE"},"toZone":"HAND"}]
                 }}}
            ]}]),
        );
        face_mut(&mut w, gear).subtypes.push("Equipment".into());
    }
    w.rebuild_statics().unwrap();
    main_phase(&mut w);
    let release = ChoiceResponse::Activate {
        object: creature,
        ability_id: "release".into(),
    };
    let attach = |w: &mut World, item, host| {
        w.permanents
            .attach(item, AttachTarget::Permanent(host))
            .unwrap();
        w.refresh_statics(&[item]).unwrap();
    };
    assert!(!w.priority_actions(P1).contains(&release));
    attach(&mut w, first, creature);
    assert!(w.priority_actions(P1).contains(&release));
    let mut w = act(w, release.clone(), 0, |_, _| {});
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(w.permanents.attached_to(first), None);
    assert!(!w.priority_actions(P1).contains(&release));
    attach(&mut w, first, another);
    assert!(!w.priority_actions(P1).contains(&release));
    attach(&mut w, second, creature);
    assert!(w.priority_actions(P1).contains(&release));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert!(w.zones.object(first).is_none());
    assert!(
        w.zones
            .contents(ZoneId::Hand(P2))
            .into_iter()
            .any(|id| w.zones.object(id).unwrap().card == key)
    );
    assert_eq!(
        w.permanents.attached_to(second),
        Some(AttachTarget::Permanent(creature))
    );
}

/// REQ-CAST-001. An unattached permanent cannot pay its own unattach cost.
#[test]
fn req_cast_001_detach_self_requires_an_attachment() {
    use crate::permanent::AttachTarget;
    let (mut w, gear) = world(2, 0);
    let creature = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(
        &mut w,
        gear,
        "Artifact",
        "{1}",
        json!([{"kind":"ACTIVATED","abilityId":"release",
            "cost":[{"cost":"DETACH","object":{"ref":"SELF"}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}]),
    );
    face_mut(&mut w, gear).subtypes.push("Equipment".into());
    w.rebuild_statics().unwrap();
    main_phase(&mut w);
    let release = ChoiceResponse::Activate {
        object: gear,
        ability_id: "release".into(),
    };
    assert!(!w.priority_actions(P1).contains(&release));
    w.permanents
        .attach(gear, AttachTarget::Permanent(creature))
        .unwrap();
    w.refresh_statics(&[gear]).unwrap();
    assert!(w.priority_actions(P1).contains(&release));
    let mut w = act(w, release.clone(), 0, |_, _| {});
    assert_eq!(w.permanents.attached_to(gear), None);
    assert!(!w.priority_actions(P1).contains(&release));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(w.game.player(P1).unwrap().life(), 22);
}

/// REQ-CAST-001. CR 601.2f, 601.2h. All life costs use the same
/// total at price determination. A later payment cannot reduce the fee.
#[test]
fn req_cast_001_fractional_life_is_locked_before_payment() {
    for (fixed, legal) in [(3, true), (11, false)] {
        let (mut w, source) = world(1, 0);
        let fee = json!({"cost":"PAY_LIFE","amount":{"MATH":{"op":"DIV_CEIL",
            "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":{"LITERAL":2}}}});
        let ability = json!([{"kind":"ACTIVATED","abilityId":"halfLife",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":fixed}},fee],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}]);
        become_card(&mut w, source, "Artifact", "{0}", ability);
        main_phase(&mut w);
        let response = ChoiceResponse::Activate {
            object: source,
            ability_id: "halfLife".into(),
        };
        assert_eq!(w.priority_actions(P1).contains(&response), legal);
        if legal {
            let paid = act(w, response, 0, |_, _| {});
            assert!(!paid.play.reversed);
            assert_eq!(paid.game.player(P1).unwrap().life(), 7);
        } else {
            assert_eq!(w.game.player(P1).unwrap().life(), 20);
        }
    }
}

/// REQ-CAST-001, REQ-LAYER-005. CR 400.7g, 608.3g and 702.185a.
/// Only the paid alternative follows a cast, even when the provider
/// leaves before resolution. The owner's permission is delayed.
#[test]
fn req_cast_001_hand_grant_pins_warp_through_entry() {
    let (mut w, _) = world(1, 0);
    let grant = put(&mut w, P1, ZoneKind::Battlefield);
    become_card(
        &mut w,
        grant,
        "Artifact",
        "{1}",
        json!([{"kind":"STATIC","abilityId":"grant","effects":[
{"type":"CHAR","layer":"6","affected":{"zones":["HAND"],"op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},{"pred":"IS_CREATURE"}]},
"modification":{"op":"ADD_KEYWORD","keyword":"WARP","params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}}}]}]),
    );
    main_phase(&mut w);
    w.rebuild_statics().unwrap();
    let card = put(&mut w, P1, ZoneKind::Hand);
    let key = w.zones.object(card).unwrap().card;
    let wrong = put(&mut w, P1, ZoneKind::Hand);
    become_card(&mut w, card, "Creature", "{3}", json!([]));
    become_card(&mut w, wrong, "Artifact", "{3}", json!([]));
    assert!(casts(&w, P1, card).is_empty());
    add_mana(&mut w, 1);
    assert_eq!(casts(&w, P1, card), ["WARP"]);
    assert!(casts(&w, P1, wrong).is_empty());
    let mut c = ChoiceContext::auto_default();
    let mut normal = w.clone();
    add_mana(&mut normal, 2);
    let mut normal = act(normal, cast(card, "NORMAL"), 0, |_, _| {});
    assert!(!normal.play.reversed);
    normal.resolve_top(&mut c).unwrap();
    assert!(normal.play.delayed_costs.is_empty());
    let mut w = act(w, cast(card, "WARP"), 0, |_, _| {});
    assert!(!w.play.reversed);
    assert_eq!(w.mana_pool(P1).len(), 0);
    w.move_card(grant, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    w.rebuild_statics().unwrap();
    w.resolve_top(&mut c).unwrap();
    let permanent = w.zones.object_of_card(key).unwrap();
    assert!(w.play.delayed_costs.contains_key(&permanent));
    w.phase_triggers(fineprint_dsl::ability::StepId::End);
    assert_eq!(
        w.place_triggers(&[P1, P2], &mut c).unwrap().stacked.len(),
        1
    );
    w.resolve_top(&mut c).unwrap();
    let exiled = w.zones.object_of_card(key).unwrap();
    assert_eq!(w.zones.object(exiled).unwrap().zone, ZoneId::Exile);
    let exile_turn = w.game.turn().turn_number();
    assert_eq!(w.play.exiled[&exiled], (P1, exile_turn, "WARPED".into()));
    add_mana(&mut w, 3);
    assert!(casts(&w, P1, exiled).is_empty());
    w.game.set_turn_number(exile_turn + 1);
    assert_eq!(casts(&w, P1, exiled), ["WARPED"]);
}
