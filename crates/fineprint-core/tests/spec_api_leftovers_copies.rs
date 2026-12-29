// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Objects that become something else: a permanent that becomes a copy for a while or for good
//! (REQ-DSL-015, REQ-LAYER-001; CR 611.3a, 707.2), and a spell that returns from exile with its back
//! face up (REQ-DSL-010; CR 400.7, 712.8a). Public match API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_core::choice::ChoicePayload;
use fineprint_core::zones::ZoneId;
use support::*;

const CARD: &str = "test.subject";
const DONOR: &str = "test.donor";
const OTHER: &str = "test.other";

/// "Pay 1 life: This land becomes a copy of target creature or creature card in `zone`."
fn mirror(zone: &str, duration: &str) -> CardDefinitionDSL {
    let mut copy = activated(
        "copy",
        json!([{"cost": "PAY_LIFE", "amount": lit(1)}]),
        json!([{"op": "NATIVE_EFFECT", "id": "native.permanent.become_copy", "version": 1,
            "params": {"objects": itself(), "of": {"ref": "TARGET", "slot": 0},
                "duration": {"kind": duration}}}]),
    );
    copy["targets"] = json!([target(0, json!({"zones": [zone], "pred": "IS_CREATURE"}))]);
    card(CARD, "Land", &[], "", json!([copy]))
}
/// A 3/9 with "Other creatures you control get +1/+1."
fn donor() -> CardDefinitionDSL {
    let own = json!({"pred": "CONTROLLED_BY", "player": you()});
    let rest = json!({"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}});
    let others = within(
        "BATTLEFIELD",
        both(&[json!({"pred": "IS_CREATURE"}), rest, own]),
    );
    let grow = part(
        "7c",
        others,
        json!({"op": "MODIFY_PT", "power": 1, "toughness": 1}),
    );
    with_power(
        card(
            DONOR,
            "Creature",
            &[],
            "{0}",
            json!([fixed("grow", json!([grow]))]),
        ),
        3,
    )
}
/// The name, the card types and the power of the permanent that the card `id` is.
fn shown(t: &Table, id: &str) -> (Value, Value, Value) {
    let c = t.objects("battlefield", id)[0]["evaluatedCharacteristics"].clone();
    (
        c["name"].clone(),
        c["cardTypes"].clone(),
        c["power"].clone(),
    )
}
fn aim(t: &mut Table, object: fineprint_base::ids::ObjectId) {
    if matches!(t.request().payload, ChoicePayload::ChooseTargets { .. }) {
        choose_targets(t, &[object]);
    }
}

/// REQ-DSL-015, REQ-LAYER-001, CR 611.3a, 707.2: the land has the values and the static ability of
/// the card that it copies, wherever that is, and with the end of the turn it is itself again.
#[test]
fn req_dsl_015_a_permanent_becomes_a_copy_until_end_of_turn() {
    for (zone, place) in [
        ("GRAVEYARD", ZoneId::Graveyard(P1)),
        ("BATTLEFIELD", ZoneId::Battlefield),
    ] {
        let subject = mirror(zone, "UNTIL_END_OF_TURN");
        accepted(&subject);
        let mut t = game(vec![subject, donor(), creature(OTHER, 2)]);
        let id = field(&mut t, CARD);
        // The donor of player 2 helps only creatures of player 2.
        let owner = if zone == "GRAVEYARD" { P1 } else { P2 };
        let original = put(&mut t, DONOR, place, owner);
        field(&mut t, OTHER);
        let before = shown(&t, CARD);
        assert_eq!(before.1, json!(["Land"]), "{zone}");
        assert_eq!(shown(&t, OTHER).2, json!(2), "{zone}");
        activate(&mut t, id, "copy");
        aim(&mut t, original);
        complete(&mut t);
        let copy = (json!(DONOR), json!(["Creature"]), json!(3));
        assert_eq!(shown(&t, CARD), copy, "{zone}");
        assert_eq!(
            shown(&t, OTHER).2,
            json!(3),
            "{zone}: its static ability works"
        );
        assert!(
            !ability_offered(&t, id, "copy"),
            "{zone}: its own ability is gone"
        );
        until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
        assert_eq!(shown(&t, CARD), before, "{zone}");
        assert_eq!(shown(&t, OTHER).2, json!(2), "{zone}: the bonus ended too");
    }
}

/// REQ-DSL-015, CR 707.2b: without a duration the copy stays, also after the original has left.
#[test]
fn req_dsl_015_a_copy_without_a_duration_stays() {
    let bury = json!([{"op": "MOVE", "toZone": "GRAVEYARD",
        "objects": {"zones": ["BATTLEFIELD"], "pred": "CONTROLLED_BY",
            "player": {"ref": "EACH_OPPONENT"}}}]);
    let mut t = game(vec![
        mirror("BATTLEFIELD", "PERMANENT"),
        donor(),
        console(&[("bury", bury)]),
    ]);
    let id = field(&mut t, CARD);
    let desk = field(&mut t, CONSOLE);
    let original = put(&mut t, DONOR, ZoneId::Battlefield, P2);
    activate(&mut t, id, "copy");
    aim(&mut t, original);
    complete(&mut t);
    activate(&mut t, desk, "bury");
    complete(&mut t);
    assert_eq!(t.count("battlefield", DONOR), 0);
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    assert_eq!(
        shown(&t, CARD),
        (json!(DONOR), json!(["Creature"]), json!(3))
    );
}

/// REQ-DSL-015, REQ-ING-008: parameters that the effect can't read are refused at registration.
#[test]
fn req_ing_008_a_copy_effect_needs_its_parameters() {
    for (key, value) in [("of", json!("target")), ("duration", json!("EVER"))] {
        let good = mirror("BATTLEFIELD", "PERMANENT");
        let mut ability = serde_json::to_value(&good.faces[0].abilities).unwrap();
        ability[0]["effect"][0]["params"][key] = value;
        let bad = card(CARD, "Land", &[], "", ability);
        let (status, faults) = judged(&bad);
        assert_eq!(status, SupportStatus::Unsupported, "{key}: {faults:?}");
    }
}

/// REQ-DSL-010, REQ-CAST-001, CR 400.7, 712.8a: cast from the hand the spell goes to the graveyard;
/// cast from the graveyard it comes back as the permanent on its other face, with the counter.
#[test]
fn req_dsl_010_a_spell_returns_transformed_if_cast_from_a_graveyard() {
    let key = "action.reentry.exiled.spell";
    let kept = json!({"ref": "REMEMBERED", "key": key});
    let spell = json!({"kind": "SPELL", "abilityId": "spell", "effect": [gain(2),
        {"op": "IF",
            "cond": {"pred": "COMPARE", "cmp": "EQ", "lhs": {"MEMORY": "source.castFromGraveyard"},
                "rhs": lit(1)},
            "then": [
                {"op": "REMEMBER", "key": key, "into": "MEMORY", "objects": itself()},
                {"op": "MOVE", "objects": kept, "toZone": "EXILE"},
                {"op": "MOVE", "objects": kept, "toZone": "BATTLEFIELD", "transformed": true,
                    "entryCounters": {"finality": lit(1)}}]}]});
    let again = keyword("again", "FLASHBACK", json!({"cost": [mana("{0}")]}));
    let mut subject = card(CARD, "Sorcery", &[], "{0}", json!([spell, again]));
    let mut back = creature("test.back", 4).faces.remove(0);
    subject.layout = LayoutBehavior::DfcNonmodal;
    back.face_kind = FaceKind::Back;
    back.mana_cost = None;
    subject.faces.push(back);
    let subject = subject.seal().unwrap();
    accepted(&subject);
    let mut t = game(vec![subject]);
    let id = in_hand(&mut t, CARD);
    let life = t.life(1);
    cast(&mut t, id, "NORMAL");
    complete(&mut t);
    assert_eq!(t.life(1), life + 2);
    assert_eq!(t.count("graveyards", CARD), 1);
    let id = found(&t, "graveyards", CARD);
    cast(&mut t, id, "FLASHBACK");
    complete(&mut t);
    assert_eq!(t.life(1), life + 4);
    let there = t.objects("battlefield", CARD);
    assert_eq!(there.len(), 1, "{}", t.view()["zones"]);
    assert_eq!(there[0]["evaluatedCharacteristics"]["power"], json!(4));
    assert_eq!(there[0]["counters"]["finality"], json!(1));
    assert_eq!(t.count("exile", CARD), 0);
}
