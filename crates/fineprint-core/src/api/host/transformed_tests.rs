// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The defeat ability of a Siege (CR 310.12b) and casting a card transformed or converted
//! (CR 712.8a), in the live host. Synthetic definitions only.
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::casting::{CastKind, CastRequest};
use crate::choice::{ChoiceSession, Status};
use crate::events::CounterTarget;
use crate::interp::InterpEnv;
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use fineprint_dsl::ability::{AbilityAST, Layer};
use fineprint_dsl::card::{CardFaceDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

const SIEGE: &str = "intrinsic:Siege";

fn abilities(list: Value) -> Vec<AbilityAST> {
    serde_json::from_value(list).expect("abilities")
}

/// The face `base` with these types and abilities and no other text.
fn face(base: &CardFaceDSL, name: &str, ty: &str, list: Value) -> CardFaceDSL {
    let mut f = base.clone();
    f.name = name.into();
    f.card_types = vec![ty.into()];
    f.subtypes.clear();
    f.abilities = abilities(list);
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f
}

/// A double-faced card: `front` costs {3}, `back` has no mana cost.
fn dfc(front: (&str, Value), back: (&str, Value)) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = "test.dfc".into();
    d.layout = LayoutBehavior::DfcNonmodal;
    let base = d.faces.remove(0);
    let mut a = face(&base, "test.front", front.0, front.1);
    a.mana_cost = ManaCostDSL::parse("{3}").ok();
    if front.0 == "Battle" {
        a.subtypes = vec!["Siege".into()];
        a.defense = Some(3);
    }
    let mut b = face(&base, "test.back", back.0, back.1);
    b.mana_cost = None;
    b.face_kind = FaceKind::Back;
    d.faces = vec![a, b];
    d
}

fn siege(back: &str) -> CardDefinitionDSL {
    dfc(("Battle", json!([])), (back, json!([])))
}

/// `def` as a new card of `owner` in `zone`; a permanent enters under its owner's control with
/// three defense counters if it is a battle.
fn put(w: &mut World, def: CardDefinitionDSL, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    let battle = def.faces[0].card_types == ["Battle"];
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .expect("object");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).expect("enters");
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .expect("stamp");
        if battle {
            w.sba_env.set_battle_protector(id, P2);
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: "defense".into(),
                amount: 3,
            })
            .expect("counters");
        }
    }
    id
}

fn remove(id: ObjectId, amount: i64) -> GameEvent {
    GameEvent::RemoveCounters {
        target: CounterTarget::Object(id),
        kind: "defense".into(),
        amount,
    }
}

/// Executes `events` at once and gives the ids of the abilities that triggered.
fn defeat(w: &mut World, events: Vec<GameEvent>) -> Vec<String> {
    let before = w.clone();
    w.with_context(|c| c.execute_batch(&EventBatch::from_events(events)))
        .expect("batch");
    w.observe_batches(&before).expect("observed");
    w.play
        .waiting
        .iter()
        .map(|(t, _)| t.ability_id.clone())
        .collect()
}

type Step = fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt>;

fn finish(w: World, answers: &[ChoiceResponse], step: Step) -> World {
    let mut session = ChoiceSession::start(w, step).expect("starts");
    for answer in answers {
        let id = session.pending().expect("a question").request_id;
        session.submit(id, answer.clone()).expect("answer");
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question {:?}", session.pending())
    };
    state.clone()
}

/// The waiting triggers are placed, and the topmost object resolves.
fn resolve(w: &mut World, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    w.place_triggers(&[P1, P2], c)?;
    w.resolve_top(c)
}

/// The answer to the cost announcement of a cast (CR 601.2b).
fn costs(alternative: Option<u32>) -> ChoiceResponse {
    ChoiceResponse::ConfigureCosts {
        alternative,
        additional: vec![],
        x: alternative.is_none().then_some(0),
        symbol_options: vec![],
        harmonize: None,
    }
}

fn zone_of(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).expect("card");
    w.zones.object(id).expect("object").zone
}

fn card_of(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).expect("object").card
}

fn effect(id: ObjectId, layer: Layer, modification: LayerModification, w: &mut World) {
    let timestamp = w.game.stamp_resolved_effect().expect("timestamp");
    w.game
        .register_effect(
            ContinuousEffect {
                source: None,
                controller: P2,
                timestamp,
                layer,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects([id].into()),
                modification,
            },
            None,
        )
        .expect("effect");
}

