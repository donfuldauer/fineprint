// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Behavioural spec tests of the keyword macros the state-based actions read (DEATHTOUCH,
//! INDESTRUCTIBLE, PROTECTION's attachment and prevention parts, ENCHANT) through the real SBA
//! pass (REQ-DSL-014, REQ-SBA-001; CR 702.2b, 704.5h, 702.12b, 704.5g, 702.16c, 702.16d,
//! 702.16e, 702.16j, 704.5m, 704.5n, 303.4c, 301.5c, 702.5a, 702.5c, 702.5d, 615.1).
//! Black-box: written from the #70 FP-068 Independent Tester brief.
//!
//! The SBA environment is the SBA spec tests' `Sim`. Its host-supplied inputs are computed from
//! the macros' real expansions: the deathtouch-damaged set from the source's `deathtouch` fact,
//! the indestructible keyword from the `indestructible` fact, and the illegal attachment pairs
//! (`aura_can_enchant`, `equipment_can_attach`) by evaluating the generated `SBA_RULE` nodes
//! (DECISIONS #70 seam gap 6) on synthetic descriptors of the Sim's objects. Synthetic objects
//! only (R5).

#[path = "spec_keywords_support.rs"]
mod kw;

#[path = "spec_sba_support.rs"]
mod sba;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::events::ZoneChangeCause;
use fineprint_core::permanent::AttachTarget;
use fineprint_dsl::ability::RuleKind;
use kw::*;
use sba::{
    P1, P2, SbaRun, Sim, assert_still_on_battlefield, assert_to_owners_graveyard, aura_chars,
    creature_chars, equipment_chars, run_sba, with_keyword,
};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// DEATHTOUCH and INDESTRUCTIBLE
// ---------------------------------------------------------------------------------------------

/// Damage dealt by `source` (a world object) to `target` (a Sim creature): marks it, and the
/// host records deathtouch damage from the source's `deathtouch` fact (CR 702.2b).
fn deal(s: &mut Sim, w: &World, source: u64, target: ObjectId, n: i64) {
    s.damage(target, n);
    if w.facts(source).deathtouch {
        s.env.deathtouch.insert(target);
    }
}

fn died(r: &SbaRun, id: ObjectId) -> bool {
    r.after.zones.object(id).is_none()
}

/// REQ-DSL-014 (CR 702.2b, 704.5h): a creature with toughness greater than 0 dealt damage by a
/// deathtouch source is destroyed by the SBA pass even though the damage is less than its
/// toughness; the same damage from a plain source does nothing.
#[test]
fn deathtouch_damaged_creature_is_destroyed_by_sba() {
    // CR 702.2b, CR 704.5h
    let w = World::new(vec![
        Obj::creature(9001, P2, 1, 1).kw(&["DEATHTOUCH"]),
        Obj::creature(9002, P2, 1, 1),
    ]);
    let mut s = Sim::new();
    let touched = s.creature(P1, "test.vanilla_3_3", 3, 3);
    let plain = s.creature(P1, "test.vanilla_3_3", 3, 3);
    deal(&mut s, &w, 9001, touched, 1);
    deal(&mut s, &w, 9002, plain, 1);
    let r = run_sba(s);
    assert_to_owners_graveyard(&r, touched, ZoneChangeCause::StateBasedDestroy);
    assert_still_on_battlefield(&r, plain);
    assert!(r.outcome().findings.iter().any(|f| f.entry_id == "704.5h"));
}

/// A Sim creature whose characteristics carry the keyword instances of `kws` exactly when the
/// expansion's facts say so (the host's evaluated characteristics, CR 613.1f).
fn creature_with(s: &mut Sim, w: &World, desc: u64, p: i64, t: i64) -> ObjectId {
    let mut c = creature_chars("test.creature_2_2", p, t);
    if w.facts(desc).indestructible {
        c = with_keyword(c, "indestructible");
    }
    s.create(fineprint_core::zones::ZoneKind::Battlefield, P1, c)
}

