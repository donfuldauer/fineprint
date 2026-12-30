// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a definition alone says about its characteristic effects, read with the functions of play
//! (REQ-ING-007, REQ-ING-008, REQ-LAYER-003). Synthetic effects only.
use super::*;
use serde_json::{Value, json};

fn effects(v: Value) -> Vec<StaticEffect> {
    serde_json::from_value(v).expect("effects")
}

/// The effect of `modification` on its source in `layer`.
fn on_self(layer: &str, modification: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":{"ref":"SELF"},"modification":modification})
}

/// The effect of `modification` in `layer` on the objects of the effect in layer `of`.
fn same_as(of: &str, layer: &str, modification: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":{"sameAsLayer":of},"modification":modification})
}

fn ability(effects: &Value) -> AbilityAST {
    serde_json::from_value(json!({"kind":"STATIC","abilityId":"s","effects":effects}))
        .expect("ability")
}

fn fixed(effects: &Value) -> Result<(), String> {
    let AbilityAST::Static(a) = ability(effects) else {
        panic!("static")
    };
    check_static(&a)
}

fn types() -> Value {
    json!({"op":"ADD_TYPES","subtypes":["Elf"]})
}

fn colors() -> Value {
    json!({"op":"SET_COLORS","colors":["G"]})
}

fn grant() -> Value {
    json!({"op":"ADD_KEYWORD","keyword":"FLYING"})
}

fn pump() -> Value {
    json!({"op":"MODIFY_PT","power":1,"toughness":1})
}

/// REQ-ING-008, CR 613.4. A power or toughness that play has to work out is no reason. One that the
/// definition doesn't have is.
#[test]
fn req_ing_008_only_a_missing_power_or_toughness_is_a_reason() {
    for op in ["SET_BASE_PT", "MODIFY_PT"] {
        let layer = ["7c", "7b"][usize::from(op == "SET_BASE_PT")];
        for value in [
            json!(1),
            json!({"MEMORY":"later"}),
            json!({"COUNT":{"zones":["HAND"]}}),
        ] {
            let m = json!({"op":op,"power":value,"toughness":value});
            let list = json!([on_self(layer, m)]);
            assert_eq!(check_resolved(&effects(list.clone())), Ok(()), "{list}");
            assert_eq!(fixed(&list), Ok(()), "{list}");
        }
        for side in [0, 1] {
            let m = json!({"op":op,"power":1,"toughness":1});
            let mut list = effects(json!([on_self(layer, m)]));
            let StaticEffect::Char(c) = &mut list[0] else {
                panic!("characteristic")
            };
            let m = &mut c.modification;
            *[&mut m.power, &mut m.toughness][side] = None;
            let why = check_resolved(&list).expect_err("missing");
            assert!(why.contains(op), "{why}");
        }
    }
}

/// REQ-ING-008, REQ-LAYER-003, CR 613.6. A linked part follows the first layer of its group, which
/// is earlier than its own. The order of the list doesn't matter.
#[test]
fn req_layer_003_links_are_judged_on_the_group() {
    let linked = |of: &str| same_as(of, "6", grant());
    for list in [
        json!([on_self("4", types()), linked("4")]),
        json!([linked("4"), on_self("4", types())]),
        json!([on_self("5", colors()), on_self("4", types()), linked("4")]),
    ] {
        assert_eq!(check_resolved(&effects(list.clone())), Ok(()), "{list}");
        assert_eq!(fixed(&list), Ok(()), "{list}");
    }
    for list in [
        // Not the first layer.
        json!([on_self("4", types()), on_self("5", colors()), linked("5")]),
        // Not an earlier one.
        json!([on_self("7c", pump()), linked("7c")]),
        json!([on_self("6", grant()), linked("6")]),
    ] {
        for why in [check_resolved(&effects(list.clone())), fixed(&list)] {
            let why = why.expect_err("link");
            for part in ["sameAsLayer", "ADD_KEYWORD", " layer "] {
                assert!(why.contains(part), "{why}");
            }
        }
    }
    // No such effect. In a static ability the DSL refuses that itself.
    assert!(check_resolved(&effects(json!([linked("4")]))).is_err());
}

