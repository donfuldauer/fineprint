// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Equip abilities with the luminary variant that an effect grants (REQ-DSL-014, REQ-CAST-001;
//! CR 113.2c, 301.5, 602.2a, 608.2b, 702.6a, 702.6d, 702.6e, 704.5n). Synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoiceTarget;
use fineprint_core::events::{GameEvent, Outcome};
use fineprint_core::permanent::AttachTarget;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// Equipment with these printed abilities.
const BARE: &str = "test.bare_gear";
const PLAIN: &str = "test.plain_gear";
const SPECIAL: &str = "test.special_gear";
const LUMINARY: &str = "test.luminary";
const BEAR: &str = "test.bear";
/// "Each luminary is a creature in addition to its other types, with power and toughness 5."
const AWAKENING: &str = "test.awakening";

/// "Equip {1}" and "Equip luminary {1}".
fn plain() -> Value {
    keyword("plain", "EQUIP", json!({"cost": [mana("{1}")]}))
}
fn special() -> Value {
    keyword(
        "special",
        "EQUIP",
        json!({"cost": [mana("{1}")], "luminary": true}),
    )
}
fn cards() -> Vec<CardDefinitionDSL> {
    let gear = |id: &str, abilities: Value| card(id, "Artifact", &["Equipment"], "{0}", abilities);
    let artifacts = || {
        both(&[
            has_type("Artifact"),
            json!({"pred": "HAS_SUBTYPE",
        "value": {"name": "Equipment"}}),
        ])
    };
    let on_gear = |modification: Value| {
        json!([change(
            "6",
            within("BATTLEFIELD", artifacts()),
            modification
        )])
    };
    let grant = |ability: Value| on_gear(json!({"op": "ADD_ABILITY", "ability": ability}));
    let mut luminary = card(LUMINARY, "Luminary", &[], "{0}", json!([]));
    luminary.faces[0].loyalty = Some(4);
    let awake = json!([
        {"type": "CHAR", "layer": "4", "affected": of_type("Luminary"),
            "modification": {"op": "ADD_TYPES", "cardTypes": ["Creature"]}},
        {"type": "CHAR", "layer": "7b", "affected": of_type("Luminary"),
            "modification": {"op": "SET_BASE_PT", "power": 5, "toughness": 5}}]);
    vec![
        gear(BARE, json!([])),
        gear(PLAIN, json!([plain()])),
        gear(SPECIAL, json!([special()])),
        luminary.seal().unwrap(),
        creature(BEAR, 2),
        card(
            AWAKENING,
            "Enchantment",
            &[],
            "{0}",
            json!([fixed("wake", awake)]),
        ),
        console(&[
            ("grant_plain", grant(plain())),
            ("grant_special", grant(special())),
            // A plain equip ability with the ability id of the special one.
            (
                "grant_namesake",
                grant(keyword("special", "EQUIP", json!({"cost": [mana("{1}")]}))),
            ),
            (
                "word_plain",
                on_gear(json!({"op": "ADD_KEYWORD", "keyword": "EQUIP",
                "params": {"cost": [mana("{1}")]}})),
            ),
            (
                "word_special",
                on_gear(json!({"op": "ADD_KEYWORD", "keyword": "EQUIP",
                "params": {"cost": [mana("{1}")], "luminary": true}})),
            ),
            ("strip", on_gear(json!({"op": "REMOVE_ALL_ABILITIES"}))),
            (
                "calm",
                json!([{"op": "DESTROY", "objects": of_type("Enchantment")}]),
            ),
        ]),
    ]
}

struct Bench {
    t: Table,
    gear: ObjectId,
    console: ObjectId,
    luminary: ObjectId,
    bear: ObjectId,
}

/// Player 1 with this Equipment, a luminary, a creature and mana; the console's `effects` have
/// resolved in this order.
fn bench(gear: &str, effects: &[&str]) -> Bench {
    let mut t = game(cards());
    // Cast, so that it enters with its loyalty.
    let luminary = in_hand(&mut t, LUMINARY);
    cast(&mut t, luminary, "NORMAL");
    complete(&mut t);
    let luminary = found(&t, "battlefield", LUMINARY);
    let bear = field(&mut t, BEAR);
    let console = field(&mut t, CONSOLE);
    let gear = field(&mut t, gear);
    for e in effects {
        activate(&mut t, console, e);
        complete(&mut t);
    }
    pool(&mut t, units(5, &[]));
    Bench {
        t,
        gear,
        console,
        luminary,
        bear,
    }
}