/// REQ-DSL-014 (CR 702.12b, 704.5g, 704.5h): an indestructible creature is not destroyed by
/// lethal damage nor by deathtouch damage; a creature without it is.
#[test]
fn indestructible_survives_lethal_and_deathtouch_damage() {
    // CR 702.12b, CR 704.5g, CR 704.5h
    let w = World::new(vec![
        Obj::creature(9001, P2, 1, 1).kw(&["DEATHTOUCH"]),
        Obj::creature(9002, P2, 5, 5),
        Obj::creature(9010, P1, 2, 2).kw(&["INDESTRUCTIBLE"]),
        Obj::creature(9011, P1, 2, 2),
    ]);
    assert!(w.facts(9010).indestructible);
    let mut s = Sim::new();
    let lethal = creature_with(&mut s, &w, 9010, 2, 2);
    let touched = creature_with(&mut s, &w, 9010, 2, 2);
    let control = creature_with(&mut s, &w, 9011, 2, 2);
    let control_touched = creature_with(&mut s, &w, 9011, 2, 2);
    deal(&mut s, &w, 9002, lethal, 4);
    deal(&mut s, &w, 9001, touched, 1);
    deal(&mut s, &w, 9002, control, 2);
    deal(&mut s, &w, 9001, control_touched, 1);
    let r = run_sba(s);
    assert_still_on_battlefield(&r, lethal);
    assert_still_on_battlefield(&r, touched);
    assert!(died(&r, control), "704.5g without indestructible");
    assert!(died(&r, control_touched), "704.5h without indestructible");
}

// ---------------------------------------------------------------------------------------------
// Attachments: PROTECTION (702.16c, 702.16d, 702.16j) and ENCHANT (702.5a, 702.5c, 702.5d)
// ---------------------------------------------------------------------------------------------

/// The host's attachment legality from the generated SBA_RULE nodes: `attachment` attached to
/// `target` is illegal if (a) a PROTECTION node of the target bars it (no `"attachments"`
/// member: everything) or (b) one of the attachment's ENCHANT nodes does not admit the target
/// (CR 702.5c: all instances apply; 702.5d: player form vs object form).
fn illegal(w: &World, attachment: u64, target: AttachTarget) -> bool {
    let rules = w.set.entries(RuleKind::SbaRule);
    let rule_is = |e: &fineprint_core::layers::RuleEntry, name: &str| {
        e.modification.params.get("rule") == Some(&json!(name))
    };
    if let AttachTarget::Permanent(h) = target {
        let host = h.get();
        let barred = rules.iter().any(|e| {
            rule_is(e, "PROTECTION")
                && w.entry_selects(e, "host", host)
                && e.modification
                    .params
                    .get("attachments")
                    .is_none_or(|sel| w.select(sel, attachment, e.source.map(|s| s.get())))
        });
        if barred {
            return true;
        }
    }
    rules
        .iter()
        .filter(|e| rule_is(e, "ENCHANT") && w.entry_selects(e, "attachment", attachment))
        .any(|e| {
            let p = &e.modification.params;
            let you = w.obj(attachment).controller;
            match target {
                AttachTarget::Permanent(t) | AttachTarget::Card(t) => p
                    .get("object")
                    .is_none_or(|sel| !w.select(sel, t.get(), Some(attachment))),
                AttachTarget::Player(pl) => match p.get("player") {
                    None => true,
                    Some(Value::Bool(true)) => false,
                    Some(sel) => !w.player_selects(sel, you, pl),
                },
            }
        })
}

/// Fills the Sim environment's illegal pairs for every attachment in `pairs`.
fn feed(s: &mut Sim, w: &World, pairs: &[(ObjectId, AttachTarget)]) {
    for &(a, t) in pairs {
        if illegal(w, a.get(), t) {
            if w.obj(a.get()).types.contains("Aura") {
                s.env.illegal_aura_targets.insert((a, t));
            } else {
                s.env.illegal_equipment_targets.insert((a, t));
            }
        }
    }
}

fn aura_desc(id: ObjectId, controller: PlayerId, color: &str) -> Obj {
    Obj::thing(id.get(), controller, &["Enchantment", "Aura"]).color(color)
}

fn equipment_desc(id: ObjectId, controller: PlayerId, color: &str) -> Obj {
    Obj::thing(id.get(), controller, &["Artifact", "Equipment"]).color(color)
}