/// REQ-LAYER-003, CR 613.1f, 613.6. An effect that takes the abilities of cards in graveyards away is
/// a part in layer 6 of the group of a static ability, exactly when play installs it.
#[test]
fn req_layer_003_graveyard_effects_join_the_group_of_a_static_ability() {
    let rule = json!({"type":"RULE","kind":"ZONE_RULE","zone":"GRAVEYARD",
        "action":"LOSE_ABILITIES"});
    let set = json!({"op":"SET_BASE_PT","power":3,"toughness":3});
    let late = json!([rule, on_self("7b", set), same_as("7b", "7c", pump())]);
    assert!(fixed(&late).expect_err("link").contains("sameAsLayer"));
    // Before layer 6 the part changes nothing.
    let early = json!([rule, on_self("4", types()), same_as("4", "7c", pump())]);
    assert_eq!(fixed(&early), Ok(()));
    // A rule of a resolved effect belongs to no layer.
    assert_eq!(check_resolved(&effects(late.clone())), Ok(()));
    let AbilityAST::Static(mut a) = ability(&late) else {
        panic!("static")
    };
    for (zones, joins) in [
        (vec![Zone::Battlefield], true),
        (vec![Zone::Command], true),
        (vec![Zone::Hand], false),
    ] {
        a.base.functions_in = Some(zones);
        assert_eq!(check_static(&a).is_err(), joins, "{:?}", a.base);
    }
    a.base.functions_in = None;
    a.base.condition = Some(PredicateAST::IsLand);
    assert_eq!(check_static(&a), Ok(()));
}

/// REQ-LAYER-001, CR 612.1, 613.1c. A static ability that changes text is installed before the others,
/// so it can hold nothing else. A resolved effect can.
#[test]
fn req_layer_001_a_static_ability_that_changes_text_holds_nothing_else() {
    let words = json!({"op":"REPLACE_TEXT_WORD","category":"COLOR_WORD","from":"red","to":"blue"});
    let text = on_self("3", words);
    assert_eq!(fixed(&json!([text])), Ok(()));
    let mixed = json!([text, on_self("6", grant())]);
    assert!(fixed(&mixed).expect_err("mixed").contains("text"));
    assert_eq!(check_resolved(&effects(mixed)), Ok(()));
}

/// REQ-DSL-014, REQ-ING-008. The grants of an ADD_ABILITIES are judged like single ones.
#[test]
fn req_dsl_014_split_grants_are_single_grants() {
    let flying = json!({"kind":"KEYWORD","abilityId":"k","keyword":"FLYING"});
    let list = |m: Value| effects(json!([on_self("6", m)]));
    let one = list(json!({"op":"ADD_ABILITY","ability":flying}));
    let two = list(json!({"op":"ADD_ABILITIES","abilities":[flying, flying]}));
    let (StaticEffect::Char(one), StaticEffect::Char(two)) = (&one[0], &two[0]) else {
        panic!("characteristic")
    };
    assert_eq!(split_grants(one), Ok(None));
    assert_eq!(split_grants(two), Ok(Some(vec![one.clone(), one.clone()])));
    for m in [
        json!({"op":"ADD_ABILITIES"}),
        json!({"op":"ADD_ABILITIES","abilities":[]}),
        json!({"op":"ADD_ABILITIES","abilities":7}),
        json!({"op":"ADD_ABILITIES","abilities":[flying],"more":1}),
        json!({"op":"ADD_ABILITIES","abilities":[flying, 7]}),
    ] {
        let why = check_resolved(&list(m)).expect_err("refused");
        assert!(why.contains("ADD_ABILITIES"), "{why}");
    }
}

/// REQ-LAYER-003, CR 604.3, 113.6a. An ability of which a card outside the battlefield applies every
/// effect to itself.
#[test]
fn req_layer_003_abilities_that_define_only_their_own_card() {
    let defining = |mut effect: Value| {
        effect["isCDA"] = json!(true);
        effect
    };
    let first = defining(on_self("5", colors()));
    let text = TextTokenStream::default();
    let only = |list: Value| defines_only_itself(&ability(&list), &text);
    assert!(only(json!([first])));
    assert!(only(json!([first, defining(same_as("5", "4", types()))])));
    assert!(!only(json!([first, on_self("4", types())])));
    assert!(!only(json!([first, defining(on_self("6", grant()))])));
}