/// REQ-SBA-001, REQ-OBJ-002, REQ-CAST-001, REQ-CORE-006; CR 310.12b, 712.8a, 712.10, 202.3b: the
/// defeated Siege is exiled, cast with its back face up for nothing, and enters that way
/// without transforming.
#[test]
fn req_obj_002_defeated_siege_is_cast_and_enters_back_face_up() {
    let (mut w, _) = world(0, 0);
    let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
    let card = card_of(&w, id);
    assert!(defeat(&mut w, vec![remove(id, 2)]).is_empty());
    assert_eq!(defeat(&mut w, vec![remove(id, 1)]), [SIEGE]);
    let w = finish(w, &[ChoiceResponse::Yes], resolve);
    let spell = w.play.stack.last().expect("cast").id;
    assert_eq!(card_of(&w, spell), card);
    let view = InterpEnv::object(&w, spell).expect("spell");
    assert!(view.characteristics.names.contains("test.back"));
    assert_eq!(view.mana_value, 3);
    assert!(w.play.back_faces.contains(&spell));
    // The face is part of the loop position and of the trusted state.
    let mut other = w.clone();
    other.play.back_faces.clear();
    assert_ne!(other.loop_position(), w.loop_position());
    assert_ne!(other.state_hash(), w.state_hash());

    let w = finish(w, &[], |w, c| w.resolve_top(c));
    let id = w.zones.object_of_card(card).expect("permanent");
    let p = w.permanents.get(id).expect("entered");
    assert!(p.transformed);
    assert!(!w.play.back_faces.contains(&id));
    assert!(w.play.flips.is_empty());
    let view = InterpEnv::object(&w, id).expect("permanent");
    assert!(view.characteristics.names.contains("test.back"));
    assert_eq!(view.mana_value, 3);
    assert!(
        !w.play
            .domain
            .iter()
            .any(|m| format!("{m:?}").contains("Transform"))
    );
}

/// REQ-SBA-001; CR 603.2c: several removals at once, and more than there are counters, trigger
/// the ability once.
#[test]
fn req_sba_001_simultaneous_removals_trigger_once() {
    let (mut w, _) = world(0, 0);
    let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
    let events = vec![remove(id, 1), remove(id, 2), remove(id, 4)];
    assert_eq!(defeat(&mut w, events), [SIEGE]);
    // CR 310.12b: no counter is removed from a battle without any.
    w.play.waiting.clear();
    assert!(defeat(&mut w, vec![remove(id, 1)]).is_empty());
}

/// REQ-CAST-001; CR 608.2d, 305.9, 712.2, 111.8: a declined Siege stays in exile, and so does
/// one with nothing to cast, without a question.
#[test]
fn req_cast_001_declined_or_uncastable_siege_stays_in_exile() {
    let mut single = siege("Creature");
    single.layout = LayoutBehavior::Normal;
    single.faces.truncate(1);
    let mut modal = siege("Creature");
    modal.layout = LayoutBehavior::DfcModal;
    for (def, answers) in [
        (siege("Creature"), vec![ChoiceResponse::No]),
        (siege("Land"), vec![]),
        (single, vec![]),
        (modal, vec![]),
    ] {
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        assert_eq!(defeat(&mut w, vec![remove(id, 3)]), [SIEGE]);
        let w = finish(w, &answers, resolve);
        assert_eq!(zone_of(&w, card), ZoneId::Exile);
        assert!(w.play.stack.is_empty());
    }
}

/// REQ-CAST-001; CR 101.2, 601.3, 712.8c: a prohibition that describes the back face stops the
/// cast; one that describes the front face doesn't.
#[test]
fn req_cast_001_prohibitions_read_the_back_face() {
    for (ty, cast) in [("Creature", false), ("Battle", true)] {
        let (mut w, land) = world(0, 0);
        let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
        let card = card_of(&w, land);
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0]
            .abilities = abilities(json!([{"kind":"STATIC","abilityId":"ban","effects":[
                {"type":"RULE","kind":"PROHIBITION","action":"CAST",
                    "objects":{"zones":["STACK"],
                    "pred":"HAS_CARD_TYPE","value":{"name":ty}}}]}]));
        w.refresh_statics(&[land]).expect("statics");
        defeat(&mut w, vec![remove(id, 3)]);
        let answers = vec![ChoiceResponse::Yes; usize::from(cast)];
        let w = finish(w, &answers, resolve);
        assert_eq!(w.play.stack.len(), usize::from(cast), "{ty}");
    }
}

