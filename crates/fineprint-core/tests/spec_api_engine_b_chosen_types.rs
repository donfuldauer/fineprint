// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A card type or a type of a closed list chosen as a permanent enters, after a look at an
//! opponent's hand, and the abilities that read it (REQ-DSL-011, REQ-DSL-003, REQ-CORE-004;
//! CR 607.2d, 608.2d, 614.12a). Public API; synthetic cards.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

const LAW: &str = "test.law";
const SECRET: &str = "test.secret";

fn choice(kind: &str, words: &[&str]) -> Value {
    json!({"chooser": you(), "kind": kind, "candidates": {"ENUM": words}})
}
/// "As this enters, choose one of `words`", with `first` before it.
fn choosing(kind: &str, words: &[&str], first: &[Value]) -> Value {
    let mut ops = first.to_vec();
    ops.push(json!({"op": "CHOOSE", "choice": choice(kind, words), "store": "chosenType"}));
    json!({"kind": "REPLACEMENT", "abilityId": "choose",
        "match": {"event": "ENTERS", "affected": itself()}, "replaceWith": ops})
}
fn word(text: &str) -> R {
    R::SubmitChoiceValue {
        value: ChoiceValue::Text(text.into()),
    }
}
/// Casts the law from the hand and answers the question about the word; gives that question.
fn enter(t: &mut Table, answer: &str) -> PendingChoiceRequest {
    let it = in_hand(t, LAW);
    cast(t, it, "NORMAL");
    for _ in 0..60 {
        let q = t.request();
        if let ChoicePayload::ChooseOptionOrValue { .. } = &q.payload {
            submit(t, word(answer));
            finish(t);
            settle(t);
            return q;
        }
        let a = if has_priority(t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(t, a);
    }
    panic!("no word was asked");
}
fn law(abilities: Value) -> CardDefinitionDSL {
    card(LAW, "Enchantment", &[], "{0}", abilities)
}

/// REQ-DSL-011, REQ-DSL-014, CR 607.2d, 614.12a: a rule for spells of the chosen type reads a card
/// type, and the choice offers only the listed ones.
#[test]
fn req_dsl_011_spells_of_the_chosen_card_type_cost_more() {
    let more = json!({"type": "RULE", "kind": "COST_INCREASE", "genericAmount": lit(2),
        "objects": {"zones": ["STACK"]}, "ofChoice": "chosenType",
        "players": {"players": "ALL_PLAYERS"}});
    let law = law(json!([
        choosing("CARD_TYPE", &["Artifact", "Sorcery"], &[]),
        fixed("more", json!([more]))
    ]));
    accepted(&law);
    let mut t = game(vec![
        law,
        ritual(SPELL, json!([gain(1)])),
        card(DEVICE, "Artifact", &[], "{0}", json!([])),
    ]);
    let q = enter(&mut t, "Sorcery");
    let ChoicePayload::ChooseOptionOrValue {
        option_type,
        allowed,
    } = q.payload
    else {
        unreachable!()
    };
    assert_eq!(option_type, "CARD_TYPE");
    let listed = AllowedValues::Texts(vec!["Artifact".into(), "Sorcery".into()]);
    assert_eq!(allowed, listed);
    let spell = in_hand(&mut t, SPELL);
    let device = in_hand(&mut t, DEVICE);
    assert!(offered(&t, device), "an artifact costs no more");
    pool(&mut t, units(1, &[]));
    assert!(!offered(&t, spell), "{{0}} and {{2}} more");
    pool(&mut t, units(2, &[]));
    assert!(offered(&t, spell));
}

/// REQ-DSL-003, CR 607.2d: a target and a number read the word that their source keeps.
#[test]
fn req_dsl_003_abilities_read_the_word_of_their_source() {
    let of_type = |kind: &str| json!({"pred": kind, "value": {"textToken": "chosenType"}, "zones": ["BATTLEFIELD"]});
    let mut kill = activated(
        "kill",
        json!([{"cost": "PAY_MANA", "mana": "{0}"}]),
        json!([destroy_target()]),
    );
    kill["targets"] = json!([target(0, of_type("HAS_SUBTYPE"))]);
    let count = activated(
        "count",
        json!([{"cost": "PAY_MANA", "mana": "{0}"}]),
        json!([gains(json!({"COUNT": of_type("HAS_SUBTYPE")}))]),
    );
    let law = law(json!([
        choosing("CREATURE_TYPE", &["Elf", "Goblin"], &[]),
        kill,
        count
    ]));
    accepted(&law);
    let kin = |id: &str, kind: &str| card(id, "Creature", &[kind], "{0}", json!([]));
    let mut t = game(vec![
        law,
        kin("test.elf", "Elf"),
        kin("test.goblin", "Goblin"),
    ]);
    enter(&mut t, "Goblin");
    let source = found(&t, "battlefield", LAW);
    field(&mut t, "test.elf");
    assert!(!ability_offered(&t, source, "kill"), "no legal target");
    let goblin = field(&mut t, "test.goblin");
    field(&mut t, "test.goblin");
    activate(&mut t, source, "count");
    complete(&mut t);
    assert_eq!(t.life(1), 22);
    activate(&mut t, source, "kill");
    assert_eq!(legal_targets(&t)[0].len(), 2);
    choose_targets(&mut t, &[goblin]);
    complete(&mut t);
    assert_eq!(t.count("graveyards", "test.goblin"), 1);
}

/// REQ-CORE-004, REQ-DSL-011, CR 614.12a: before the choice its controller sees the hand of the
/// opponent, and nobody else learns a card of it.
#[test]
fn req_core_004_the_look_at_a_hand_comes_before_the_choice() {
    let look = json!({"op": "MODIFY_EVENT", "set": {"lookAtHand": "AN_OPPONENT"}});
    let law = law(json!([choosing(
        "CARD_TYPE",
        &["Artifact", "Sorcery"],
        &[look]
    )]));
    accepted(&law);
    let mut t = game(vec![law, card(SECRET, "Artifact", &[], "{9}", json!([]))]);
    put(&mut t, SECRET, ZoneId::Hand(P2), P2);
    let sees = |t: &Table, p: Viewer| seen_by(t, p).to_string().contains(SECRET);
    assert!(!sees(&t, Viewer::Player(P1)));
    let it = in_hand(&mut t, LAW);
    cast(&mut t, it, "NORMAL");
    while !matches!(
        t.request().payload,
        ChoicePayload::ChooseOptionOrValue { .. }
    ) {
        let q = t.request();
        let a = if has_priority(&t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(&mut t, a);
    }
    assert!(sees(&t, Viewer::Player(P1)), "before the choice");
    assert!(!sees(&t, Viewer::Spectator));
    submit(&mut t, word("Artifact"));
    finish(&mut t);
    assert!(sees(&t, Viewer::Player(P1)));
}

/// REQ-DSL-010, CR 608.2d: a resolving spell chooses from a closed list of card types.
#[test]
fn req_dsl_010_a_spell_chooses_a_card_type_as_it_resolves() {
    let gone = json!({"op": "DESTROY", "objects": {"zones": ["BATTLEFIELD"],
        "pred": "HAS_CARD_TYPE", "value": {"chosen": "$chosenType"}}});
    let effect = json!([{"op": "CHOOSE_FROM", "bind": "$chosenType", "body": [gone],
        "choice": choice("CARD_TYPE", &["Artifact", "Enchantment"])}]);
    let mut t = game(vec![
        ritual(SPELL, effect),
        card(DEVICE, "Artifact", &[], "{0}", json!([])),
        law(json!([])),
    ]);
    field(&mut t, DEVICE);
    field(&mut t, LAW);
    let it = in_hand(&mut t, SPELL);
    cast(&mut t, it, "NORMAL");
    while !matches!(
        t.request().payload,
        ChoicePayload::ChooseOptionOrValue { .. }
    ) {
        let q = t.request();
        let a = if has_priority(&t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(&mut t, a);
    }
    submit(&mut t, word("Enchantment"));
    complete(&mut t);
    assert_eq!(t.count("battlefield", LAW), 0);
    assert_eq!(t.count("battlefield", DEVICE), 1);
}