/// REQ-LAYER-003. In a strict rebuild an effect that belongs to no layer is an error, also next to
/// one that does. Otherwise it joins no group and the rest stays.
#[test]
fn req_layer_003_a_strict_group_refuses_an_effect_of_no_layer() {
    let rule = json!({"type":"RULE","kind":"ZONE_RULE","zone":"GRAVEYARD",
        "action":"LOSE_ABILITIES"});
    let list = effects(json!([on_self("4", types()), rule]));
    let parts = |strict| {
        let how = Reading {
            zone_effect: false,
            text_pass: Some(false),
            strict,
        };
        group_parts(&Definition, &list, how).map(|parts| parts.len())
    };
    assert_eq!(parts(false), Ok(1));
    assert!(parts(true).expect_err("strict").contains("non-CHAR"));
}

/// Registration's answers, but the selector reads the words of this text, as play does.
struct Worded(TextTokenStream);

impl Known for Worded {
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String> {
        Definition.number(value)
    }
    fn unbracketed(&self) -> Result<TextTokenStream, String> {
        Definition.unbracketed()
    }
    fn selector(&self, sel: &ObjectSelectorAST, zone: Zone) -> Result<ObjectSelectorAST, String> {
        selector(sel, zone, &self.0)
    }
}

/// REQ-LAYER-001, CR 613.1c. A static ability that changes text is installed before any text is
/// changed, so its selector can't depend on the text. A fixed word is fine, and so is a text word
/// in another layer.
#[test]
fn req_layer_001_a_text_changing_static_ability_selects_without_text_words() {
    use fineprint_dsl::text::{RewritableCategory, TextToken};
    let known = Worded(
        TextTokenStream::new(vec![TextToken::Word {
            id: "w".into(),
            category: RewritableCategory::ColorWord,
            value: "red".into(),
        }])
        .expect("text"),
    );
    let words = json!({"op":"REPLACE_TEXT_WORD","category":"COLOR_WORD","from":"red","to":"blue"});
    let refused = |layer: &str, m: &Value, color: Value, text_pass| {
        let affected = json!({"pred":"HAS_COLOR","value":color});
        let list = effects(json!([
            {"type":"CHAR","layer":layer,"affected":affected,"modification":m}
        ]));
        let how = Reading {
            zone_effect: false,
            text_pass: Some(text_pass),
            strict: false,
        };
        group_parts(&known, &list, how).err()
    };
    let why = refused("3", &words, json!({"textToken":"w"}), true).expect("refused");
    assert!(why.contains("text-dependent"), "{why}");
    assert_eq!(refused("3", &words, json!({"name":"red"}), true), None);
    assert_eq!(
        refused("6", &grant(), json!({"textToken":"w"}), false),
        None
    );
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003 (CR 613.1f). A granted static ability can itself grant
/// one. Play installs one generation after the other, so no depth is a reason.
#[test]
fn req_layer_003_nested_static_grants_are_no_reason() {
    let mut nodes = json!([on_self("7c", pump())]);
    for depth in 0..20 {
        assert_eq!(fixed(&nodes), Ok(()), "{depth}");
        let inner = json!({"kind":"STATIC","abilityId":format!("s{depth}"),"effects":nodes});
        nodes = json!([on_self("6", json!({"op":"ADD_ABILITY","ability":inner}))]);
    }
}

/// REQ-ING-008, REQ-LAYER-001 (CR 613.1). A granted ability exists from layer 6 on, so only an
/// effect in an earlier layer comes too late, wherever it stands in the group.
#[test]
fn req_ing_008_only_an_earlier_layer_is_too_late_for_a_grant() {
    let late = |effects: Value| {
        let AbilityAST::Static(a) = ability(&effects) else {
            panic!("static")
        };
        grant_too_late(&a)
    };
    for part in [
        on_self("6", grant()),
        on_self("7b", json!({"op":"SET_BASE_PT","power":1,"toughness":1})),
        on_self("7c", pump()),
    ] {
        assert_eq!(late(json!([part])), None, "{part}");
    }
    let words = json!({"op":"REPLACE_TEXT_WORD","category":"COLOR_WORD","from":"red","to":"blue"});
    for (layer, m) in [("3", words), ("4", types()), ("5", colors())] {
        let op = m["op"].as_str().expect("op").to_owned();
        for list in [
            json!([on_self(layer, m.clone())]),
            json!([on_self("7c", pump()), on_self(layer, m)]),
        ] {
            let why = late(list).expect("too late");
            assert!(
                why.contains(&op) && why.contains(&format!("layer {layer}")),
                "{why}"
            );
        }
    }
}