/// REQ-CAST-001; CR 712.6a, 712.8c, 608.2n: an instant or sorcery back resolves with the
/// abilities of that face, then the card shows its front face in the graveyard.
#[test]
fn req_cast_001_instant_and_sorcery_backs_resolve() {
    for ty in ["Instant", "Sorcery"] {
        let (mut w, _) = world(0, 0);
        let gain = json!([{"kind":"SPELL","abilityId":"gain","effect":[{"op":"GAIN_LIFE",
            "player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}]);
        let def = dfc(("Battle", json!([])), (ty, gain));
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        defeat(&mut w, vec![remove(id, 3)]);
        let w = finish(w, &[ChoiceResponse::Yes], |w, c| {
            resolve(w, c)?;
            w.resolve_top(c)
        });
        assert_eq!(w.game.player(P1).expect("caster").life(), 24);
        assert_eq!(zone_of(&w, card), ZoneId::Graveyard(P1));
        let now = w.zones.object_of_card(card).expect("card");
        let view = InterpEnv::object(&w, now).expect("card");
        assert!(view.characteristics.names.contains("test.front"));
    }
}

/// REQ-CAST-001; CR 400.7, 400.7j, 113.8: a Siege that something else moved first is neither
/// followed nor cast; the player who controlled the source when it triggered casts.
#[test]
fn req_cast_001_only_the_moved_object_is_cast_by_the_trigger_controller() {
    for gone in [ZoneKind::Graveyard, ZoneKind::Exile] {
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        defeat(&mut w, vec![remove(id, 3)]);
        w.move_card(id, gone, None, ZoneChangeCause::Other)
            .expect("moved");
        let w = finish(w, &[], resolve);
        assert_eq!(zone_of(&w, card).kind(), gone);
        assert!(w.play.stack.is_empty());
    }
    let (mut w, _) = world(0, 0);
    let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
    let control = |p| LayerModification::SetController(p);
    effect(id, Layer::L2, control(P2), &mut w);
    defeat(&mut w, vec![remove(id, 3)]);
    assert_eq!(w.play.waiting[0].0.controller, P2);
    effect(id, Layer::L2, control(P1), &mut w);
    let w = finish(w, &[ChoiceResponse::Yes], resolve);
    let spell = w.play.stack.last().expect("cast");
    assert_eq!((spell.controller, spell.owner), (P2, P1));
}

/// REQ-OBJ-002; CR 613.1d, 613.1f, 205.3d, 310.12b: the ability comes with the evaluated
/// subtype, printed, gained or copied, and goes with it or with every other ability.
#[test]
fn req_obj_002_siege_ability_follows_the_evaluated_subtype() {
    let has = |w: &World, id| {
        let listed = |a: &AbilityAST| a.base().ability_id == SIEGE;
        let v = w.combat_object(id).expect("object").characteristics;
        let n = v.abilities.iter().filter(|a| listed(a)).count();
        let registered = w
            .trigger_registrations()
            .iter()
            .filter(|r| r.source == id && r.ability.base.ability_id == SIEGE)
            .count();
        assert_eq!(n, registered);
        n
    };
    let types = |subtype: &str| LayerModification::SetTypes {
        supertypes: None,
        card_types: Some(["Battle".to_owned()].into()),
        subtypes: Some([subtype.to_owned()].into()),
    };
    let (mut w, land) = world(0, 0);
    let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
    let hand = put(&mut w, siege("Creature"), P1, ZoneKind::Hand);
    assert_eq!((has(&w, id), has(&w, land)), (1, 0));
    let in_hand = crate::layers::evaluate(
        w.game.effects(),
        &GameEnvironment::new(&w.game, &Board::of(&w)),
        hand,
    )
    .expect("card");
    assert!(in_hand.characteristics.abilities.is_empty());

    let mut gained = w.clone();
    effect(land, Layer::L4, types("Siege"), &mut gained);
    assert_eq!((has(&gained, id), has(&gained, land)), (1, 1));
    let mut lost = w.clone();
    effect(id, Layer::L4, types("Other"), &mut lost);
    assert_eq!(has(&lost, id), 0);
    let mut copied = w.clone();
    let values = Board::of(&w).base(id).expect("base").characteristics;
    let copy = LayerModification::CopyValues(Box::new(values));
    effect(land, Layer::L1a, copy, &mut copied);
    assert_eq!(has(&copied, land), 1);

    effect(id, Layer::L6, LayerModification::RemoveAllAbilities, &mut w);
    assert_eq!(has(&w, id), 0);
    assert!(defeat(&mut w, vec![remove(id, 3)]).is_empty());
}

/// REQ-OBJ-002; CR 712.6a, 712.8: no zone and no ordinary cast offers the back of a nonmodal
/// card; only a cast marked transformed selects it, and that one nothing else.
#[test]
fn req_obj_002_only_a_marked_cast_selects_the_back_face() {
    let (mut w, _) = world(0, 0);
    for zone in [ZoneKind::Hand, ZoneKind::Exile, ZoneKind::Graveyard] {
        let id = put(&mut w, siege("Creature"), P1, zone);
        assert!(w.face_at(id, 1).is_none());
        assert!(w.spell_face(id, 1, "NORMAL").is_none());
        assert_eq!(
            w.spell_face(id, 0, "NORMAL").expect("front").name,
            "test.front"
        );
        assert_eq!(
            w.spell_face(id, 1, super::play::TRANSFORMED)
                .expect("back")
                .name,
            "test.back"
        );
        assert!(w.spell_face(id, 0, super::play::TRANSFORMED).is_none());
    }
    let mut modal = siege("Creature");
    modal.layout = LayoutBehavior::DfcModal;
    let id = put(&mut w, modal, P1, ZoneKind::Hand);
    assert!(w.spell_face(id, 1, "NORMAL").is_some());
    assert!(w.spell_face(id, 1, super::play::TRANSFORMED).is_none());
    // An unmarked spell keeps the default face of CR 712.8.
    let query = crate::layouts::LayoutQuery::new(ZoneKind::Stack);
    let def = siege("Creature");
    use crate::layouts::CastChoice;
    assert_eq!(modal_query(&def, query, false).cast, CastChoice::None);
    assert_eq!(modal_query(&def, query, true).cast, CastChoice::Transformed);
    let hand = crate::layouts::LayoutQuery::new(ZoneKind::Hand);
    assert_eq!(modal_query(&def, hand, true).cast, CastChoice::None);
}

/// REQ-CAST-001; CR 702.146a, 702.146b, 702.162a, 712.8c, 712.8d: the alternative costs that say
/// "transformed" or "converted" put the back face on the stack, for that cost, with the timing
/// of the back face, and the permanent enters with it up.
#[test]
fn req_cast_001_transformed_and_converted_alternative_costs() {
    let cost = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]);
    for (keyword, zone) in [
        ("DISTURB", ZoneKind::Graveyard),
        ("MORE_THAN_MEETS_THE_EYE", ZoneKind::Hand),
    ] {
        for flash in [false, true] {
            let (mut w, _) = world(0, 0);
            let list = json!([{"kind":"KEYWORD","abilityId":"alt","keyword":keyword,
                "params":{"cost":cost}}]);
            let back = if flash {
                json!([{"kind":"KEYWORD","abilityId":"flash","keyword":"FLASH"}])
            } else {
                json!([])
            };
            let id = put(
                &mut w,
                dfc(("Creature", list), ("Creature", back)),
                P1,
                zone,
            );
            let card = card_of(&w, id);
            assert!(w.casts_transformed(id, keyword));
            let offered: Vec<_> = w
                .cast_candidates(P1)
                .into_iter()
                .filter(|c| c.object == id && c.cast_mode == keyword)
                .map(|c| (c.face_index, c.instant_timing))
                .collect();
            assert_eq!(offered, [(1, flash)], "{keyword}");
            let mode = keyword;
            let mut session =
                ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                    let kind = CastKind::Spell {
                        face_index: 1,
                        cast_mode: mode.into(),
                    };
                    let req = CastRequest {
                        caster: P1,
                        object: id,
                        kind,
                    };
                    w.cast(&req, c)?;
                    let spell = w.play.stack.last().expect("cast").id;
                    let view = InterpEnv::object(w, spell).expect("spell");
                    assert!(view.characteristics.names.contains("test.back"));
                    assert_eq!(view.mana_value, 3);
                    w.resolve_top(c)
                })
                .expect("cast");
            let request = session.pending().expect("costs").request_id;
            session.submit(request, costs(Some(0))).expect("answer");
            let Status::Done { state: w, .. } = session.status() else {
                panic!("unexpected question {:?}", session.pending())
            };
            assert_eq!(w.game.player(P1).expect("caster").life(), 18);
            let now = w.zones.object_of_card(card).expect("permanent");
            assert!(w.permanents.get(now).expect("entered").transformed);
        }
    }
}

/// REQ-DSL-010; CR 118.6: `transformed` without a replacement for the mana cost leaves a back
/// face that has none unpayable, and an alternative cost is paid instead of it.
#[test]
fn req_dsl_010_cast_from_transformed_pays_the_stated_cost() {
    for (alt, cast) in [
        (json!(null), false),
        (json!([{"cost":"PAY_LIFE","amount":{"LITERAL":5}}]), true),
    ] {
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, siege("Creature"), P1, ZoneKind::Exile);
        let mut doc = json!({"op":"CAST_FROM","objects":{"ref":"SELF"},"transformed":true});
        if !alt.is_null() {
            doc["altCost"] = alt;
        }
        let step: Instruction = serde_json::from_value(doc).expect("instruction");
        let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.instruction(c, &environment::context(P1, id), &step)
        })
        .expect("cast");
        let Status::Done { state: w, .. } = session.status() else {
            panic!("unexpected question")
        };
        assert_eq!(w.play.stack.len(), usize::from(cast));
        let life = if cast { 15 } else { 20 };
        assert_eq!(w.game.player(P1).expect("caster").life(), life);
    }
}

