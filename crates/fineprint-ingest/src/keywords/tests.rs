// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use crate::tokenize::{TokenizeInput, TokenizerConfig, tokenize_face};
use fineprint_core::keywords::{
    ACTION_IDS, KeywordRegistry, ParamKind, ParamSpec, action_macro, expand_action,
};
use serde_json::json;

fn binder() -> Binder<'static> {
    Binder::new(RulesVocabulary::bundled().unwrap())
}

fn face(text: &str) -> TokenizedFace {
    tokenize_face(
        &TokenizeInput {
            card_key: "test.keyword",
            face_name: "Synthetic Specimen",
            subtypes: &[],
            text,
        },
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
}

// Use the registry to enumerate the test population, not to parse the samples.
fn sample(id: &str, name: &str, params: &[ParamSpec]) -> String {
    let suffix = match id {
        "CHAMPION" | "BEHOLD" => "a creature",
        "AFFINITY" => "for artifacts",
        "AWAKEN" | "REINFORCE" | "SUSPEND" | "IMPENDING" => "2—{1}{R}",
        "BOAST" | "EXHAUST" => "—{R}: Draw a card.",
        "COMPANION" => "—Synthetic restriction",
        "CRAFT" => "with artifact {2}",
        "ENCHANT" => "creature",
        "FLASHBACK" => "{2}{U}",
        "FORECAST" | "INFINITY" | "MAX_SPEED" | "SOLVED" => "—{T}: Draw a card.",
        "GIFT" => "a Food",
        "LANDWALK" => return "Islandwalk".to_owned(),
        "OFFERING" => return "Artifact offering".to_owned(),
        "PROTECTION" => "from red",
        "PROTOTYPE" => "{2} — 3/4",
        "BUSHIDO" => "2",
        "SPLICE" => "onto instant {3}",
        "AIRBEND" | "ASSIMILATE" | "DETAIN" | "HEAL" | "SUSPECT" => "target creature",
        "DOUBLE" | "TRIPLE" => "the power of target creature",
        "EARTHBEND" => "target land 2",
        "FACE_A_VILLAINOUS_CHOICE" => "—Draw a card or draw 2 cards.",
        _ => match params.iter().find(|p| p.required).map(|p| p.kind) {
            Some(ParamKind::Cost | ParamKind::CostList) => "{2}{U}",
            Some(ParamKind::Count) => "2",
            None => "",
            _ => panic!("add a synthetic parse example for {id}"),
        },
    };
    format!("{name} {suffix}")
}

/// REQ-ING-005: every registered ability parses from a tokenized line and actually expands.
#[test]
fn every_ability_expands() {
    let b = binder();
    let registry = KeywordRegistry::with_all();
    for id in registry.ids() {
        let m = registry.get(id).unwrap();
        let name = if id == "INFINITY" { "∞" } else { m.name };
        let text = sample(id, name, m.params);
        let report = b.card(&[face(&text)], &[m.name.to_owned()]);
        let [
            Fragment {
                binding: Binding::Ability(k),
                ..
            },
        ] = report.fragments.as_slice()
        else {
            panic!("{text}: {report:?}")
        };
        assert!(
            report.warnings.is_empty() && report.unsupported.is_empty(),
            "{text}: {report:?}"
        );
        assert_eq!(k.keyword, id);
        registry.expand(k).unwrap_or_else(|e| panic!("{text}: {e}"));
    }
}

/// REQ-ING-005: expand every action macro, distinguish direct instruction actions.
#[test]
fn every_action_binds() {
    let b = binder();
    for &id in ACTION_IDS {
        if let Some(m) = action_macro(id) {
            let text = sample(id, m.name, m.params);
            let report = b.card(&[face(&text)], &[m.name.to_owned()]);
            let [
                Fragment {
                    binding: Binding::Action(k),
                    ..
                },
            ] = report.fragments.as_slice()
            else {
                panic!("{text}: {report:?}")
            };
            assert_eq!(k.keyword, id);
            expand_action(k).unwrap_or_else(|e| panic!("{text}: {e}"));
        } else {
            let name = &b
                .vocab
                .keyword_actions
                .iter()
                .find(|k| k.id == id)
                .unwrap()
                .name;
            assert_eq!(b.bind(name, "k"), Binding::Direct(id.to_owned()));
        }
    }
}

/// REQ-ING-005: quantities, costs, qualities come from the text, never the metadata.
#[test]
fn parameter_values() {
    let b = binder();
    let r = KeywordRegistry::with_all();
    let params = |s: &str| {
        let Binding::Ability(k) = b.bind(s, "k") else {
            panic!("{s}")
        };
        r.expand(&k).unwrap();
        k.params.unwrap()
    };
    assert_eq!(
        params("Ward—Pay 3 life")["cost"],
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":3}}])
    );
    assert_eq!(params("Afflict 2")["n"], 2);
    assert_eq!(
        params("Protection from red and from blue")["from"][0],
        json!({"pred":"HAS_COLOR","value":{"name":"red"}})
    );
    assert_eq!(params("Hexproof from monocolored")["from"][0]["op"], "AND");
    assert_eq!(
        params("Ward {2}, Pay 1 life")["cost"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(params("Multikicker {1}{W/U}")["multi"], true);
    assert_eq!(params("Megamorph {1}")["megamorph"], true);
    assert_eq!(params("Trample over luminaries")["overLuminaries"], true);
    assert_eq!(params("Equip luminary {2}")["luminary"], true);
    assert_eq!(
        params("Equip creature {3}")["restriction"]["pred"],
        "HAS_CARD_TYPE"
    );
    assert_eq!(params("Ward—Discard a card")["cost"][0]["cost"], "DISCARD");
    assert_eq!(params("Ward—Sacrifice ~")["cost"][0]["cost"], "SACRIFICE");
    assert_eq!(params("Enchant player")["object"]["player"], true);
    assert_eq!(
        params("Cycling {1}, Pay 3 life")["cost"]["cost"],
        "COMPOSITE"
    );
    for q in ["colorless", "multicolored", "everything", "Islands"] {
        params(&format!("Protection from {q}"));
    }
}

/// REQ-ING-005: case-insensitive cross-check over all faces, repeated instances, modal options and missing macros.
#[test]
fn source_cross_check() {
    let b = binder();
    let report = b.card(
        &[
            face("Flying, first strike, and flying\nWard — Pay 3 life"),
            face("Choose one —\n• Scry 1.\n• Learn.\nPartner"),
        ],
        &[
            "flying", "WARD", "Scry", "Learn", "Haste", "unlisted", "Partner",
        ]
        .map(String::from),
    );
    assert_eq!(
        report.warnings,
        BTreeSet::from([
            Warning::TextOnly("FIRST_STRIKE".into()),
            Warning::SourceOnly("HASTE".into()),
            Warning::SourceOnly("unlisted".into())
        ])
    );
    assert_eq!(report.unsupported, BTreeSet::from(["unlisted".into()]));
    assert_eq!(report.fragments[5].mode, Some(0));
    assert_eq!(report.fragments[6].mode, Some(1));
    assert!(matches!(report.fragments[3].binding, Binding::Ability(_)));
    assert_ne!(report.fragments[0].binding, report.fragments[2].binding);
    assert!(matches!(b.bind("Visit", "k"), Binding::Unsupported(_)));
}

/// REQ-ING-005: no silent acceptance of residue or overflow.
#[test]
fn rejects_malformed_parameters() {
    let b = binder();
    for text in [
        "Ward",
        "Ward {Q}",
        "Ward {3} noise",
        "Afflict 9007199254740992",
        "Afflict -4",
        "Hexproof from nonsense",
        "Flying trailing words",
        "Gift gibberish",
        "Double the speed of target land",
    ] {
        assert!(
            matches!(b.bind(text, "k"), Binding::InvalidParameters(_)),
            "{text}"
        );
    }
    assert_eq!(b.bind("Flyingfish", "k"), Binding::Other);
}

/// REQ-ING-005: bounded arbitrary input and hostile parameter suffixes never panic.
#[test]
fn random_bytes() {
    let b = binder();
    let mut n = 73u32;
    for len in 0..256 {
        let bytes = (0..len)
            .map(|_| {
                n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                (n >> 24) as u8
            })
            .collect::<Vec<_>>();
        let s = String::from_utf8_lossy(&bytes);
        for prefix in ["", "Ward ", "Protection from ", "Afflict "] {
            let _ = b.bind(&format!("{prefix}{s}"), "k");
        }
    }
}

/// REQ-ING-005, REQ-DSL-012: two occurrences use distinct face-wide rewrite tokens.
#[test]
fn quality_token_ids() {
    let f = face("Protection from red, hexproof from red");
    let ids = f.abilities[0]
        .body
        .tokens
        .tokens()
        .iter()
        .filter_map(|t| match t {
            TextToken::Word { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    let r = binder().card(std::slice::from_ref(&f), &[]);
    assert_eq!(r.fragments.len(), 2);
    for (fragment, id) in r.fragments.iter().zip(ids) {
        let Binding::Ability(k) = &fragment.binding else {
            panic!("{fragment:?}")
        };
        assert_eq!(
            k.params.as_ref().unwrap()["from"][0]["value"],
            json!({"textToken":id})
        );
    }
}

/// REQ-ING-005: a newer rules vocabulary cannot invent engine support.
#[test]
fn new_vocabulary_entry_is_unsupported() {
    let mut vocab = RulesVocabulary::bundled().unwrap().clone();
    for entries in [&mut vocab.keyword_abilities, &mut vocab.keyword_actions] {
        let mut k = entries[0].clone();
        k.id = format!("NEW_{}", k.id);
        k.name = format!("New {}", k.name);
        entries.insert(0, k);
    }
    let b = Binder::new(&vocab);
    for k in [&vocab.keyword_abilities[0], &vocab.keyword_actions[0]] {
        let report = b.card(&[face(&k.name)], std::slice::from_ref(&k.name));
        assert_eq!(report.unsupported, BTreeSet::from([k.id.clone()]));
        assert!(report.warnings.is_empty());
    }
}

/// REQ-ING-005: a compound cost has the same binding alone and anywhere in a list.
#[test]
fn list_preserves_cost_components() {
    let b = binder();
    for keyword in [
        "Ward {2}, Pay 1 life",
        "Ward {2}, Discard a card, Pay 3 life",
        "Cycling {1}, {T}, Sacrifice ~",
        "Boast—{1}, {T}: Draw a card",
    ] {
        for (line, index) in [
            (format!("Flying, {keyword}"), 1),
            (format!("{keyword}, flying"), 0),
            (format!("Flying, {keyword}, and haste"), 1),
        ] {
            let report = b.card(&[face(&line)], &[]);
            assert_eq!(
                report.fragments.len(),
                line.matches(',').count() + 1 - keyword.matches(',').count(),
                "{line}"
            );
            let fragment = &report.fragments[index];
            assert_eq!(fragment.text, keyword);
            let expected = b.bind(keyword, &format!("kw{index}"));
            assert!(matches!(expected, Binding::Ability(_)));
            assert_eq!(fragment.binding, expected);
        }
    }
}

/// REQ-ING-005: a cost-shaped independent action must survive a failed combined parse.
#[test]
fn list_preserves_independent_actions() {
    let b = binder();
    let r = b.card(&[face("Flying, discard a card, haste")], &[]);
    assert_eq!(
        r.fragments
            .iter()
            .filter_map(|f| f.binding.id())
            .collect::<Vec<_>>(),
        ["FLYING", "DISCARD", "HASTE"]
    );
}

/// REQ-ING-005, REQ-ING-006. CR 701.59. A keyword action inside
/// a cost does not become a second ability or a resolution instruction.
#[test]
fn evidence_is_a_component_of_the_keyword_cost() {
    for name in ["Bestow", "Kicker", "Ward"] {
        let text = format!("Flying, {name}—{{4}}{{G}}, Collect evidence 9.");
        let r = binder().card(&[face(&text)], &[]);
        assert_eq!(r.fragments.len(), 2, "{r:?}");
        let Binding::Ability(k) = &r.fragments[1].binding else {
            panic!("missing keyword cost")
        };
        assert_eq!(
            k.params.as_ref().unwrap()["cost"],
            json!([{"cost":"PAY_MANA","mana":"{4}{G}"},{"cost":"COLLECT_EVIDENCE","n":{"LITERAL":9}}])
        );
    }
    assert!(matches!(
        binder().bind("Bestow—{U}, collect evidence nine-ish.", "a"),
        Binding::InvalidParameters(_)
    ));
}

/// REQ-ING-005, REQ-ING-006. CR 118.8, 118.9, 702.138. A
/// compound keyword cost keeps all of its selectors and does not consume
/// another independent keyword following it.
#[test]
fn keyword_costs_use_the_same_resource_selectors_as_activations() {
    let report = binder().card(
        &[face(
            "Flying, Escape—{3}{U}, Exile five other cards from your graveyard, haste",
        )],
        &[],
    );
    assert_eq!(report.fragments.len(), 3, "{report:?}");
    let Binding::Ability(k) = &report.fragments[1].binding else {
        panic!("missing escape cost")
    };
    let cost = &k.params.as_ref().unwrap()["cost"];
    assert_eq!(cost[0], json!({"cost":"PAY_MANA","mana":"{3}{U}"}));
    assert_eq!(
        cost[1],
        json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":{"LITERAL":5},
        "selector":{"zones":["GRAVEYARD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}})
    );
    let b = binder();
    for (text, kind, count) in [
        ("Buyback—Sacrifice three lands.", "SACRIFICE", 3),
        ("Kicker—Sacrifice an artifact or creature.", "SACRIFICE", 1),
        ("Flashback—Discard four cards.", "DISCARD", 4),
        ("Ward—Sacrifice two creatures.", "SACRIFICE", 2),
    ] {
        let Binding::Ability(k) = b.bind(text, "k") else {
            panic!("{text}")
        };
        let node = &k.params.as_ref().unwrap()["cost"][0];
        assert_eq!(node["cost"], kind, "{text}");
        assert_eq!(node["count"], json!({"LITERAL":count}));
    }
    for invalid in [
        "Escape—{G}, exile two other cards from your graveyard if able.",
        "Buyback—Sacrifice lands.",
        "Kicker—Discard two cards, draw a card.",
    ] {
        assert!(
            matches!(b.bind(invalid, "k"), Binding::InvalidParameters(_)),
            "{invalid}"
        );
    }
}

/// REQ-ING-005, REQ-CAST-001. CR 702.6a, 702.6c. A cost
/// constrains payment and a restriction constrains the creature target.
#[test]
fn equip_separates_resource_payments_from_target_restrictions() {
    let b = binder();
    let params = |text: &str| {
        let Binding::Ability(k) = b.bind(text, "equip") else {
            panic!("{text}")
        };
        k.params.unwrap()
    };
    let cost = params("Equip—Discard two cards.");
    assert_eq!(cost["cost"][0]["cost"], "DISCARD");
    assert!(!cost.contains_key("restriction"));
    let fee = params("Equip—Sacrifice a creature.");
    assert_eq!(fee["cost"][0]["cost"], "SACRIFICE");
    assert!(!fee.contains_key("restriction"));
    let leader = params("Equip leader {4}");
    assert_eq!(leader["restriction"]["kind"], "LEADER");
    let qualified = params("Equip legendary creature {3}");
    assert!(qualified["restriction"].to_string().contains("Legendary"));
    assert_eq!(qualified["cost"][0]["mana"], "{3}");
    assert!(matches!(
        b.bind("Equip mysterious thing {3}", "unknown"),
        Binding::InvalidParameters(_)
    ));
}

/// REQ-ING-005. CR 702.33b. Preserve both printed costs even if identical.
#[test]
fn two_kicker_costs_are_separate_instances() {
    for right in ["{G}", "{2}"] {
        let report = binder().card(
            &[face(&format!("Kicker {{2}} and/or {right}"))],
            &["Kicker".into()],
        );
        assert_eq!(report.fragments.len(), 2, "{report:?}");
        for (index, expected) in ["{2}", right].into_iter().enumerate() {
            let Binding::Ability(k) = &report.fragments[index].binding else {
                panic!("missing kicker")
            };
            assert_eq!(k.keyword, "KICKER");
            assert_eq!(k.base.ability_id, format!("kw{index}"));
            assert_eq!(k.params.as_ref().unwrap()["cost"][0]["mana"], expected);
        }
    }
    for malformed in [
        "Kicker {1} and/or bogus",
        "Kicker {1} and/or {R} and/or {G}",
        "Multikicker {2} and/or {3}",
    ] {
        let report = binder().card(&[face(malformed)], &[]);
        assert!(
            matches!(report.fragments[0].binding, Binding::InvalidParameters(_)),
            "{malformed}"
        );
    }
}

/// REQ-ING-005: many comma-separated costs form one fragment without recursion.
#[test]
fn long_cost_list() {
    let line = format!("Flying, Ward {{1}}{}, haste", ", Pay 1 life".repeat(1024));
    let r = binder().card(&[face(&line)], &[]);
    assert_eq!(r.fragments.len(), 3);
    let Binding::Ability(k) = &r.fragments[1].binding else {
        panic!("expected ward")
    };
    assert_eq!(
        k.params.as_ref().unwrap()["cost"].as_array().unwrap().len(),
        1025
    );
}

// REQ-ING-002, REQ-ING-005. CR 702.14a, 702.29e, 702.48a: the source list also names the
// variants of a keyword. It is a cross-check, so a known variant is not an unsupported keyword.
#[test]
fn source_variant_names() {
    let b = binder();
    let check = |text: &str, names: &[&str]| {
        let names: Vec<_> = names.iter().map(|s| (*s).to_owned()).collect();
        b.card(&[face(text)], &names)
    };
    for (text, names) in [
        ("Swampwalk", &["Landwalk", "Swampwalk"][..]),
        ("Goblin offering", &["Offering", "Goblin offering"]),
    ] {
        let report = check(text, names);
        assert!(report.unsupported.is_empty(), "{report:?}");
        assert!(report.warnings.is_empty(), "{report:?}");
    }
    // CR 702.29e. All three annotations map to the same typecycling keyword.
    let names = ["Typecycling", "Plainscycling", "Basic landcycling"];
    let report = check("Plainscycling {2}", &names);
    assert!(report.unsupported.is_empty(), "{report:?}");
    assert!(report.warnings.is_empty(), "{report:?}");
    assert!(check("", &["Nonbasic landwalk"]).unsupported.is_empty());
    for name in [
        "Boardwalk",
        "Recycling",
        "walk",
        "cycling up",
        "Unknown offering",
    ] {
        let report = check("", &[name]);
        assert_eq!(report.unsupported, BTreeSet::from([name.to_owned()]));
    }
}

/// REQ-ING-005. Keep player restrictions distinct from a permanent's controller.
#[test]
fn enchant_host_restrictions() {
    let b = binder();
    let registry = KeywordRegistry::with_all();
    let host = |s: &str| {
        let Binding::Ability(k) = b.bind(s, "a") else {
            panic!("{s}")
        };
        registry.expand(&k).unwrap();
        k.params.unwrap()["object"].clone()
    };
    assert_eq!(
        host("Enchant modified creature")["conditions"][1]["kind"],
        "MODIFIED"
    );
    assert_eq!(
        host("Enchant creature with another Aura attached to it")["conditions"][1]["kind"],
        "OTHER_AURA"
    );
    assert_eq!(
        host("Enchant noncommander creature")["conditions"][1]["op"],
        "NOT"
    );
    assert_eq!(
        host("Enchant instant card in a graveyard")["zones"],
        json!(["GRAVEYARD"])
    );
    let ours = host("Enchant creature you control");
    assert!(ours.get("player").is_none());
    assert_eq!(
        ours["conditions"][1],
        json!({"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}})
    );
    let theirs = host("Enchant artifact or land an opponent controls");
    assert_eq!(theirs["conditions"][0]["op"], "OR");
    assert_eq!(theirs["conditions"][1]["player"]["ref"], "EACH_OPPONENT");
    assert_eq!(host("Enchant opponent")["player"]["ref"], "EACH_OPPONENT");
    assert_eq!(host("Enchant permanent")["pred"], "IS_PERMANENT");
    assert_eq!(
        host("Enchant nonland permanent")["conditions"][1]["op"],
        "NOT"
    );
    assert_eq!(
        host("Enchant basic land")["conditions"][1]["pred"],
        "HAS_SUPERTYPE"
    );
    assert_eq!(
        host("Enchant tapped creature")["conditions"][1]["pred"],
        "TAPPED"
    );
    assert_eq!(
        host("Enchant creature without flying")["conditions"][1]["op"],
        "NOT"
    );
    assert_eq!(
        host("Enchant creature with flying")["conditions"][1]["keyword"],
        "FLYING"
    );
    assert!(matches!(
        b.bind("Enchant creature or unknown thing", "a"),
        Binding::InvalidParameters(_)
    ));
}

/// REQ-ING-005. Source tags must agree with the actual ability or token text.
#[test]
fn corroborated_annotations_are_not_unknown_abilities() {
    let b = binder();
    let tags = ["Treasure".to_owned(), "Synthetic".to_owned()];
    let present = b.card(&[face("Synthetic — Create a Treasure token.")], &tags);
    assert!(present.unsupported.is_empty(), "{present:?}");
    let absent = b.card(&[face("Draw a card.")], &tags);
    assert_eq!(absent.unsupported, BTreeSet::from(tags));
}

#[test]
fn format_keywords_require_complete_text() {
    let b = binder();
    for line in [
        "Flying",
        "Partner with",
        "Partner — Unrecognized",
        "Partner\nPartner — Unrecognized",
    ] {
        let report = b.card(&[face(line)], &["Partner".into()]);
        assert!(report.unsupported.contains("PARTNER"), "{line}");
    }
    let named = b.card(&[face("Partner with Test Subject")], &["Partner".into()]);
    assert!(named.unsupported.is_empty());
    assert!(
        matches!(&named.fragments[0].binding, Binding::Ability(k) if k.keyword=="PARTNER_WITH")
    );
    assert!(matches!(b.bind("Partner", "k"), Binding::Ability(_)));
    assert!(matches!(b.bind("Hidden agenda", "k"), Binding::Ability(_)));
}

#[test]
fn req_ing_005_partner_variants_preserve_the_name() {
    let b = binder();
    for (tag, word) in [
        ("Choose a Background", "CHOOSE_A_BACKGROUND"),
        ("Doctor's companion", "DOCTORS_COMPANION"),
        ("Partner with", "PARTNER_WITH"),
    ] {
        let whole = if word == "PARTNER_WITH" {
            "Partner with Synthetic Unit, Lead"
        } else {
            tag
        };
        let report = b.card(&[face(whole)], &[tag.to_string()]);
        assert!(report.unsupported.is_empty(), "{report:?}");
        assert_eq!(report.fragments.len(), 1);
        let Binding::Ability(k) = &report.fragments[0].binding else {
            panic!("{report:?}")
        };
        assert_eq!(k.keyword, word);
        if word == "PARTNER_WITH" {
            assert_eq!(k.params.as_ref().unwrap()["with"], "Synthetic Unit, Lead");
        }
        assert!(
            !b.card(&[face("Flying")], &[tag.to_string()])
                .unsupported
                .is_empty()
        );
    }
    for invalid in [
        "Partner with",
        "Choose a Background again",
        "Doctor's companion extra",
    ] {
        assert!(
            matches!(b.bind(invalid, "k"), Binding::Unsupported(_)),
            "{invalid}"
        );
    }
}

/// REQ-ING-005. The source tag can describe a variant or a mode.
/// The printed text, never that tag, supplies the ability.
#[test]
fn req_ing_005_variant_and_mode_annotations_require_text() {
    let b = binder();
    for (text, tags) in [
        (
            "Partner with Synthetic Unit, Lead",
            vec!["Partner", "Partner with"],
        ),
        ("Gift a Food", vec!["Gift", "Food"]),
        ("Gift a Treasure", vec!["Gift", "Treasure"]),
        (
            "Create a 2/2 green Food artifact creature token.",
            vec!["Food"],
        ),
        (
            "Create a Food or a Treasure token.",
            vec!["Treasure", "Food"],
        ),
        ("Jump-start", vec!["Jump", "Jump-start"]),
        ("Hexproof from green", vec!["Hexproof from"]),
        ("Descend 4 — Draw a card.", vec!["Descend"]),
        (
            "Choose one —\n• Create a Treasure token.\n• Create a Food token.",
            vec!["Treasure", "Food"],
        ),
        (
            "Choose one —\n• This creature becomes prepared.\n• Draw a card.",
            vec!["Prepared"],
        ),
        (
            "Create a Cursed Role token attached to target creature.",
            vec!["Role token"],
        ),
    ] {
        let tags = tags.into_iter().map(String::from).collect::<Vec<_>>();
        let report = b.card(&[face(text)], &tags);
        assert!(report.unsupported.is_empty(), "{text} {report:?}");
        assert!(
            !b.card(&[face("Flying")], &tags).unsupported.is_empty(),
            "{text}"
        );
    }
    assert!(
        !b.card(&[face("Hexproof")], &["Hexproof from".into()])
            .unsupported
            .is_empty()
    );
    assert!(
        !b.card(&[face("Descend 5 — Draw a card.")], &["Descend".into()])
            .unsupported
            .is_empty()
    );
}

/// REQ-ING-005. CR 702.16g, 702.16k. Each listed quality binds
/// separately, and only actual terms of the local vocabulary qualify.
#[test]
fn req_ing_005_protection_group_uses_recognized_qualities() {
    let b = binder();
    let r = KeywordRegistry::with_all();
    let params = |s: &str| {
        let Binding::Ability(k) = b.bind(s, "k") else {
            panic!("{s}")
        };
        r.expand(&k).unwrap();
        k.params.unwrap()
    };
    assert_eq!(
        params("Protection from each color")["from"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        params("Protection from each of your opponents")["from"][0]["player"]["ref"],
        "EACH_OPPONENT"
    );
    assert_eq!(
        params("Protection from mana value 7 or less")["from"][0]["cmp"],
        "LE"
    );
    assert_eq!(
        params("Protection from non-Spirit creatures")["from"][0]["conditions"][1]["op"],
        "NOT"
    );
    assert_eq!(
        params("Protection from luminaries")["from"][0]["value"]["name"],
        "Luminary"
    );
    assert_eq!(
        params("Protection from legendary creatures")["from"][0]["conditions"][1]["value"]["name"],
        "Legendary"
    );
    let mut seen = vec![];
    b.bind_list(
        "protection from elves, from wolves, and from mice, vigilance",
        0,
        |_, binding| {
            let Binding::Ability(k) = binding else {
                panic!("quality list")
            };
            r.expand(&k).unwrap();
            seen.push(k);
        },
    );
    assert_eq!(seen.len(), 2);
    let from = &seen[0].params.as_ref().unwrap()["from"];
    assert_eq!(from[0]["value"]["name"], "Elf");
    assert_eq!(from[1]["value"]["name"], "Wolf");
    assert_eq!(from[2]["value"]["name"], "Mouse");
    assert_eq!(seen[1].keyword, "VIGILANCE");
    for malformed in [
        "Protection from non-unknownxyz creatures",
        "Protection from each color except red",
        "Protection from mana value X or less",
        "Protection from red, from black, and from unboundxyz",
    ] {
        assert!(
            !matches!(b.bind(malformed, "test"), Binding::Ability(_)),
            "{malformed}"
        );
    }
}

/// REQ-ING-005, REQ-DSL-014. Restrictions belong to a single keyword
/// instance and survive its expansion into the actual activation.
#[test]
fn equip_prices_limits_and_timing_require_complete_restrictions() {
    let b = binder();
    for (text, limited) in [
        ("Equip {1}. Activate only once each turn.", true),
        ("Equip—Pay 4 life. Activate only once each turn.", true),
        (
            "Equip—Sacrifice another nonland permanent. Activate only once each turn.",
            true,
        ),
        (
            "Equip {4}. This ability costs {2} less to activate if you're the monarch.",
            false,
        ),
        (
            "Equip {5}. This ability costs {1} less to activate for each other creature you control.",
            false,
        ),
    ] {
        let Binding::Ability(k) = b.bind(text, "test") else {
            panic!("{text}")
        };
        let expanded = KeywordRegistry::with_all().expand(&k).unwrap();
        let a = expanded.activated()[0];
        if limited {
            assert_eq!(a.limits.as_ref().unwrap()[0].per_turn, Some(1));
        } else {
            assert!(a.activation_price.is_some(), "{text}");
        }
    }
    for text in [
        "Equip {1}. Activate only on Sundays.",
        "Equip {2}. Activate only once each turn. Activate only twice each turn.",
        "Equip {3}. This ability costs {1} less to activate if you're asleep.",
    ] {
        assert!(
            !matches!(b.bind(text, "test"), Binding::Ability(_)),
            "{text}"
        );
    }
}

#[test]
fn req_ing_006_only_corroborated_modal_captions_are_annotations() {
    let card = face(
        "Choose one —
• Take Flight — Draw a card.
• Hide Away — You gain 2 life.",
    );
    let labels = ["Take Flight".into(), "Hide Away".into()];
    assert!(
        binder()
            .card(std::slice::from_ref(&card), &labels)
            .unsupported
            .is_empty()
    );
    let mut extra = Vec::from(labels);
    extra.push("Unrecognized Trait".into());
    let report = binder().card(&[card], &extra);
    assert_eq!(
        report.unsupported,
        BTreeSet::from(["Unrecognized Trait".into()])
    );
    let mixed = face(
        "Choose one —
• Take Flight — Draw a card.
• You gain 2 life.",
    );
    assert!(
        binder()
            .card(&[mixed], &["Take Flight".into()])
            .unsupported
            .contains("Take Flight")
    );
}

/// REQ-ING-006. CR 702.14a–c. Every adjective qualifies the same land.
#[test]
fn req_ing_006_landwalk_uses_typed_land_qualities() {
    let b = binder();
    for (text, types) in [
        ("Islandwalk", json!(["Island"])),
        (
            "Snow swampwalk",
            json!([{"kind":"SUPERTYPE","value":"Snow"},"Swamp"]),
        ),
        (
            "Legendary landwalk",
            json!([{"kind":"SUPERTYPE","value":"Legendary"}]),
        ),
        (
            "Nonbasic landwalk",
            json!([{"kind":"SUPERTYPE","value":"Basic","not":true}]),
        ),
        (
            "Artifact landwalk",
            json!([{"kind":"TYPE","value":"Artifact"}]),
        ),
    ] {
        let Binding::Ability(k) = b.bind(text, "walk") else {
            panic!("{text}")
        };
        assert_eq!(k.keyword, "LANDWALK");
        assert_eq!(k.params.unwrap()["types"], types);
    }
    for text in [
        "Unknown landwalk",
        "Artifact notalandwalk",
        "Forest swampwalk",
        "Landwalk",
    ] {
        assert!(
            !matches!(b.bind(text, "walk"), Binding::Ability(_)),
            "{text}"
        );
    }
}

/// REQ-ING-006, REQ-DSL-014. CR 702.11d–g. A kind of stack
/// item and a list of source colors are separate parameters.
#[test]
fn req_ing_006_hexproof_distinguishes_stack_kind_from_colors() {
    let b = binder();
    let reg = KeywordRegistry::with_all();
    for (text, count) in [
        ("Hexproof from each color", 5),
        ("Hexproof from activated and triggered abilities", 1),
    ] {
        let Binding::Ability(k) = b.bind(text, "guard") else {
            panic!("{text}")
        };
        let report = b.card(&[face(text)], &["Hexproof from".into()]);
        assert!(report.unsupported.is_empty(), "{text}");
        assert_eq!(reg.expand(&k).unwrap().abilities.len(), count);
    }
    let bad = face("Hexproof from triggered abilities");
    assert!(
        !b.card(&[bad], &["Hexproof from".into()])
            .unsupported
            .is_empty()
    );
}
