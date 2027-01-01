// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Lists of names, fights that a creature wins and the two colors chosen for a card of a deck
//! (REQ-DSL-003, REQ-EVENT-001, REQ-FMT-002). Synthetic cards only (R5).
use super::super::test_support::{self, P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoicePayload, ChoiceResponse};
use crate::format::DeckSubmission;
use crate::interp::{EvalContext, Referent};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use serde_json::{Value, json};
use std::collections::BTreeSet;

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

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn resolve(w: &mut World) {
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

fn number(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn listed(names: &[&str]) -> Value {
    json!({"pred":"HAS_NAME","names":names})
}

fn all() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn in_play(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).is_some()
}

fn settle(w: &mut World) {
    crate::turn::settle_before_priority(w, &mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

/// A card of the type in the zone, with the name.
fn named(w: &mut World, zone: ZoneKind, kind: &str, name: &str) -> ObjectId {
    let id = put(w, P1, zone, kind);
    face(w, id).name = name.into();
    live(w);
    id
}

/// REQ-DSL-003. CR 201.2a. A list of names, in order and without repetition.
#[test]
fn req_dsl_003_list_of_names() {
    let read = |v: &Value| serde_json::from_value::<PredicateAST>(v.clone());
    let good = listed(&["Synthetic Ape", "Synthetic Bee"]);
    assert_eq!(serde_json::to_value(read(&good).unwrap()).unwrap(), good);
    let many: Vec<String> = (0..1001).map(|n| format!("Synthetic {n:04}")).collect();
    let mut two = good.clone();
    two["value"] = json!({"name":"Synthetic Ape"});
    for bad in [
        listed(&[]),
        listed(&[""]),
        listed(&["Synthetic Bee", "Synthetic Ape"]),
        listed(&["Synthetic Ape", "Synthetic Ape"]),
        json!({"pred":"HAS_NAME","names":"Synthetic Ape"}),
        json!({"pred":"HAS_NAME","names":many}),
        two,
    ] {
        assert!(read(&bad).is_err(), "{bad}");
    }
    assert!(read(&json!({"pred":"HAS_NAME","names":many[1..]})).is_ok());
}

/// REQ-DSL-003, REQ-CAST-001. CR 603.8, 701.21a. Permanents with one of the names are sacrificed,
/// and such cards can't be played.
#[test]
fn req_dsl_003_permanents_and_cards_with_listed_names() {
    let names = listed(&["Synthetic Ape", "Synthetic Bee", "Synthetic Flask"]);
    let others = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        names.clone(),{"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]});
    let found = json!({"COUNT":others});
    let bar = |action: &str, zones: Value| {
        let mut cards = names.clone();
        cards["zones"] = zones;
        json!({"type":"RULE","kind":"PROHIBITION","action":action,"players":all(),"objects":cards})
    };
    let hidden = json!(["HAND", "GRAVEYARD", "EXILE", "LIBRARY", "COMMAND"]);
    let flask = json!([
        {"kind":"TRIGGERED","abilityId":"test.pour","trigger":{"mode":"STATE","state":
            {"pred":"COMPARE","cmp":"GE","lhs":found,"rhs":number(1)}},
            "effect":[{"op":"SACRIFICE","player":all(),"selector":others,"count":found}]},
        {"kind":"STATIC","abilityId":"test.cork","effects":[
            bar("CAST", json!(["STACK"])), bar("PLAY_LAND", hidden)]}]);
    assert!(!refused("Artifact", flask.clone()));
    let (mut w, source) = main_phase();
    face(&mut w, source).name = "Synthetic Flask".into();
    let ape = named(&mut w, ZoneKind::Battlefield, "Creature", "Synthetic Ape");
    let cat = named(&mut w, ZoneKind::Battlefield, "Creature", "Synthetic Cat");
    let spells = ["Synthetic Bee", "Synthetic Cat"]
        .map(|name| named(&mut w, ZoneKind::Hand, "Artifact", name));
    let lands =
        ["Synthetic Bee", "Synthetic Cat"].map(|name| named(&mut w, ZoneKind::Hand, "Land", name));
    for id in spells {
        face(&mut w, id).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    }
    live(&mut w);
    let can = |w: &World| {
        let all = w.priority_actions(P1);
        let has = |id: ObjectId| {
            all.iter().any(|a| match a {
                ChoiceResponse::PlayLand { object, .. }
                | ChoiceResponse::InitiateCast { object, .. } => *object == id,
                _ => false,
            })
        };
        (spells.map(has), lands.map(has))
    };
    assert_eq!(can(&w), ([true; 2], [true; 2]));
    set(&mut w, source, flask);
    assert_eq!(can(&w), ([false, true], [false, true]));
    settle(&mut w);
    resolve(&mut w);
    assert!(!in_play(&w, ape) && in_play(&w, cat) && in_play(&w, source));
}

/// REQ-EVENT-001. CR 701.14a. A creature wins a fight if it is still there after the state-based
/// actions and the other one died.
#[test]
fn req_event_001_creature_wins_a_fight() {
    let it = json!({"ref":"BOUND","var":"$it"});
    let won =
        |subject: Value| json!({"mode":"EVENT","event":{"kind":"WON_FIGHT","subject":subject}});
    let draw = json!([{"op":"DRAW","player":me(),"count":number(1)}]);
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.watch",
        "trigger":won(json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})),"effect":draw}]);
    assert!(!refused("Creature", watch.clone()));
    let mut wrong = watch.clone();
    wrong[0]["trigger"]["event"]["filters"] = json!({"revealed":true});
    assert!(refused("Creature", wrong));
    // Own power, the other's power, and the cards that one spell draws.
    for (own, other, drawn, watched) in [(3, 1, 1, 1), (1, 3, 0, 1), (2, 2, 0, 0), (1, 1, 0, 0)] {
        for spell in [true, false] {
            let (mut w, source) = main_phase();
            for _ in 0..3 {
                put(&mut w, P1, ZoneKind::Library, "Creature");
            }
            let [a, b] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
            for (id, n) in [(a, own), (b, other)] {
                face(&mut w, id).power = Some(ValueExpressionAST::Literal(n));
            }
            live(&mut w);
            let held = |w: &World| w.zones.contents(ZoneId::Hand(P1)).len();
            let before = held(&w);
            let mut ctx = super::environment::context(P1, a);
            ctx.bindings.insert("$it".into(), vec![Referent::Object(b)]);
            if spell {
                let wait = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                    "trigger":won(json!({"ref":"SELF"})),"effect":draw});
                run_as(&mut w, &ctx, wait);
            } else {
                set(&mut w, source, watch.clone());
            }
            let fight = json!({"op":"FIGHT","first":{"ref":"SELF"},"second":it});
            run_as(&mut w, &ctx, fight);
            assert_eq!(held(&w), before);
            settle(&mut w);
            let expected = if spell { drawn } else { watched };
            assert_eq!(w.play.stack.len(), expected, "{own} {other} {spell}");
            assert!(w.play.fights.is_empty() && w.play.hooks.flow.delayed.is_empty());
            if expected > 0 {
                resolve(&mut w);
            }
            assert_eq!(held(&w), before + expected);
        }
    }
}

