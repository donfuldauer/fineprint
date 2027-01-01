// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a leader says about its deck and its own color, the names of many cards at once, and spells
//! that come back to the stack, are copied from a permanent's card or would destroy something
//! (REQ-FMT-002, REQ-DSL-010, REQ-LAYER-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::ChoiceTarget;
use crate::events::GameEvent;
use crate::format::{
    BanList, BanListRef, BanListSource, CardCatalog, CardFacts, DeckEntry, DeckIssueCode,
    DeckSubmission, FormatConfig, validate_deck,
};
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::card::ColorBitmask;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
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

fn rule(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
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

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn bound(name: &str) -> Value {
    json!({"ref":"BOUND","var":name})
}

struct Cards(Vec<CardDefinitionDSL>);

impl CardCatalog for Cards {
    fn definition(&self, id: &str) -> Option<&CardDefinitionDSL> {
        self.0.iter().find(|c| c.card_def_id == id)
    }
    fn card_facts(&self, id: &str) -> Option<CardFacts> {
        self.definition(id).map(|_| CardFacts {
            support_status: fineprint_dsl::card::SupportStatus::Verified,
            digital_only: false,
            is_basic_land: false,
        })
    }
}

struct NoLists;

impl BanListSource for NoLists {
    fn ban_list(&self, _: &BanListRef) -> Option<&BanList> {
        None
    }
}

fn card(id: &str, card_type: &str, color: u8, abilities: Value) -> CardDefinitionDSL {
    let mut def = defs().remove(0);
    def.card_def_id = id.into();
    def.color_identity = ColorBitmask::new(color).unwrap();
    let f = &mut def.faces[0];
    f.name = id.into();
    f.card_types = vec![card_type.into()];
    f.subtypes = vec![];
    f.supertypes = vec![];
    f.abilities = serde_json::from_value(abilities).unwrap();
    def
}

fn leader(id: &str, law: Value) -> CardDefinitionDSL {
    let mut def = card(id, "Creature", 0, rule(law));
    def.faces[0].supertypes = vec!["Legendary".into()];
    def
}

fn list(ids: &[(&str, u32)], command: &str) -> DeckSubmission {
    DeckSubmission {
        leader_colors: BTreeMap::new(),
        card_colors: Default::default(),
        sticker_sheets: vec![],
        command_zone: vec![command.into()],
        main: ids
            .iter()
            .map(|(id, count)| DeckEntry {
                card_def_id: (*id).into(),
                count: *count,
            })
            .collect(),
        sideboard: vec![],
    }
}

fn faults(deck: &DeckSubmission, cards: &Cards) -> Vec<DeckIssueCode> {
    let format: FormatConfig = crate::format::leader();
    let found = validate_deck(deck, &format, cards, &NoLists).errors;
    let about = [
        DeckIssueCode::InvalidLeader,
        DeckIssueCode::ColorIdentity,
        DeckIssueCode::MainTooLarge,
    ];
    let codes = found.into_iter().map(|issue| issue.code);
    codes.filter(|code| about.contains(code)).collect()
}

fn zone_rule(action: &str, member: &str, value: Value) -> Value {
    json!({"type":"RULE","kind":"ZONE_RULE","action":action,(member):value})
}

/// REQ-FMT-002. CR 903. A leader without a maximum size for its deck.
#[test]
fn req_fmt_002_no_maximum_deck_size() {
    let law = zone_rule("DECK_SIZE", "max", json!("ANY"));
    assert!(!refused("Creature", rule(law.clone())));
    assert!(refused(
        "Creature",
        rule(zone_rule("DECK_SIZE", "max", json!(200)))
    ));
    let mut land = card("test.land", "Land", 0, json!([]));
    land.faces[0].supertypes = vec!["Basic".into()];
    let deck = list(&[("test.lead", 1), ("test.land", 150)], "test.lead");
    let plain = card("test.lead", "Creature", 0, json!([]));
    let mut plain = Cards(vec![plain, land.clone()]);
    plain.0[0].faces[0].supertypes = vec!["Legendary".into()];
    assert_eq!(faults(&deck, &plain), [DeckIssueCode::MainTooLarge]);
    let free = Cards(vec![leader("test.lead", law), land]);
    assert_eq!(faults(&deck, &free), []);
}

/// REQ-FMT-002. CR 903.4. The instants and sorceries of a deck share one color more.
#[test]
fn req_fmt_002_one_color_beside_the_identity() {
    let kinds = json!([{"types":["Instant"]},{"types":["Sorcery"]}]);
    let law = zone_rule("DECK_IDENTITY", "oneColor", kinds);
    assert!(!refused("Creature", rule(law.clone())));
    assert!(refused(
        "Creature",
        rule(zone_rule("DECK_IDENTITY", "oneColor", json!([{}])))
    ));
    let cards = Cards(vec![
        leader("test.lead", law),
        card("test.red", "Instant", 8, json!([])),
        card("test.redder", "Sorcery", 8, json!([])),
        card("test.green", "Instant", 16, json!([])),
        card("test.bear", "Creature", 8, json!([])),
    ]);
    let with = |more: &[&str]| {
        let mut ids = vec![("test.lead", 1)];
        ids.extend(more.iter().map(|id| (*id, 1)));
        faults(&list(&ids, "test.lead"), &cards)
    };
    assert_eq!(with(&["test.red", "test.redder"]), []);
    assert_eq!(
        with(&["test.red", "test.green"]),
        [DeckIssueCode::ColorIdentity]
    );
    assert_eq!(
        with(&["test.red", "test.bear"]),
        [DeckIssueCode::ColorIdentity]
    );
}

/// REQ-FMT-002. CR 903.4. A leader whose color is chosen before the game.
#[test]
fn req_fmt_002_leader_of_a_chosen_color() {
    let law = zone_rule("LEADER_COLOR", "choose", json!("ONE"));
    assert!(!refused("Creature", rule(law.clone())));
    assert!(refused(
        "Creature",
        rule(zone_rule("LEADER_COLOR", "choose", json!("ANY")))
    ));
    let cards = Cards(vec![
        leader("test.lead", law),
        card("test.red", "Creature", 8, json!([])),
        card("test.green", "Creature", 16, json!([])),
    ]);
    let one = list(&[("test.lead", 1), ("test.red", 1)], "test.lead");
    let chosen = |deck: &DeckSubmission| {
        crate::format::chosen_colors(deck, &|id| cards.definition(id))
            .map(|all| all.into_values().collect::<Vec<_>>())
    };
    // Without a choice it is the color that the deck needs, or white.
    assert_eq!(chosen(&one), Some(vec![8]));
    assert_eq!(
        chosen(&list(&[("test.lead", 1)], "test.lead")),
        Some(vec![1])
    );
    assert_eq!(faults(&one, &cards), []);
    let both = list(
        &[("test.lead", 1), ("test.red", 1), ("test.green", 1)],
        "test.lead",
    );
    assert_eq!(faults(&both, &cards), [DeckIssueCode::ColorIdentity]);
    let mut stated = one.clone();
    let mut say = |id: &str, word: &str| {
        stated.leader_colors = [(id.to_owned(), word.to_owned())].into();
        faults(&stated, &cards)
    };
    assert_eq!(say("test.lead", "red"), []);
    assert_eq!(say("test.lead", "green"), [DeckIssueCode::ColorIdentity]);
    assert_eq!(say("test.lead", "purple"), [DeckIssueCode::InvalidLeader]);
    assert_eq!(say("test.red", "red"), [DeckIssueCode::InvalidLeader]);
    // The submission keeps its form without a choice.
    let plain = serde_json::to_value(&one).unwrap();
    assert!(plain.get("leaderColors").is_none());
    let wire = serde_json::to_value(&stated).unwrap();
    assert_eq!(
        serde_json::from_value::<DeckSubmission>(wire).unwrap(),
        stated
    );
}

/// REQ-LAYER-001. CR 903.4. The leader has its chosen color in every zone, and it counts for the
/// identity of its owner.
#[test]
fn req_layer_001_leader_has_its_chosen_color() {
    let (mut w, _) = main_phase();
    let lead = put(&mut w, P1, ZoneKind::Command, "Creature");
    let id = w.zones.object(lead).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&id).unwrap();
    def.color_identity = ColorBitmask::NONE;
    let deck = list(&[("test.lead", 1)], "test.lead");
    let format = crate::format::leader();
    let mut command = Command::default();
    command.select(P1, id, &deck, "test.lead", &format, Some(16));
    w.play.command = command;
    w.format = Arc::new(format);
    live(&mut w);
    let color = |w: &World, id: ObjectId| InterpEnv::object(w, id).unwrap().characteristics.colors;
    assert_eq!(color(&w, lead).bits(), 16);
    assert_eq!(w.leader_identity(P1), 16);
    assert_eq!(w.leader_identity(P2), 0);
}