/// REQ-DSL-014 (CR 702.16c, 704.5m, 303.4c; 702.16d, 704.5n, 301.5c): a permanent with
/// protection from a quality can't be enchanted by an Aura or equipped by an Equipment with
/// that quality: such an Aura goes to its owner's graveyard and such an Equipment becomes
/// unattached and stays; attachments without the quality stay.
#[test]
fn protection_attachments_of_quality_fall_off() {
    // CR 702.16c, CR 702.16d, CR 704.5m, CR 704.5n
    let mut s = Sim::new();
    let host = s.creature(P1, "test.creature_2_2", 2, 2);
    let black_aura = s.permanent(P2, P2, aura_chars("test.aura_a"));
    let red_aura = s.permanent(P2, P2, aura_chars("test.aura_b"));
    let black_eq = s.permanent(P1, P1, equipment_chars("test.equipment_a"));
    let red_eq = s.permanent(P1, P1, equipment_chars("test.equipment_b"));
    for a in [black_aura, red_aura, black_eq, red_eq] {
        s.attach_to(a, host);
    }
    let w = World::new(vec![
        Obj::creature(host.get(), P1, 2, 2).kwp("PROTECTION", json!({"from": [q_black()]})),
        aura_desc(black_aura, P2, "black"),
        aura_desc(red_aura, P2, "red"),
        equipment_desc(black_eq, P1, "black"),
        equipment_desc(red_eq, P1, "red"),
    ]);
    let on_host = AttachTarget::Permanent(host);
    feed(
        &mut s,
        &w,
        &[
            (black_aura, on_host),
            (red_aura, on_host),
            (black_eq, on_host),
            (red_eq, on_host),
        ],
    );
    let r = run_sba(s);
    assert_to_owners_graveyard(&r, black_aura, ZoneChangeCause::StateBasedAction);
    assert_still_on_battlefield(&r, red_aura);
    assert_still_on_battlefield(&r, black_eq);
    assert_eq!(r.after.permanents.attached_to(black_eq), None, "unattached");
    assert_eq!(r.outcome().unattached, vec![black_eq]);
    assert_eq!(r.after.permanents.attached_to(red_eq), Some(on_host));
    assert_still_on_battlefield(&r, host);
}

/// REQ-DSL-014 (CR 702.16j): protection from everything can't be enchanted or equipped at all.
#[test]
fn protection_from_everything_sheds_every_attachment() {
    // CR 702.16j, CR 704.5m, CR 704.5n
    let mut s = Sim::new();
    let host = s.creature(P1, "test.creature_2_2", 2, 2);
    let aura = s.permanent(P1, P1, aura_chars("test.aura_a"));
    let eq = s.permanent(P1, P1, equipment_chars("test.equipment_a"));
    s.attach_to(aura, host);
    s.attach_to(eq, host);
    let w = World::new(vec![
        Obj::creature(host.get(), P1, 2, 2).kwp("PROTECTION", json!({"from": "EVERYTHING"})),
        aura_desc(aura, P1, "green"),
        equipment_desc(eq, P1, "green"),
    ]);
    let on_host = AttachTarget::Permanent(host);
    feed(&mut s, &w, &[(aura, on_host), (eq, on_host)]);
    let r = run_sba(s);
    assert_to_owners_graveyard(&r, aura, ZoneChangeCause::StateBasedAction);
    assert_eq!(r.after.permanents.attached_to(eq), None);
    assert_still_on_battlefield(&r, eq);
}

/// REQ-DSL-014 (CR 702.5a, 702.5c, 303.4c, 704.5m): an Aura with two enchant abilities can
/// enchant only objects matching both; on one matching only one it goes to the graveyard.
#[test]
fn enchant_multiple_instances_all_apply() {
    // CR 702.5c, CR 702.5a, CR 704.5m
    let mut s = Sim::new();
    let red = s.creature(P1, "test.creature_2_2", 2, 2);
    let green = s.creature(P1, "test.creature_2_2", 2, 2);
    let a_red = s.permanent(P1, P1, aura_chars("test.aura_a"));
    let a_green = s.permanent(P1, P1, aura_chars("test.aura_b"));
    s.attach_to(a_red, red);
    s.attach_to(a_green, green);
    let two = |id: ObjectId| {
        Obj::thing(id.get(), P1, &["Enchantment", "Aura"])
            .kwp("ENCHANT", json!({"object": {"pred": "IS_CREATURE"}}))
            .kwp("ENCHANT", json!({"object": q_red()}))
    };
    let w = World::new(vec![
        Obj::creature(red.get(), P1, 2, 2).color("red"),
        Obj::creature(green.get(), P1, 2, 2).color("green"),
        two(a_red),
        two(a_green),
    ]);
    assert_eq!(
        rules_of(w.exp(a_red.get()), RuleKind::SbaRule).len(),
        2,
        "both instances expand (Independent)"
    );
    feed(
        &mut s,
        &w,
        &[
            (a_red, AttachTarget::Permanent(red)),
            (a_green, AttachTarget::Permanent(green)),
        ],
    );
    let r = run_sba(s);
    assert_still_on_battlefield(&r, a_red);
    assert_to_owners_graveyard(&r, a_green, ZoneChangeCause::StateBasedAction);
}