/// REQ-CORE-006, REQ-CAST-001; CR 400.7j: the note that lets a later instruction find the moved
/// source is made only for an ability with such an instruction.
#[test]
fn req_core_006_other_abilities_remember_nothing() {
    for (later, noted) in [
        (
            json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":0}}),
            false,
        ),
        (
            json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"}),
            true,
        ),
    ] {
        let (mut w, _) = world(1, 0);
        let mut def = siege("Creature");
        def.layout = LayoutBehavior::Normal;
        def.faces.truncate(1);
        def.faces[0].subtypes.clear();
        def.faces[0].abilities = abilities(json!([{"kind":"TRIGGERED","abilityId":"blink",
            "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_REMOVED","subject":{"ref":"SELF"}}},
            "effect":[{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}, later]}]));
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        assert_eq!(defeat(&mut w, vec![remove(id, 1)]), ["blink"]);
        let w = finish(w, &[], |w, c| {
            w.place_triggers(&[P1, P2], c)?;
            let ability = w.play.stack.last().expect("ability").id;
            w.resolve_top(c)?;
            w.play
                .lands
                .insert(P1, i64::from(w.memories.get(ability).is_some()));
            Ok(())
        });
        assert_eq!(w.play.lands[&P1], i64::from(noted));
        let zone = if noted {
            ZoneId::Battlefield
        } else {
            ZoneId::Exile
        };
        assert_eq!(zone_of(&w, card), zone);
    }
}