/// REQ-LAYER-001. CR 201.2, 613.1c. An object with the names of all cards of a kind beside its own.
#[test]
fn req_layer_001_names_of_many_cards() {
    let kind = json!({"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}},
        {"op":"NOT","condition":{"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}}}]});
    let gives = |filter: Value| {
        rule(json!({"type":"CHAR","layer":"3","affected":{"ref":"SELF"},
            "modification":{"op":"ADD_CARD_NAMES","filter":filter}}))
    };
    assert!(!refused("Creature", gives(kind.clone())));
    assert!(refused("Creature", gives(json!({"pred":"IS_CREATURE"}))));
    let (mut w, source) = main_phase();
    for (name, card_type, legendary) in [
        ("test.one", "Creature", false),
        ("test.two", "Creature", false),
        ("test.great", "Creature", true),
        ("test.rock", "Artifact", false),
    ] {
        let mut def = card(name, card_type, 0, json!([]));
        if legendary {
            def.faces[0].supertypes = vec!["Legendary".into()];
        }
        Arc::make_mut(&mut w.catalog).insert(name.into(), def);
    }
    let own = face(&mut w, source).name.clone();
    set(&mut w, source, gives(kind));
    let names = InterpEnv::object(&w, source).unwrap().characteristics.names;
    for name in [own.as_str(), "test.one", "test.two"] {
        assert!(names.contains(name), "{name}");
    }
    assert!(!names.contains("test.great") && !names.contains("test.rock"));
}

/// A spell of P2 on the stack with `abilities` and one target in its slot 0.
fn aimed(w: &mut World, card_type: &str, abilities: Value, target: ObjectId) -> ObjectId {
    let held = put(w, P2, ZoneKind::Hand, card_type);
    set(w, held, abilities);
    let req = CastRequest {
        caster: P2,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    let proposal = Proposal {
        targets: vec![vec![ChoiceTarget::Object(target)]],
        ..Proposal::default()
    };
    w.finish_entry(&req, spell, &proposal).unwrap();
    spell
}

fn aimed_spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps,
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
            "pred":"IS_PERMANENT"}}]}])
}