/// REQ-DSL-014 (CR 702.5d, 303.4c, 704.5m): an Aura that can enchant a player can be attached
/// to a player and not to a permanent; an object-enchanting Aura can't be attached to a player.
#[test]
fn enchant_player_form() {
    // CR 702.5d, CR 704.5m
    let mut s = Sim::new();
    let c = s.creature(P2, "test.creature_2_2", 2, 2);
    let on_player = s.permanent(P1, P1, aura_chars("test.aura_a"));
    let on_creature = s.permanent(P1, P1, aura_chars("test.aura_b"));
    let object_aura = s.permanent(P1, P1, aura_chars("test.aura_c"));
    let opp_aura = s.permanent(P1, P1, aura_chars("test.aura_d"));
    s.attach(on_player, AttachTarget::Player(P2));
    s.attach_to(on_creature, c);
    s.attach(object_aura, AttachTarget::Player(P2));
    s.attach(opp_aura, AttachTarget::Player(P1));
    let player_aura = |id: ObjectId, p: Value| {
        Obj::thing(id.get(), P1, &["Enchantment", "Aura"])
            .kwp("ENCHANT", json!({"object": {"player": p}}))
    };
    let w = World::new(vec![
        Obj::creature(c.get(), P2, 2, 2),
        player_aura(on_player, json!(true)),
        player_aura(on_creature, json!(true)),
        Obj::thing(object_aura.get(), P1, &["Enchantment", "Aura"])
            .kwp("ENCHANT", json!({"object": {"pred": "IS_CREATURE"}})),
        // "Enchant opponent", attached to its own controller.
        player_aura(opp_aura, json!({"ref": "EACH_OPPONENT"})),
    ]);
    feed(
        &mut s,
        &w,
        &[
            (on_player, AttachTarget::Player(P2)),
            (on_creature, AttachTarget::Permanent(c)),
            (object_aura, AttachTarget::Player(P2)),
            (opp_aura, AttachTarget::Player(P1)),
        ],
    );
    let r = run_sba(s);
    assert_still_on_battlefield(&r, on_player);
    assert_to_owners_graveyard(&r, on_creature, ZoneChangeCause::StateBasedAction);
    assert_to_owners_graveyard(&r, object_aura, ZoneChangeCause::StateBasedAction);
    assert_to_owners_graveyard(&r, opp_aura, ZoneChangeCause::StateBasedAction);
    // The node carries the player form, not an object selector.
    let e = expand(&inst(
        "a1",
        "ENCHANT",
        Some(json!({"object": {"player": true}})),
    ));
    let r = rules_of(&e, RuleKind::SbaRule);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].params.get("player"), Some(&json!(true)));
    assert!(!r[0].params.contains_key("object"));
}

// ---------------------------------------------------------------------------------------------
// PROTECTION: damage prevention (702.16e)
// ---------------------------------------------------------------------------------------------

/// Whether damage from `source` to `recipient` is prevented by a generated REPLACEMENT ability
/// of `recipient`'s expansion (the host reading of the DSL replacement: event DAMAGE_DEALT,
/// `recipient` filter, `affected` sources, `PREVENT`).
fn prevented(w: &World, source: u64, recipient: u64, of: u64) -> bool {
    abilities_json(w.exp(of)).iter().any(|a| {
        a["kind"] == json!("REPLACEMENT")
            && a["match"]["event"] == json!("DAMAGE_DEALT")
            && a["replaceWith"] == json!([{"op": "PREVENT"}])
            && w.select(&a["match"]["filters"]["recipient"], recipient, Some(of))
            && w.select(&a["match"]["affected"], source, Some(of))
    })
}

/// REQ-DSL-014 (CR 702.16e, 615.1, 702.16j): damage that would be dealt by a source with the
/// quality to the protected permanent is prevented; other sources' damage and damage to other
/// permanents is not; protection from everything prevents all damage to it.
///
/// GAP: nothing compiles a DSL REPLACEMENT ability into the replacement bus yet (DECISIONS #70
/// seam gap 7), so the prevention can't be driven through the bus. The strongest check is the
/// generated replacement read as the bus will read it.
#[test]
fn protection_prevents_damage_from_quality() {
    // CR 702.16e, CR 615.1, CR 702.16j
    let w = World::new(vec![
        Obj::creature(1, P1, 2, 2).kwp("PROTECTION", json!({"from": [q_black()]})),
        Obj::creature(2, P1, 2, 2).kwp("PROTECTION", json!({"from": "EVERYTHING"})),
        Obj::creature(3, P1, 2, 2),
        Obj::creature(20, P2, 2, 2).color("black"),
        Obj::creature(21, P2, 2, 2).color("red"),
    ]);
    assert!(prevented(&w, 20, 1, 1), "black source");
    assert!(!prevented(&w, 21, 1, 1), "red source");
    assert!(!prevented(&w, 20, 3, 1), "another recipient");
    assert!(
        prevented(&w, 20, 2, 2) && prevented(&w, 21, 2, 2),
        "everything"
    );
    assert!(!prevented(&w, 20, 3, 3), "no protection");
    assert_eq!(w.exp(1).replacements().len(), 1);
}