impl Bench {
    fn offers(&self, id: &str) -> bool {
        ability_offered(&self.t, self.gear, id)
    }
    /// Activates `id` up to its targets; gives the legal ones.
    fn aim(&mut self, id: &str) -> Vec<ChoiceTarget> {
        activate(&mut self.t, self.gear, id);
        for _ in 0..5 {
            if self.t.request().choice_type == fineprint_core::choice::ChoiceType::ChooseTargets {
                return legal_targets(&self.t).remove(0);
            }
            let q = self.t.request();
            submit(&mut self.t, reply(&q, true));
        }
        panic!("no targets: {:?}", self.t.request());
    }
    /// Activates `id` with this target, leaving it on the stack.
    fn equip(&mut self, id: &str, target: ObjectId) {
        let legal = self.aim(id);
        assert!(
            legal.contains(&ChoiceTarget::Object(target)),
            "{id}: {legal:?}"
        );
        choose_targets(&mut self.t, &[target]);
        finish(&mut self.t);
        assert_eq!(stack(&self.t), 1);
    }
    /// Resolves the stack; gives what happened to the Equipment: "attached to" an object, or
    /// "unattached".
    fn resolve(&mut self) -> Vec<String> {
        let mut out = vec![];
        for _ in 0..40 {
            if stack(&self.t) == 0 && has_priority(&self.t) {
                return out;
            }
            let q = self.t.request();
            let a = if has_priority(&self.t) {
                R::PassPriority
            } else {
                reply(&q, true)
            };
            for e in submit(&mut self.t, a).events {
                match e.instance.event() {
                    GameEvent::Attach {
                        attachment,
                        target: AttachTarget::Permanent(host),
                    } if *attachment == self.gear
                        && matches!(e.outcome, Outcome::Attached { .. }) =>
                    {
                        out.push(format!("attached to {}", host.get()));
                    }
                    GameEvent::Unattach { attachment }
                    | GameEvent::UnattachFrom { attachment, .. }
                        if *attachment == self.gear =>
                    {
                        out.push("unattached".into());
                    }
                    _ => {}
                }
            }
        }
        panic!("the stack does not empty");
    }
    fn host(&self) -> Value {
        let v = self.t.view();
        let id = format!("OBJ_{}", self.gear.get());
        let all = v["zones"]["battlefield"].as_array().unwrap();
        all.iter().find(|o| o["objectId"] == id).unwrap()["attachedTo"].clone()
    }
    /// What equipping the luminary has to show: the Equipment is attached, and the next
    /// state-based check unattaches it (CR 704.5n) because the luminary is no creature.
    fn assert_attached_for_a_moment(&mut self, what: &str) {
        let luminary = self.luminary.get();
        assert_eq!(
            self.resolve(),
            [format!("attached to {luminary}"), "unattached".into()],
            "{what}"
        );
        assert_eq!(self.host(), Value::Null, "{what}");
        assert_eq!(self.t.count("battlefield", LUMINARY), 1);
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 702.6e, 704.5n: control. The printed ability targets a luminary
/// only, attaches to it, and the state-based check unattaches afterwards.
#[test]
fn req_dsl_014_printed_luminary_equip() {
    let mut b = bench(SPECIAL, &[]);
    assert_eq!(b.aim("special"), [ChoiceTarget::Object(b.luminary)]);
    let mut b = bench(SPECIAL, &[]);
    let luminary = b.luminary;
    b.equip("special", luminary);
    b.assert_attached_for_a_moment("printed");
}

/// REQ-DSL-014, REQ-CAST-001, CR 702.6e, 704.5n: a granted one does exactly the same, on Equipment
/// without abilities and on one with a plain equip ability.
#[test]
fn req_dsl_014_granted_luminary_equip_targets_and_attaches() {
    for gear in [BARE, PLAIN] {
        let mut b = bench(gear, &["grant_special"]);
        assert!(b.offers("special"), "{gear}");
        let luminary = b.luminary;
        assert_eq!(b.aim("special"), [ChoiceTarget::Object(luminary)], "{gear}");
        let mut b = bench(gear, &["grant_special"]);
        b.equip("special", luminary);
        b.assert_attached_for_a_moment(gear);
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 113.2c, 702.6a, 702.6d: the instances are independent. The plain
/// equip ability of the same object, printed or granted, before or after, targets creatures only.
#[test]
fn req_dsl_014_plain_equip_on_the_same_object_has_no_exception() {
    for (gear, effects) in [
        (PLAIN, vec!["grant_special"]),
        (SPECIAL, vec!["grant_plain"]),
        (BARE, vec!["grant_plain", "grant_special"]),
        (BARE, vec!["grant_special", "grant_plain"]),
    ] {
        let what = format!("{gear} {effects:?}");
        let mut b = bench(gear, &effects);
        assert!(b.offers("plain") && b.offers("special"), "{what}");
        assert_eq!(b.aim("plain"), [ChoiceTarget::Object(b.bear)], "{what}");
        let mut b = bench(gear, &effects);
        let bear = b.bear;
        b.equip("plain", bear);
        assert_eq!(
            b.resolve(),
            [format!("attached to {}", bear.get())],
            "{what}"
        );
        assert_eq!(b.host(), format!("OBJ_{}", bear.get()), "it stays there");
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 113.2c, 702.6a: a printed luminary equip ability that has been
/// removed is gone, and gives nothing to a plain one granted after it.
#[test]
fn req_dsl_014_removed_luminary_equip_grants_nothing() {
    let b = bench(SPECIAL, &["strip"]);
    assert!(!b.offers("special") && !b.offers("plain"), "removed");
    let mut b = bench(SPECIAL, &["strip", "grant_plain"]);
    assert!(!b.offers("special"), "removed");
    assert_eq!(b.aim("plain"), [ChoiceTarget::Object(b.bear)]);
    // The other order removes both.
    let b = bench(SPECIAL, &["grant_plain", "strip"]);
    assert!(!b.offers("special") && !b.offers("plain"), "both removed");
}

/// REQ-DSL-014, REQ-CAST-001, CR 602.2a, 608.2b, 702.6e: the exception of a granted ability is
/// fixed when it is activated: losing the ability in response changes nothing.
#[test]
fn req_dsl_014_exception_is_fixed_at_activation() {
    for (gear, effects) in [(BARE, vec!["grant_special"]), (SPECIAL, vec![])] {
        let mut b = bench(gear, &effects);
        let (luminary, c) = (b.luminary, b.console);
        b.equip("special", luminary);
        respond_with(&mut b.t, c, "strip");
        assert!(!b.offers("special"));
        b.assert_attached_for_a_moment(gear);
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 602.2a, 608.2b, 702.6a: nor does a plain ability gain the
/// exception. Its target is a luminary that is a creature too and stops being one in response, so
/// the target is illegal, whatever luminary equip ability the Equipment has printed or gains.
#[test]
fn req_dsl_014_plain_equip_never_gains_the_exception() {
    for (gear, effects, response) in [
        (PLAIN, vec![], None),
        (PLAIN, vec![], Some("grant_special")),
        (SPECIAL, vec!["grant_plain"], None),
        (SPECIAL, vec!["strip", "grant_plain"], None),
    ] {
        let what = format!("{gear} {effects:?} {response:?}");
        let mut b = bench(gear, &effects);
        field(&mut b.t, AWAKENING);
        let (luminary, c) = (b.luminary, b.console);
        b.equip("plain", luminary);
        if let Some(r) = response {
            respond_with(&mut b.t, c, r);
        }
        respond_with(&mut b.t, c, "calm");
        assert_eq!(b.resolve(), [""; 0], "{what}");
        assert_eq!(b.host(), Value::Null, "{what}");
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 113.2c, 702.6a, 702.6e: the same when the plain ability that was
/// granted has the ability id of the printed luminary one that was removed.
#[test]
fn req_dsl_014_removed_luminary_equip_grants_nothing_to_its_namesake() {
    let effects = ["strip", "grant_namesake"];
    let mut b = bench(SPECIAL, &effects);
    assert_eq!(b.aim("special"), [ChoiceTarget::Object(b.bear)]);
    let mut b = bench(SPECIAL, &effects);
    field(&mut b.t, AWAKENING);
    let (luminary, c) = (b.luminary, b.console);
    b.equip("special", luminary);
    respond_with(&mut b.t, c, "calm");
    assert_eq!(b.resolve(), [""; 0], "the target is no creature");
    assert_eq!(b.host(), Value::Null);
}

/// REQ-DSL-014, REQ-CAST-001, CR 113.2c, 702.6d: the same two abilities granted as keywords, in
/// both orders: each can be activated and has its own targets.
#[test]
fn req_dsl_014_both_variants_granted_as_keywords() {
    for effects in [
        ["word_plain", "word_special"],
        ["word_special", "word_plain"],
    ] {
        let ids: Vec<String> = {
            let b = bench(BARE, &effects);
            let own = |a: R| match a {
                R::Activate { object, ability_id } if object == b.gear => Some(ability_id),
                _ => None,
            };
            actions(&b.t).into_iter().filter_map(own).collect()
        };
        assert_eq!(ids.len(), 2, "{effects:?}: {ids:?}");
        let mut specials = 0;
        for id in &ids {
            let mut b = bench(BARE, &effects);
            let (luminary, bear) = (b.luminary, b.bear);
            if b.aim(id) == [ChoiceTarget::Object(luminary)] {
                specials += 1;
                let mut b = bench(BARE, &effects);
                b.equip(id, luminary);
                b.assert_attached_for_a_moment(id);
            } else {
                let mut b = bench(BARE, &effects);
                assert_eq!(b.aim(id), [ChoiceTarget::Object(bear)], "{id}");
            }
        }
        assert_eq!(specials, 1, "{effects:?}");
    }
}

/// REQ-DSL-014, CR 301.5, 702.6e, 704.5n: a luminary that is a creature keeps the Equipment that a
/// granted luminary equip ability attached, until it stops being a creature.
#[test]
fn req_dsl_014_state_based_check_applies_afterwards() {
    for (gear, effects) in [(SPECIAL, vec![]), (BARE, vec!["grant_special"])] {
        let mut b = bench(gear, &effects);
        field(&mut b.t, AWAKENING);
        let (luminary, c) = (b.luminary, b.console);
        b.equip("special", luminary);
        assert_eq!(
            b.resolve(),
            [format!("attached to {}", luminary.get())],
            "{gear}"
        );
        assert_eq!(b.host(), format!("OBJ_{}", luminary.get()), "{gear}");
        activate(&mut b.t, c, "calm");
        complete(&mut b.t);
        assert_eq!(b.host(), Value::Null, "{gear}");
    }
}