fn naming(p: PlayerId, source: ObjectId, name: &str, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(p, source);
    ctx.bindings
        .insert(name.to_owned(), vec![Referent::Object(id)]);
    ctx
}

/// REQ-DSL-010. CR 608.2c, 701.8a. A spell is countered if it would destroy one of my lands.
#[test]
fn req_dsl_010_counter_a_spell_that_would_destroy() {
    let answer = native(
        "native.spell.counter_if_destroys",
        json!({"objects":bound("$it"),"destroys":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"HAS_CARD_TYPE","value":{"name":"Land"}},
            {"pred":"CONTROLLED_BY","player":me()}]}}),
    );
    round_trip(&answer);
    let destroy = json!({"op":"DESTROY","objects":target()});
    let never = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"LITERAL":0},
        "rhs":{"LITERAL":1}},"then":[destroy.clone()]});
    let countered = |steps: Value, card_type: &str, tough: bool| {
        let (mut w, source) = main_phase();
        let land = put(&mut w, P1, ZoneKind::Battlefield, card_type);
        if tough {
            let keyword = json!([{"kind":"KEYWORD","abilityId":"k","keyword":"INDESTRUCTIBLE"}]);
            set(&mut w, land, keyword);
        }
        let spell = aimed(&mut w, "Sorcery", aimed_spell(steps), land);
        let ctx = naming(P1, source, "$it", spell);
        run_as(&mut w, &ctx, answer.clone());
        w.play.stack.is_empty()
    };
    assert!(countered(json!([destroy.clone()]), "Land", false));
    assert!(!countered(json!([destroy.clone()]), "Creature", false));
    assert!(!countered(json!([destroy]), "Land", true));
    assert!(!countered(json!([never]), "Land", false));
    let everything =
        json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}});
    assert!(countered(json!([everything]), "Land", false));
}

/// REQ-DSL-010. CR 400.7, 707.10. A spell waits in exile and comes back with its target.
#[test]
fn req_dsl_010_spell_that_comes_back() {
    let delay = |kind: Value| {
        native(
            "native.spell.delay",
            json!({"objects":bound("$it"),"kind":kind,"counters":{"LITERAL":2}}),
        )
    };
    round_trip(&delay(json!("delay")));
    let back = |id: &str| {
        native(
            "native.spell.put_back",
            json!({"objects":bound(id),"kind":"delay"}),
        )
    };
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let steps = json!([{"op":"DESTROY","objects":target()}]);
    let spell = aimed(&mut w, "Sorcery", aimed_spell(steps), bear);
    let card = w.zones.object(spell).unwrap().card;
    let ctx = naming(P1, source, "$it", spell);
    run_as(&mut w, &ctx, delay(json!("delay")));
    assert!(w.play.stack.is_empty());
    let exiled = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(exiled).unwrap().zone, ZoneId::Exile);
    assert_eq!(w.events.markers().counters(exiled)["delay"], 2);
    assert_eq!(w.play.delayed_spells.len(), 1);
    let ctx = naming(P2, source, "$card", exiled);
    run_as(&mut w, &ctx, back("$card"));
    assert!(w.play.stack.is_empty());
    run_as(&mut w, &ctx, back("$card"));
    let entry = w.play.stack.last().unwrap().clone();
    assert_eq!((entry.controller, entry.targets.len()), (P2, 1));
    assert_eq!(entry.targets[0].target, ChoiceTarget::Object(bear));
    assert_eq!(w.zones.object_of_card(card), Some(entry.id));
    assert!(w.play.delayed_spells.is_empty());
    let mut choices = ChoiceContext::auto_default();
    w.resolve_top(&mut choices).unwrap();
    assert!(w.permanents.get(bear).is_none());
    let left = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(left).unwrap().zone, ZoneId::Graveyard(P2));
}