/// REQ-CAST-001; CR 107.3b, 118.9d: X in the back face's cost is 0 and its mandatory additional
/// cost still applies; a cast that can't pay it isn't offered.
#[test]
fn req_cast_001_free_cast_has_x_zero_and_pays_additional_costs() {
    for life in [20, 1] {
        let (mut w, _) = world(0, 0);
        let mut def = siege("Creature");
        def.faces[1].mana_cost = ManaCostDSL::parse("{X}").ok();
        def.faces[1].abilities = abilities(json!([{"kind":"STATIC","abilityId":"extra",
            "functionsIn":["STACK"],"effects":[{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
            "keyword":"EXTRA","optional":false,
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}]}]));
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let rules = w.spell_rules(id, 1, super::play::TRANSFORMED);
        assert_eq!(rules.len(), 1);
        if life == 1 {
            w.execute_one(GameEvent::LifeChange {
                player: P1,
                delta: -19,
            })
            .expect("life");
        }
        defeat(&mut w, vec![remove(id, 3)]);
        let cast = life == 20;
        let answers = [ChoiceResponse::Yes, costs(None)];
        let w = finish(w, if cast { &answers } else { &[] }, resolve);
        assert_eq!(w.play.stack.len(), usize::from(cast));
        if cast {
            assert_eq!(w.game.player(P1).expect("caster").life(), 18);
            let spell = w.play.stack.last().expect("cast").id;
            let x = w.play.proposals[&spell].costs.x;
            assert!(x.is_none_or(|x| x == 0));
        }
        assert!(w.zones.contents(ZoneId::Battlefield).len() == 1);
    }
}

/// REQ-SBA-001, REQ-OBJ-002; CR 704.5v, 704.5w, 113.7a: while its ability waits, a defeated Siege
/// survives the check, a battle that stopped being a Siege does not, and a permanent that is no
/// longer a battle is still exiled and may be cast.
#[test]
fn req_sba_001_former_siege_with_its_ability_on_the_stack() {
    for (types, asked) in [
        (None, true),
        (Some(("Battle", "Other")), false),
        (Some(("Artifact", "Other")), true),
    ] {
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        assert_eq!(defeat(&mut w, vec![remove(id, 3)]), [SIEGE]);
        let mut w = finish(w, &[], |w, c| w.place_triggers(&[P1, P2], c).map(|_| ()));
        if let Some((ty, subtype)) = types {
            let types = LayerModification::SetTypes {
                supertypes: None,
                card_types: Some([ty.to_owned()].into()),
                subtypes: Some([subtype.to_owned()].into()),
            };
            effect(id, Layer::L4, types, &mut w);
        }
        let w = finish(w, &[], |w, c| {
            w.sba_pass(c)?;
            Ok(())
        });
        let stays = if asked {
            ZoneId::Battlefield
        } else {
            ZoneId::Graveyard(P1)
        };
        assert_eq!(zone_of(&w, card), stays);
        let answers = vec![ChoiceResponse::Yes; usize::from(asked)];
        let w = finish(w, &answers, |w, c| w.resolve_top(c));
        assert_eq!(w.play.stack.len(), usize::from(asked));
        if !asked {
            assert_eq!(zone_of(&w, card), ZoneId::Graveyard(P1));
        }
    }
}