/// REQ-FMT-004. A random card with one of the names goes to exile, where it can be cast for free.
#[test]
fn req_fmt_004_random_card_of_a_list_cast_from_exile() {
    let step = json!({"op":"FOLLOW_MOVE","bind":"$m","body":[
        {"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{"kind":"CONJURE_RANDOM",
            "objects":listed(&["Synthetic Jolt", "Synthetic Song"]),"count":number(1),"zone":"EXILE"}},
        {"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$m"},"who":me(),
            "duration":{"kind":"UNTIL_END_OF_TURN"},"alsoAs":"CAST_WITHOUT_PAYING"}]});
    let (mut w, source) = main_phase();
    let mut format = (*w.format).clone();
    format.digital_extensions.enabled = true;
    w.format = Arc::new(format);
    for name in ["Synthetic Jolt", "Synthetic Noise"] {
        let mut def = defs().remove(0);
        def.card_def_id = name.to_lowercase();
        def.support_status = fineprint_dsl::card::SupportStatus::AutoParsed;
        let f = &mut def.faces[0];
        f.name = name.into();
        f.card_types = vec!["Sorcery".into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
        f.abilities = vec![];
        Arc::make_mut(&mut w.catalog).insert(name.to_lowercase(), def.seal().unwrap());
    }
    run(&mut w, source, step);
    live(&mut w);
    let exiled = w.zones.contents(ZoneId::Exile);
    assert_eq!(exiled.len(), 1);
    assert_eq!(face(&mut w, exiled[0]).name, "Synthetic Jolt");
    let casts = |w: &World| {
        let all = w.priority_actions(P1);
        all.iter().any(
            |a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if *object == exiled[0]),
        )
    };
    // No mana is available.
    assert!(casts(&w));
}

