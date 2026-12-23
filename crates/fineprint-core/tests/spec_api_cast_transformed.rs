// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CAST-001, REQ-OBJ-002, REQ-DSL-010: nonmodal double-faced cards cast "transformed" or
//! "converted" by an alternative cost or by an instruction, in live matches (CR 702.146a,
//! 702.146b, 702.162a, 712.6b, 712.8, 712.10). Synthetic cards only.
#[path = "spec_api_siege_defeat_support.rs"]
mod s;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use fineprint_dsl::effect::Instruction;
use s::*;
use serde_json::{Value, json};

const YOU: &str = "PLAYER_1";
const PROBE: &str = "test.probe";
const PROBE_BACK: &str = "test.probe_back";

/// A creature with the mana cost {3}, "When this enters, you gain 500 life" and `extra`, and this
/// back face.
fn probe(extra: &[Value], back: CardDefinitionDSL) -> CardDefinitionDSL {
    let mut abilities = vec![enters_gain(500)];
    abilities.extend_from_slice(extra);
    double(
        card(PROBE, "Creature", &[], "{3}", json!(abilities)),
        back,
        LayoutBehavior::DfcNonmodal,
    )
}
/// A back face of `kind` with "When this enters, you gain 10 life" and `extra`.
fn back(kind: &str, extra: &[Value]) -> CardDefinitionDSL {
    let mut abilities = vec![enters_gain(10)];
    abilities.extend_from_slice(extra);
    card(PROBE_BACK, kind, &[], "{0}", json!(abilities))
}
fn one_mana() -> Value {
    json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}]})
}
fn disturb() -> Value {
    keyword("DISTURB", one_mana())
}
/// "Put the creature cards in your hand into your graveyard", as "bin".
fn bin() -> (&'static str, Value) {
    let effect = json!([{"op": "MOVE", "objects": owned(you(), "HAND", "Creature"),
        "toZone": "GRAVEYARD"}]);
    ("bin", effect)
}
/// "Counter each noncreature or creature spell": every kind of back face used here.
fn stop() -> (&'static str, Value) {
    ("stop", json!([counter("Creature"), counter("Enchantment")]))
}
fn idle() -> (&'static str, Value) {
    ("idle", json!([gain(1)]))
}

fn front() -> (String, Vec<String>, i64) {
    face(PROBE, "Creature", 3)
}
/// The back face with the mana value of the front face (CR 202.3b).
fn behind(kind: &str) -> (String, Vec<String>, i64) {
    face(PROBE_BACK, kind, 3)
}

/// The console and `others` on the battlefield, the probe's physical card in hand.
fn ready(
    probe: CardDefinitionDSL,
    abilities: &[(&str, Value)],
    others: Vec<CardDefinitionDSL>,
) -> (Table, Value) {
    let ids: Vec<String> = others.iter().map(|c| c.card_def_id.clone()).collect();
    let mut cards = vec![probe, console(abilities)];
    cards.extend(others);
    let mut t = table(cards);
    for id in &ids {
        t.act(id, None);
    }
    t.act(CONSOLE, None);
    let card = t.objects("hands", PROBE)[0]["cardId"].clone();
    (t, card)
}