/// REQ-CAST-001, REQ-OBJ-002; CR 707.10g, 712.10, 712.6a: a copy of a spell with its back face up
/// has it up too, on the stack and as a token; the countered original shows its front face.
#[test]
fn req_obj_002_copied_and_countered_transformed_spells() {
    let (mut w, _) = world(0, 0);
    let id = put(&mut w, siege("Creature"), P1, ZoneKind::Battlefield);
    let card = card_of(&w, id);
    defeat(&mut w, vec![remove(id, 3)]);
    let mut w = finish(w, &[ChoiceResponse::Yes], resolve);
    let spell = w.play.stack.last().expect("cast").id;
    let step: Instruction =
        serde_json::from_value(json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"}}))
            .expect("copy");
    let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.stack_instruction(c, &environment::context(P2, spell), &step)
    })
    .expect("copy");
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question")
    };
    w = state.clone();
    let copy = w.play.stack.last().expect("copy").id;
    assert_ne!(copy, spell);
    let copied = card_of(&w, copy);
    assert!(w.play.back_faces.contains(&copy));
    let w = finish(w, &[], |w, c| w.resolve_top(c));
    let token = w.zones.object_of_card(copied).expect("token");
    assert!(w.permanents.get(token).expect("entered").transformed);
    let named = |w: &World, id, name: &str| {
        let view = InterpEnv::object(w, id).expect("object");
        view.characteristics.names.contains(name)
    };
    assert!(named(&w, token, "test.back"));

    let mut w = w;
    w.move_card(spell, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .expect("countered");
    let now = w.zones.object_of_card(card).expect("card");
    assert!(named(&w, now, "test.front"));
    assert!(!w.play.back_faces.contains(&now));
}

/// REQ-CAST-001; CR 118.9d, 601.2f, 712.8c: a mandatory additional cost that another permanent
/// imposes is paid once by each spell its selector describes, cast ordinarily or during a
/// resolution, and the selector reads the face that is cast. The permanent's own casting is not
/// such a spell.
#[test]
fn req_cast_001_additional_cost_imposed_by_another_permanent() {
    let mut wrong = vec![];
    // The type the cost names, how the spell is cast, and whether the cost applies.
    for (ty, how, paid) in [
        ("Creature", "ordinary", true),
        ("Sorcery", "ordinary", false),
        ("Creature", "front", true),
        ("Battle", "front", false),
        ("Creature", "transformed", true),
        ("Battle", "transformed", false),
        ("Land", "imposer", false),
    ] {
        let (mut w, land) = world(0, 0);
        w.game.set_active_player(Some(P1)).expect("active");
        let source = card_of(&w, land);
        let imposing = abilities(json!([{"kind":"STATIC","abilityId":"tax","effects":[
            {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"EXTRA","optional":false,
             "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
             "objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":ty}}}]}]));
        let faces = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&source)
            .expect("definition")
            .faces;
        faces[0].abilities = imposing.clone();
        w.refresh_statics(&[land]).expect("statics");
        let mut def = if how == "transformed" {
            siege("Creature")
        } else {
            dfc(("Creature", json!([])), ("Battle", json!([])))
        };
        def.faces[0].mana_cost = ManaCostDSL::parse("{0}").ok();
        if how == "imposer" {
            def.faces[0].abilities = imposing;
        }
        let id = put(&mut w, def, P1, ZoneKind::Hand);
        let ordinary = matches!(how, "ordinary" | "imposer");
        let transformed = how == "transformed";
        let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
            if ordinary {
                w.play.rules = w.live_rules()?;
                let kind = CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                };
                let req = CastRequest {
                    caster: P1,
                    object: id,
                    kind,
                };
                return w.cast(&req, c);
            }
            let step = serde_json::from_value(json!({"op":"CAST_FROM","objects":{"ref":"SELF"},
                "withoutPaying":true,"transformed":transformed}))
            .expect("instruction");
            w.instruction(c, &environment::context(P1, id), &step)
        })
        .expect("cast");
        let Status::Done { state: w, .. } = session.status() else {
            panic!("unexpected question")
        };
        assert_eq!(w.play.stack.len(), 1, "{ty} {how}");
        let life = w.game.player(P1).expect("caster").life();
        if life != if paid { 18 } else { 20 } {
            wrong.push((ty, how, life));
        }
    }
    assert_eq!(wrong, []);
}