/// REQ-DSL-010. CR 707.12, 708.2. A permanent whose card is an instant is copied as that card.
#[test]
fn req_dsl_010_copy_of_the_card_under_a_permanent() {
    let copy = native(
        "native.copy.cast_copy_of_card",
        json!({"objects":{"ref":"SELF"},"withoutPaying":true}),
    );
    let (mut w, source) = main_phase();
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Instant");
    let id = w.zones.object(dead).unwrap().card;
    set(&mut w, dead, spell(json!([gain(json!({"LITERAL":3}))])));
    let enter = json!({"op":"MOVE","objects":bound("$it"),"toZone":"BATTLEFIELD","faceDown":true,
        "faceDownAs":{"power":3,"toughness":3,"cardTypes":["Creature"]}});
    let ctx = naming(P1, source, "$it", dead);
    run_as(&mut w, &ctx, enter);
    let hidden = w.zones.object_of_card(id).unwrap();
    let mut gone = w.clone();
    run(&mut w, hidden, copy.clone());
    assert_eq!(w.play.stack.len(), 1);
    assert_ne!(w.play.stack[0].source, Some(hidden));
    // It works the same after the creature has left.
    gone.execute_one(GameEvent::ZoneChange {
        object: hidden,
        request: MoveRequest::new(ZoneKind::Exile),
        cause: crate::events::ZoneChangeCause::Exile,
    })
    .unwrap();
    run(&mut gone, hidden, copy);
    assert_eq!(gone.play.stack.len(), 1);
}

/// REQ-ING-008. Members that nothing reads are refused.
#[test]
fn req_ing_008_malformed_spell_natives() {
    for (id, params) in [
        (
            "native.spell.delay",
            json!({"objects":target(),"kind":"delay"}),
        ),
        (
            "native.spell.delay",
            json!({"objects":target(),"kind":"","counters":{"LITERAL":1}}),
        ),
        ("native.spell.put_back", json!({"objects":target()})),
        (
            "native.spell.counter_if_destroys",
            json!({"objects":target()}),
        ),
    ] {
        assert!(
            refused("Sorcery", spell(json!([native(id, params)]))),
            "{id}"
        );
    }
}

/// REQ-LAYER-001. CR 612.1, 613.1c. While a permanent says so, every color word is the chosen one.
#[test]
fn req_layer_001_all_color_words_changed() {
    let law = zone_rule("COLOR_WORDS", "chosenColor", json!(true));
    assert!(!refused("Enchantment", rule(law.clone())));
    assert!(refused(
        "Enchantment",
        rule(zone_rule("COLOR_WORDS", "chosenColor", json!("red")))
    ));
    let of = |color: &str| json!({"pred":"HAS_COLOR","value":{"name":color}});
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        bear,
        json!([{"kind":"ACTIVATED","abilityId":"a","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],
                "op":"AND","conditions":[of("black"),of("green")]}}]}]),
    );
    let text = |w: &World, id: ObjectId| {
        let view = InterpEnv::object(w, id).unwrap();
        serde_json::to_string(&view.characteristics.abilities).unwrap()
    };
    let before = text(&w, bear);
    let kill = json!([{"kind":"SPELL","abilityId":"test.spell",
        "effect":[{"op":"DESTROY","objects":target()}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
            "op":"AND","conditions":[{"pred":"IS_PERMANENT"},of("black")]}}]}]);
    let old = aimed(&mut w, "Instant", kill.clone(), bear);
    let word = crate::memory::ChoiceValue::Color("R".into());
    (w.memories.get_mut_or_default(source)).set_persistent_choice("chosenColor", word);
    set(&mut w, source, rule(law));
    live(&mut w);
    let now = text(&w, bear);
    assert!(now.contains("red") && !now.contains("black") && !now.contains("green"));
    let slots = |w: &World, id: ObjectId| serde_json::to_string(&w.play.slots[&id]).unwrap();
    assert!(slots(&w, old).contains("red") && !slots(&w, old).contains("black"));
    let new = aimed(&mut w, "Instant", kill, bear);
    assert!(slots(&w, new).contains("red") && !slots(&w, new).contains("black"));
    // The words come back when the permanent has left.
    w.execute_one(GameEvent::ZoneChange {
        object: source,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: crate::events::ZoneChangeCause::Other,
    })
    .unwrap();
    live(&mut w);
    assert_eq!(text(&w, bear), before);
}