/// The casts of the card that are offered now: face, mode and answer.
fn casts(t: &Table, card: &Value) -> Vec<(u32, String, R)> {
    let id = place(t, card).1["objectId"].clone();
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    actions
        .into_iter()
        .filter_map(|a| match &a {
            R::InitiateCast {
                object,
                face_index,
                cast_mode,
            } if id == format!("OBJ_{}", object.get()) => {
                Some((*face_index, cast_mode.clone(), a.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Casts the card the one way that is not NORMAL, for its alternative cost, and leaves the spell
/// on the stack. Returns the mana costs paid.
fn cast_alternatively(t: &mut Table, card: &Value) -> Vec<String> {
    let mut ways = casts(t, card);
    ways.retain(|w| w.1 != "NORMAL");
    assert_eq!(ways.len(), 1, "one alternative: {ways:?}");
    submit(t, ways.remove(0).2);
    let mut paid = vec![];
    while !has_priority(t) {
        let q = t.request();
        let mut answer = sensible(&q, true);
        match &q.payload {
            ChoicePayload::ChooseCostsAndX {
                alternative_costs, ..
            } if !alternative_costs.is_empty() => {
                if let R::ConfigureCosts { alternative, .. } = &mut answer {
                    *alternative = Some(0);
                }
            }
            ChoicePayload::PayManaAndCosts { locked_total, .. } => {
                paid.push(locked_total.clone());
            }
            _ => {}
        }
        submit(t, answer);
    }
    paid
}

fn tapped(t: &Table, id: &str) -> bool {
    let card = permanent_card(t, id);
    place(t, &card).1["status"]["tapped"] == true
}

/// The spell on the stack has the back face; it resolves and enters with the back face up, as if
/// it had never been anything else: only the back face sees it enter, nothing transforms.
fn assert_enters_back_face_up(t: &mut Table, card: &Value, kind: &str) {
    assert_spell(t, card, YOU, &behind(kind));
    let life = t.life(1);
    assert_eq!(settle(t, true), []);
    let (zone, o) = place(t, card);
    assert_eq!(zone, "battlefield");
    assert_eq!(shows(&o), behind(kind));
    assert_eq!(t.life(1), life + 10, "front 500, transformed 100");
}

// ---------------------------------------------------------------------------------------------
// Disturb.

/// REQ-CAST-001, REQ-OBJ-002; CR 702.146a, 702.146b, 712.6b, 712.10, 202.3b: a card cast from the
/// graveyard for its disturb cost is on the stack and then on the battlefield with its back face
/// up. It has no "exile it instead": it goes to the graveyard as its front face.
#[test]
fn req_cast_001_disturb_casts_the_back_face() {
    for kind in ["Creature", "Enchantment"] {
        let wreck = json!([
            {"op": "DESTROY", "objects": of_type("Creature")},
            {"op": "DESTROY", "objects": of_type("Enchantment")}
        ]);
        let (mut t, card) = ready(
            probe(&[disturb()], back(kind, &[])),
            &[bin(), ("wreck", wreck)],
            vec![rock("{C}"), transform_watcher()],
        );
        assert!(
            casts(&t, &card).is_empty(),
            "{{3}} with one mana, and no disturb from hand"
        );
        fire(&mut t, "bin");
        assert_eq!(shows(&place(&t, &card).1), front(), "CR 712.6a");
        let paid = cast_alternatively(&mut t, &card);
        assert!(paid.iter().all(|c| c == "{1}"), "{paid:?}");
        assert!(tapped(&t, "test.rock"), "the disturb cost was paid");
        assert_enters_back_face_up(&mut t, &card, kind);

        fire(&mut t, "wreck");
        settle(&mut t, true);
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "graveyards", "no exile instead");
        assert_eq!(shows(&o), front());
    }
}

/// REQ-CAST-001, REQ-OBJ-002; CR 702.146a, 712.6a: a countered disturb spell is in the graveyard
/// with its front face, and can be cast for its disturb cost again.
#[test]
fn req_cast_001_countered_disturb_spell_returns_to_its_front_face() {
    let (mut t, card) = ready(
        probe(&[disturb()], back("Enchantment", &[])),
        &[bin(), stop()],
        vec![rock("{C}{C}")],
    );
    fire(&mut t, "bin");
    cast_alternatively(&mut t, &card);
    assert_spell(&t, &card, YOU, &behind("Enchantment"));
    fire(&mut t, "stop");
    settle(&mut t, true);
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "graveyards");
    assert_eq!(shows(&o), front());
    cast_alternatively(&mut t, &card);
    assert_enters_back_face_up(&mut t, &card, "Enchantment");
}

/// REQ-CAST-001; CR 101.2, 601.3, 601.3e, 712.8c: only the back face counts for "can't cast".
#[test]
fn req_cast_001_disturb_is_prohibited_by_the_back_face_only() {
    for (banned, offered) in [("Creature", true), ("Enchantment", false)] {
        let (mut t, card) = ready(
            probe(&[disturb()], back("Enchantment", &[])),
            &[bin()],
            vec![rock("{C}"), cannot_cast(banned)],
        );
        fire(&mut t, "bin");
        assert_eq!(!casts(&t, &card).is_empty(), offered, "no {banned} spells");
        if offered {
            cast_alternatively(&mut t, &card);
            assert_enters_back_face_up(&mut t, &card, "Enchantment");
        }
    }
}

/// REQ-CAST-001; CR 118.9d, 601.2f, 712.8c: a cost increase for creature spells applies if the
/// back face is a creature, not because the front face is one.
#[test]
fn req_cast_001_cost_changes_of_a_disturb_spell_see_the_back_face() {
    for (kind, mana, offered) in [
        ("Creature", "{C}", false),
        ("Creature", "{C}{C}", true),
        ("Enchantment", "{C}", true),
    ] {
        let (mut t, card) = ready(
            probe(&[disturb()], back(kind, &[])),
            &[bin()],
            vec![rock(mana), tax()],
        );
        fire(&mut t, "bin");
        assert_eq!(!casts(&t, &card).is_empty(), offered, "{kind} with {mana}");
        if offered {
            cast_alternatively(&mut t, &card);
            assert_enters_back_face_up(&mut t, &card, kind);
        }
    }
}

/// REQ-CAST-001; CR 702.146a, 702.8a, 712.8c: the timing is that of the back face: with flash there
/// the card can be cast while something is on the stack; flash on the front face does not help.
#[test]
fn req_cast_001_timing_of_a_disturb_spell_is_that_of_the_back_face() {
    let flash = |id: &str| json!({"kind": "KEYWORD", "abilityId": id, "keyword": "FLASH"});
    for (on_front, on_back) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut extra = vec![disturb()];
        if on_front {
            extra.push(flash("flash_front"));
        }
        let behind = if on_back {
            vec![flash("flash_back")]
        } else {
            vec![]
        };
        let (mut t, card) = ready(
            probe(&extra, back("Creature", &behind)),
            &[bin(), idle()],
            vec![rock("{C}")],
        );
        fire(&mut t, "bin");
        assert_eq!(
            casts(&t, &card).len(),
            1,
            "a main phase with an empty stack"
        );
        t.begin(CONSOLE, Some("idle"));
        assert_eq!(t.request().chooser, P1);
        assert_eq!(
            !casts(&t, &card).is_empty(),
            on_back,
            "flash on the front {on_front}, on the back {on_back}"
        );
    }
}

/// REQ-CAST-001; CR 305.9, 712.8c: a land back face cannot be cast for a disturb cost.
#[test]
fn req_cast_001_disturb_does_not_cast_a_land() {
    let land = card(PROBE_BACK, "Land", &[], "{0}", json!([]));
    let (mut t, card) = ready(
        probe(&[disturb()], land),
        &[bin()],
        vec![rock("{C}{C}{C}{C}")],
    );
    fire(&mut t, "bin");
    assert!(casts(&t, &card).is_empty(), "{:?}", casts(&t, &card));
}

// ---------------------------------------------------------------------------------------------
// Alternative costs from the hand.

/// Abilities that give the alternative cost {1} for the back face of a card in hand. A grant is
/// identified by its keyword; the cast mode alone decides the face.
fn alternatives() -> Vec<(&'static str, Value)> {
    let raw = |mode: &str| {
        json!({"kind": "STATIC", "abilityId": "alt", "effects": [{"type": "RULE",
            "kind": "ALT_COST_GRANT", "keyword": "EVOKE", "castMode": mode,
            "cost": [{"cost": "PAY_MANA", "mana": "{1}"}]}]})
    };
    vec![
        ("keyword", keyword("MORE_THAN_MEETS_THE_EYE", one_mana())),
        ("converted", raw("CONVERTED")),
        ("transformed", raw("TRANSFORMED")),
    ]
}

/// REQ-CAST-001, REQ-OBJ-002; CR 702.162a, 712.6b, 712.8a, 712.10, 202.3b: "converted" and
/// "transformed" are the same: the spell and the permanent have the back face up.
#[test]
fn req_cast_001_converted_alternative_cost_casts_the_back_face() {
    for (what, ability) in alternatives() {
        let (mut t, card) = ready(
            probe(&[ability], back("Artifact", &[])),
            &[],
            vec![rock("{C}"), transform_watcher()],
        );
        assert_eq!(casts(&t, &card).len(), 1, "{what}: {{3}} is too much");
        let paid = cast_alternatively(&mut t, &card);
        assert!(paid.iter().all(|c| c == "{1}"), "{what}: {paid:?}");
        assert!(tapped(&t, "test.rock"), "{what}");
        assert_enters_back_face_up(&mut t, &card, "Artifact");
    }
}

/// REQ-CAST-001, REQ-OBJ-002; CR 712.8: a double-faced spell is cast with its front face up by
/// default: the ordinary cast of a card with such an ability is offered once, for the front face,
/// and has the front face on the stack and on the battlefield.
#[test]
fn req_obj_002_ordinary_cast_is_the_front_face() {
    let mut all = alternatives();
    all.push(("disturb", disturb()));
    for (what, ability) in all {
        let (mut t, card) = ready(
            probe(&[ability], back("Artifact", &[])),
            &[],
            vec![rock("{C}{C}{C}"), transform_watcher()],
        );
        let mut normal = casts(&t, &card);
        normal.retain(|w| w.1 == "NORMAL");
        assert_eq!(normal.len(), 1, "{what}: {normal:?}");
        assert_eq!(normal[0].0, 0, "{what}: the front face");
        submit(&mut t, normal.remove(0).2);
        finish(&mut t, true);
        assert_spell(&t, &card, YOU, &front());
        let life = t.life(1);
        settle(&mut t, true);
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "battlefield", "{what}");
        assert_eq!(shows(&o), front(), "{what}");
        assert_eq!(t.life(1), life + 500, "{what}");
    }
}

/// REQ-OBJ-002, REQ-CAST-001; CR 712.8: a nonmodal double-faced card without such an ability never
/// offers its back face, even one that could be paid for.
#[test]
fn req_obj_002_back_face_is_not_offered_without_permission() {
    let (t, card) = ready(
        with_cost(probe(&[], back("Artifact", &[])), 1, "{0}"),
        &[],
        vec![rock("{C}{C}{C}")],
    );
    let ways: Vec<_> = casts(&t, &card).into_iter().map(|w| (w.0, w.1)).collect();
    assert_eq!(ways, [(0, "NORMAL".to_owned())]);
}

// ---------------------------------------------------------------------------------------------
// CAST_FROM.

/// "Cast the creature card you own in `zone` without paying its mana cost", with this
/// `transformed` member.
fn cast_from(zone: &str, transformed: Option<bool>) -> Value {
    let mut i = json!({"op": "CAST_FROM", "objects": owned(you(), zone, "Creature"),
        "withoutPaying": true});
    if let Some(flag) = transformed {
        i["transformed"] = json!(flag);
    }
    i
}

/// REQ-DSL-010; CR 712.8, 712.8a: `transformed` is an optional boolean of CAST_FROM. It is kept as
/// written and omitted when absent, so older definitions keep their encoding.
#[test]
fn req_dsl_010_cast_from_transformed_wire_form() {
    for flag in [None, Some(false), Some(true)] {
        let wire = cast_from("EXILE", flag);
        let i: Instruction = serde_json::from_value(wire.clone()).expect("decodes");
        assert_eq!(serde_json::to_value(&i).unwrap(), wire, "{flag:?}");
    }
    for bad in [json!(null), json!(1), json!("true"), json!([true])] {
        let mut wire = cast_from("EXILE", None);
        wire["transformed"] = bad.clone();
        assert!(
            serde_json::from_value::<Instruction>(wire).is_err(),
            "{bad} is no boolean"
        );
    }
}

/// REQ-DSL-010, REQ-CAST-001, REQ-OBJ-002; CR 712.8, 712.8a, 712.10: a printed CAST_FROM casts the
/// back face with the flag and the front face without it, from every zone.
#[test]
fn req_dsl_010_cast_from_selects_the_face_by_its_flag() {
    for zone in ["HAND", "GRAVEYARD", "EXILE"] {
        for flag in [None, Some(false), Some(true)] {
            let shift = json!([{"op": "MOVE", "objects": owned(you(), "HAND", "Creature"),
                "toZone": zone}]);
            let (mut t, card) = ready(
                probe(&[], back("Artifact", &[])),
                &[("shift", shift), ("call", json!([cast_from(zone, flag)]))],
                vec![transform_watcher()],
            );
            if zone != "HAND" {
                fire(&mut t, "shift");
            }
            fire(&mut t, "call");
            if flag == Some(true) {
                assert_enters_back_face_up(&mut t, &card, "Artifact");
                continue;
            }
            assert_spell(&t, &card, YOU, &front());
            let life = t.life(1);
            settle(&mut t, true);
            let (at, o) = place(&t, &card);
            assert_eq!(at, "battlefield", "{zone} {flag:?}");
            assert_eq!(shows(&o), front(), "{zone} {flag:?}");
            assert_eq!(t.life(1), life + 500, "{zone} {flag:?}");
        }
    }
}

/// REQ-DSL-010, REQ-CAST-001; CR 305.9, 712.8a, 712.8c: with the flag, a card that is not a
/// nonmodal double-faced card, or has a land on its back, is not cast; the front face is no
/// fallback.
#[test]
fn req_dsl_010_cast_from_transformed_needs_a_castable_nonmodal_back_face() {
    let creature = || card(PROBE, "Creature", &[], "{3}", json!([]));
    let modal = double(creature(), back("Artifact", &[]), LayoutBehavior::DfcModal);
    let land = double(
        creature(),
        card(PROBE_BACK, "Land", &[], "{0}", json!([])),
        LayoutBehavior::DfcNonmodal,
    );
    for (what, def) in [("single", creature()), ("modal", modal), ("land", land)] {
        let (mut t, card) = ready(
            def,
            &[bin(), ("call", json!([cast_from("GRAVEYARD", Some(true))]))],
            vec![],
        );
        fire(&mut t, "bin");
        fire(&mut t, "call");
        assert_eq!(stack(&t), Vec::<Value>::new(), "{what}");
        assert_eq!(zone_of(&t, &card), "graveyards", "{what}");
    }
}

/// REQ-CORE-006, REQ-API-001; CR 712.6b: a saved match remembers which face is up on the stack and
/// on the battlefield: the restored match has identical bytes and views and ends the same.
#[test]
fn req_core_006_face_of_a_transformed_spell_survives_save_and_restore() {
    let (mut t, card) = ready(
        probe(&[disturb()], back("Creature", &[])),
        &[bin()],
        vec![rock("{C}")],
    );
    fire(&mut t, "bin");
    cast_alternatively(&mut t, &card);
    assert_spell(&t, &card, YOU, &behind("Creature"));
    for zone in ["stack", "battlefield"] {
        let saved = bytes(&t.engine, t.session);
        let view = t.view();
        let mut engine = RulesEngine::new();
        let session = engine.deserialize_state(&saved).expect("restore");
        assert_eq!(bytes(&engine, session), saved, "{zone}");
        assert_eq!(pending(&engine, session), Some(t.request()), "{zone}");
        t.engine = engine;
        t.session = session;
        assert_eq!(t.view()["zones"], view["zones"], "{zone}");
        let (at, o) = place(&t, &card);
        assert_eq!((at.as_str(), shows(&o)), (zone, behind("Creature")));
        settle(&mut t, true);
    }
}