/// A land that makes one mana of one of the two colors chosen for it.
fn spires() -> CardDefinitionDSL {
    let mut abilities: Vec<Value> = ["W", "U", "B", "R", "G"]
        .iter()
        .map(|c| {
            json!({"kind":"ACTIVATED","abilityId":format!("test.mana.{c}"),"isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","version":1,
                    "id":"native.mana.add","params":{"chosenColor":c,"player":me()}}]})
        })
        .collect();
    abilities.push(circles("TWO"));
    let mut def = defs().remove(0);
    def.card_def_id = "test.spires".into();
    let f = &mut def.faces[0];
    f.name = "Synthetic Spires".into();
    f.card_types = vec!["Land".into()];
    f.subtypes = vec![];
    (f.power, f.toughness, f.mana_cost) = (None, None, None);
    f.abilities = serde_json::from_value(json!(abilities)).unwrap();
    def.seal().unwrap()
}

fn circles(choose: &str) -> Value {
    json!({"kind":"STATIC","abilityId":"test.circles","effects":[{"type":"RULE",
        "kind":"ZONE_RULE","action":"DECK_COLORS","choose":choose}]})
}

/// REQ-FMT-002. Two colors chosen for a card as the deck is made.
#[test]
fn req_fmt_002_two_colors_of_a_card_in_a_deck() {
    assert!(!refused("Land", json!([circles("TWO")])));
    assert!(refused("Land", json!([circles("ONE")])));
    let mut cards = defs();
    cards.push(spires());
    let deck = |ids: &[(&str, u32)]| {
        let mut d = test_support::deck_of("test.spires", 2);
        for &(id, count) in ids {
            let mut more = test_support::deck_of(id, count);
            d.main.append(&mut more.main);
        }
        d
    };
    let chosen = |d: &DeckSubmission| {
        crate::format::deck_colors::chosen(d, &|id| cards.iter().find(|c| c.card_def_id == id))
            .map(|all| all.into_values().collect::<Vec<_>>())
    };
    use test_support::{BLACK, GREEN, RED};
    // Most needed first, then the order of the colors.
    assert_eq!(chosen(&deck(&[])), Some(vec![0b00011]));
    assert_eq!(chosen(&deck(&[(GREEN, 1)])), Some(vec![0b10001]));
    assert_eq!(
        chosen(&deck(&[(BLACK, 1), (RED, 2), (GREEN, 3)])),
        Some(vec![0b11000])
    );
    let plain = deck(&[(GREEN, 3)]);
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("cardColors")
            .is_none()
    );
    let say = |id: &str, words: &[&str]| {
        let mut d = plain.clone();
        let words = words.iter().map(|w| (*w).to_owned()).collect();
        d.card_colors = [(id.to_owned(), words)].into();
        d
    };
    let stated = say("test.spires", &["red", "blue"]);
    assert_eq!(chosen(&stated), Some(vec![0b01010]));
    let wire = serde_json::to_value(&stated).unwrap();
    assert_eq!(
        serde_json::from_value::<DeckSubmission>(wire).unwrap(),
        stated
    );
    let mut engine = test_support::engine();
    let report = engine.register_card_definitions(vec![spires()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = test_support::config(crate::format::TimeoutPolicy::AutoPass);
    for bad in [
        say("test.spires", &["red"]),
        say("test.spires", &["red", "red"]),
        say("test.spires", &["red", "blue", "green"]),
        say("test.spires", &["red", "purple"]),
        say(GREEN, &["red", "blue"]),
        say("test.absent", &["red", "blue"]),
    ] {
        assert!(!engine.validate_deck(&bad, &config.format).valid);
    }
    let result = engine.validate_deck(&stated, &config.format);
    assert!(result.valid, "{result:?}");
    // In the match the land makes only mana of those colors.
    config.decks = vec![stated, say("test.spires", &["white", "green"])];
    let id = engine.create_match(config, 5).unwrap();
    let mut seen = BTreeMap::new();
    for _ in 0..60 {
        let Some((player, mut action)) = test_support::scripted(&engine, id) else {
            break;
        };
        let pending = engine.get_pending_choice(id).unwrap().unwrap();
        if let ChoicePayload::PriorityAction { actions, .. } = &pending.payload {
            let mana = actions.iter().filter_map(|a| match a {
                ChoiceResponse::Activate { ability_id, .. } => Some(ability_id.clone()),
                _ => None,
            });
            seen.entry(player)
                .or_insert_with(BTreeSet::new)
                .extend(mana);
            if let Some(land) =
                (actions.iter()).find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
            {
                action = crate::api::PlayerAction::Respond {
                    request_id: pending.request_id,
                    response: land.clone(),
                };
            }
        }
        engine.submit_action(id, player, action).unwrap();
    }
    let makes = |p| {
        seen[&p]
            .iter()
            .map(|a| a.trim_start_matches("test.mana."))
            .collect::<String>()
    };
    assert_eq!((makes(P1), makes(P2)), ("RU".into(), "GW".into()));
}

/// REQ-LAYER-003. CR 109.5, 303.4, 613.4c. A size can count the cards in the hand, graveyard and
/// library of the player who controls the source or what it is attached to, and read a speed.
#[test]
fn req_layer_003_size_counts_cards_of_the_attached_controller() {
    use crate::permanent::AttachTarget;
    let (mut w, source) = main_phase();
    let host = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    for _ in 0..3 {
        put(&mut w, P2, ZoneKind::Hand, "Instant");
    }
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    put(&mut w, P2, ZoneKind::Graveyard, "Instant");
    for owner in [P1, P2] {
        put(&mut w, owner, ZoneKind::Library, "Creature");
    }
    let creature = |id: &ObjectId| {
        let card = w.zones.object(*id).unwrap().card;
        w.defs[&card].faces[0].card_types == ["Creature"]
    };
    let library = w.zones.contents(ZoneId::Library(P1));
    let mine = library.iter().filter(|id| creature(id)).count();
    w.permanents
        .attach(source, AttachTarget::Permanent(host))
        .unwrap();
    w.game.player_mut(P1).unwrap().set_counter("speed", 3);
    let host_controller = json!({"ref":"CONTROLLER_OF","of":{"ref":"ENCHANTED"}});
    let count = |zone: &str, who: Value, what: &str| {
        json!({"COUNT":{"zones":[zone],"op":"AND","conditions":[
            {"pred":"OWNED_BY","player":who},{"pred":what}]}})
    };
    for (power, added) in [
        (
            count("HAND", host_controller.clone(), "IS_CARD_OR_TOKEN"),
            3,
        ),
        (count("GRAVEYARD", host_controller, "IS_CREATURE"), 1),
        (
            count("LIBRARY", me(), "IS_CREATURE"),
            i64::try_from(mine).unwrap(),
        ),
        (
            json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"SPEED"}}),
            3,
        ),
    ] {
        let ability = json!([{"kind":"STATIC","abilityId":"test.size","effects":[{"type":"CHAR",
            "layer":"7c","affected":{"ref":"ENCHANTED"},
            "modification":{"op":"MODIFY_PT","power":power,"toughness":0}}]}]);
        set(&mut w, source, ability);
        let now = crate::interp::InterpEnv::object(&w, host).unwrap().power;
        assert_eq!(now, Some(2 + added), "{power}");
    }
}