/// REQ-CAST-001, REQ-OBJ-002; CR 712.6b, 712.8a, 305.9: the smoke test accepts a back face
/// ability that works on the stack, where a transformed cast puts it, but not that of a land or
/// one stated for a zone where the back face never is.
#[test]
fn req_obj_002_smoke_test_knows_the_transformed_spell() {
    for (back, zone, supported) in [
        ("Creature", "STACK", true),
        ("Sorcery", "STACK", true),
        ("Land", "STACK", false),
        ("Creature", "HAND", false),
    ] {
        for kind in ["ADDITIONAL_COST_REQUIRE", "COST_INCREASE", "ALT_COST_GRANT"] {
            let list = json!([{"kind":"STATIC","abilityId":"more","functionsIn":[zone],
                "effects":[{"type":"RULE","kind":kind,"keyword":"EXTRA","optional":false,
                "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}]}]);
            let def = dfc(("Creature", json!([])), (back, list));
            let plan = crate::support::smoke::plan(&def).map(|_| ());
            assert_eq!(plan.is_ok(), supported, "{back} {zone} {kind}: {plan:?}");
        }
    }
}

/// The mana value of `id`, which the host and the view of player 1 agree on.
fn mana_value_of(w: &World, id: ObjectId) -> i64 {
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
    .with_back_faces(&w.play.back_faces);
    let view = crate::view::project_view(&source, crate::view::Viewer::Player(P1)).expect("view");
    let zones = &view.zones;
    let entry = zones
        .stack
        .iter()
        .chain(&zones.battlefield)
        .find(|o| o.object_id == format!("OBJ_{}", id.get()))
        .expect("entry");
    let shown = entry.evaluated_characteristics.as_ref().expect("public");
    let value = InterpEnv::object(w, id).expect("object").mana_value;
    assert_eq!(shown.mana_value, value);
    value
}

/// Performs `doc` with `id` as its source, without a question.
fn perform(w: World, id: ObjectId, doc: Value) -> World {
    let step: Instruction = serde_json::from_value(doc).expect("instruction");
    let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.instruction(c, &environment::context(P1, id), &step)
    })
    .expect("performed");
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question")
    };
    state.clone()
}

/// REQ-OBJ-002, REQ-SUB-001; CR 202.3b, 712.6d, 707.8a, 707.10g, 608.3f: the original with its
/// back face up has the mana value of its front face, and every copy of it 0 while the back face
/// is up, in the host and in the view.
#[test]
fn req_obj_002_copies_of_a_back_face_have_mana_value_zero() {
    let (mut w, land) = world(0, 0);
    let mut def = siege("Creature");
    def.faces[0].mana_cost = ManaCostDSL::parse("{4}").ok();
    // A cost printed on the back face never counts.
    def.faces[1].mana_cost = ManaCostDSL::parse("{7}").ok();
    let id = put(&mut w, def, P1, ZoneKind::Battlefield);
    let card = card_of(&w, id);
    defeat(&mut w, vec![remove(id, 3)]);
    let w = finish(w, &[ChoiceResponse::Yes], resolve);
    let spell = w.play.stack.last().expect("cast").id;
    let w = perform(
        w,
        spell,
        json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"SELF"}}),
    );
    let copy = w.play.stack.last().expect("copy").id;
    let copied = card_of(&w, copy);
    assert_eq!((mana_value_of(&w, spell), mana_value_of(&w, copy)), (4, 0));

    let w = finish(w, &[], |w, c| {
        w.resolve_top(c)?;
        w.resolve_top(c)
    });
    let original = w.zones.object_of_card(card).expect("original");
    let token = w.zones.object_of_card(copied).expect("token");
    assert!(w.events.markers().is_token(copied));
    assert_eq!(
        (mana_value_of(&w, original), mana_value_of(&w, token)),
        (4, 0)
    );

    // Token copies of the original and of a copy, turned over and back.
    for source in [original, token] {
        let before = w.zones.contents(ZoneId::Battlefield);
        let mut w = perform(
            w.clone(),
            source,
            json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}}),
        );
        let made = w.zones.contents(ZoneId::Battlefield);
        let new = *made.iter().find(|o| !before.contains(o)).expect("token");
        for (back, value) in [(true, 0), (false, 4), (true, 0)] {
            w.permanents.get_mut(new).expect("token").transformed = back;
            assert_eq!(mana_value_of(&w, new), value, "back face up: {back}");
        }
        // The mark is part of the trusted state and of the loop position.
        let mut other = w.clone();
        *other.events.markers_mut() = unmarked(&w);
        assert_ne!(other.state_hash(), w.state_hash());
        assert_ne!(other.loop_position(), w.loop_position());
    }

    // An ordinary permanent that copies the back face.
    let mut w = w;
    let board = Board::of(&w);
    let env = GameEnvironment::new(&w.game, &board);
    let values =
        crate::layers::copiable_values(w.game.effects(), &env, original).expect("copiable");
    w.install_entry_copy(land, &values).expect("copy");
    let view = InterpEnv::object(&w, land).expect("copy");
    assert!(view.characteristics.names.contains("test.back"));
    assert_eq!(mana_value_of(&w, land), 0);
}

/// The markers of `w` without the marks of double-faced copies.
fn unmarked(w: &World) -> crate::events::ObjectMarkers {
    let mut fresh = crate::events::ObjectMarkers::default();
    for id in w.zones.contents(ZoneId::Battlefield) {
        let card = card_of(w, id);
        if w.events.markers().is_token(card) {
            fresh.mark_token(card);
        }
    }
    fresh
}

/// REQ-OBJ-002; CR 202.3b, 707.8a: a double-faced token that an effect defined, and is no copy,
/// has the mana value of its front face with either face up.
#[test]
fn req_obj_002_defined_double_faced_token_uses_its_front_face() {
    for layout in [LayoutBehavior::DfcNonmodal, LayoutBehavior::DfcToken] {
        let (mut w, _) = world(0, 0);
        let mut def = dfc(("Artifact", json!([])), ("Creature", json!([])));
        def.layout = layout;
        let id = put(&mut w, def, P1, ZoneKind::Battlefield);
        let card = card_of(&w, id);
        w.events.markers_mut().mark_token(card);
        assert_eq!(mana_value_of(&w, id), 3);
        w.permanents.get_mut(id).expect("token").transformed = true;
        assert_eq!(mana_value_of(&w, id), 3);
    }
}

/// REQ-CAST-001; CR 702.146a, 702.162a, 712.8c, 712.8d: an alternative cost that casts a card
/// transformed is offered only as printed on that card's front face. One that another object
/// grants, as the keyword or as the rule, is not offered at all, so no such cast can show the
/// front face.
#[test]
fn req_cast_001_granted_transformed_costs_are_not_offered() {
    let cost = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]);
    for (keyword, zone, zone_name, mark) in [
        ("DISTURB", ZoneKind::Graveyard, "GRAVEYARD", "TRANSFORMED"),
        (
            "MORE_THAN_MEETS_THE_EYE",
            ZoneKind::Hand,
            "HAND",
            "CONVERTED",
        ),
    ] {
        let printed = json!({"kind":"KEYWORD","abilityId":"alt","keyword":keyword,
            "params":{"cost":cost}});
        let cards = json!({"zones":[zone_name]});
        for how in ["resolved", "static", "rule", "printed"] {
            let (mut w, land) = world(0, 0);
            w.game.set_active_player(Some(P1)).expect("active");
            let own = if how == "printed" {
                json!([printed])
            } else {
                json!([])
            };
            let def = dfc(("Creature", own), ("Creature", json!([])));
            let id = put(&mut w, def, P1, zone);
            let granting = match how {
                "static" => json!([{"kind":"STATIC","abilityId":"grant","effects":[
                    {"type":"CHAR","layer":"6","affected":cards,
                     "modification":{"op":"ADD_ABILITY","ability":printed}}]}]),
                "rule" => json!([{"kind":"STATIC","abilityId":"grant","effects":[
                    {"type":"RULE","kind":"ALT_COST_GRANT","keyword":keyword,"cost":cost,
                     "castMode":mark,"from":[zone_name],"objects":cards}]}]),
                _ => json!([]),
            };
            let source = card_of(&w, land);
            Arc::make_mut(&mut w.defs)
                .get_mut(&source)
                .expect("definition")
                .faces[0]
                .abilities = abilities(granting);
            w.refresh_statics(&[land]).expect("statics");
            if how == "resolved" {
                let ability = abilities(json!([printed])).remove(0);
                effect(
                    id,
                    Layer::L6,
                    LayerModification::AddAbility(ability),
                    &mut w,
                );
            }
            // A resolved effect gives the card the keyword and the rule is in force, yet costs are
            // read from the printed face. A static ability changes only permanents.
            w.play.rules = w.live_rules().expect("rules");
            let view = InterpEnv::object(&w, id).expect("card");
            let has = view
                .characteristics
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == keyword));
            assert_eq!(
                has,
                matches!(how, "resolved" | "printed"),
                "{keyword} {how}"
            );
            assert_eq!(
                !w.play.rules.cost_stages(P1).grants.is_empty(),
                how == "rule"
            );
            let offered: Vec<_> = w
                .cast_candidates(P1)
                .into_iter()
                .filter(|c| c.object == id && c.cast_mode == keyword)
                .map(|c| c.face_index)
                .collect();
            let expected: &[u32] = if how == "printed" { &[1] } else { &[] };
            assert_eq!(offered, expected, "{keyword} {how}");
        }
    }
}

/// REQ-OBJ-002, REQ-DSL-010. The returning back face belongs to the
/// exiled object. The previous permanent no longer exists at this point.
#[test]
fn req_dsl_010_reentry_transformed_remembered() {
    let (mut w, _) = world(2, 0);
    let card = dfc(("Enchantment", json!([])), ("Creature", json!([])));
    let old = put(&mut w, card, P1, ZoneKind::Battlefield);
    let physical = card_of(&w, old);
    let key = "action.reentry.exiled.3";
    let remembered = json!({"ref":"REMEMBERED","key":key});
    for op in [
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"ref":"SELF"}}),
        json!({"op":"MOVE","objects":remembered,"toZone":"EXILE"}),
        json!({"op":"MOVE","objects":remembered,"toZone":"BATTLEFIELD","transformed":true,"underControlOf":{"ref":"CONTROLLER"}}),
    ] {
        w.instruction(
            &mut ChoiceContext::auto_default(),
            &environment::context(P1, old),
            &serde_json::from_value(op).unwrap(),
        )
        .unwrap();
    }
    let id = w.zones.object_of_card(physical).unwrap();
    assert_ne!(old, id);
    assert!(w.permanents.get(id).unwrap().transformed);
    assert!(
        InterpEnv::object(&w, id)
            .unwrap()
            .characteristics
            .names
            .contains("test.back")
    );
    assert!(!w.play.back_faces.contains(&id));
}
