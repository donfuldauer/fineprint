// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of the combat and evasion keyword macros (REQ-DSL-014, REQ-TURN-002,
//! REQ-TEST-001; SRS 14.6, 14.7): the fifteen-id registry family and its link to the rules
//! vocabulary, one behavioural test per macro through the real seams (the block solver, the
//! combat damage step and the real interpreter), parameters, multiplicity, determinism
//! properties and the order independence of the pump effects in layer 7c.
//!
//! Black-box: written from the #71 FP-069 Independent Tester brief and the "#71 pinned
//! expansions" table of docs/DECISIONS.md only. CR text: CR-2026-11-06 as extracted by the
//! rules-researcher for #71. Synthetic objects only (R5).

#[path = "spec_keywords_combat_family_support.rs"]
mod fam;

use std::collections::{BTreeMap, BTreeSet};

use fam::*;
use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::choice::{
    ChoiceContext, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, Interrupt, Status,
};
use fineprint_core::combat::{
    Attacked, BlockCandidate, BlockDeclaration, BlockHost, BlockIllegal, CombatDamage,
    CombatantFacts, DamageHost, DamageIllegal, DamageOutcome, DamageState, DamageStep, Trample,
    begin_damage, check_assignment, check_block_declaration, combat_damage_step,
};
use fineprint_core::events::DamageTarget;
use fineprint_core::keywords::{
    COMBAT_IDS, EVERGREEN_IDS, Expansion, KeywordArgs, KeywordError, KeywordMacro, KeywordRegistry,
    Multiplicity, register_combat, register_evergreen,
};
use fineprint_core::layers::{
    Affected, ContinuousEffect, ContinuousEffects, EffectOrigin, LayerEnvironment,
    LayerModification, MatchContext, ObjectBase, RuleEntry, RuleSet, evaluate, literal_of,
};
use fineprint_core::objects::Characteristics;
use fineprint_core::txn::{Transactional, Transactions};
use fineprint_dsl::ability::{AbilityAST, Layer, RuleKind, RuleModification};
use fineprint_dsl::canonical::{canonicalize, to_canonical_vec};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST};
use fineprint_dsl::vocab::{COLOR_WORDS, RulesVocabulary};
use serde_json::{Map, Value, json};

fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

// =============================================================================================
// 1. Registry and vocabulary (REQ-DSL-014; SRS 14.7)
// =============================================================================================

/// The heading rule of each combat macro, as the brief lists it (= its vocab `ruleRef`).
const CR_REFS: [(&str, &str); 15] = [
    ("INTIMIDATE", "702.13"),
    ("LANDWALK", "702.14"),
    ("BANDING", "702.22"),
    ("RAMPAGE", "702.23"),
    ("FLANKING", "702.25"),
    ("SHADOW", "702.28"),
    ("HORSEMANSHIP", "702.31"),
    ("FEAR", "702.36"),
    ("PROVOKE", "702.39"),
    ("BUSHIDO", "702.45"),
    ("EXALTED", "702.83"),
    ("SKULK", "702.118"),
    ("AFFLICT", "702.130"),
    ("MENTOR", "702.134"),
    ("TRAINING", "702.149"),
];

/// REQ-DSL-014: `COMBAT_IDS` is exactly the fifteen ids in ascending order, and each is
/// `get`-able after `register_combat`.
#[test]
fn req_dsl_014_combat_ids_are_the_fifteen_ascending() {
    assert_eq!(COMBAT_IDS.to_vec(), COMBAT.to_vec());
    let mut sorted = COMBAT_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, COMBAT_IDS.to_vec(), "ascending and distinct");
    let mut r = KeywordRegistry::new();
    assert_eq!(register_combat(&mut r), Ok(()));
    assert_eq!(
        r.ids(),
        COMBAT.to_vec(),
        "combat alone registers exactly the 15"
    );
    for id in COMBAT {
        assert_eq!(r.get(id).map(|m| m.id), Some(id), "{id} is get-able");
    }
    let full = reg();
    for id in COMBAT.iter().chain(EVERGREEN_IDS.iter()) {
        assert!(full.get(id).is_some(), "{id} after evergreen + combat");
    }
    assert_eq!(full.ids().len(), COMBAT.len() + EVERGREEN_IDS.len());
}

/// REQ-DSL-014 (CR 702.1d): every combat id is a keyword ability of the rules vocabulary, and
/// each macro's `cr_ref` equals its vocab `ruleRef` and the brief's heading rule.
#[test]
fn req_dsl_014_combat_ids_are_vocab_keywords_with_matching_cr_ref() {
    let vocab = RulesVocabulary::bundled().expect("the bundled vocabulary loads");
    let r = reg();
    for (id, cr) in CR_REFS {
        let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
        let k = vocab
            .keyword_ability(id)
            .unwrap_or_else(|| panic!("{id} is not a vocab keyword ability"));
        assert_eq!(m.cr_ref, k.rule_ref, "{id}: cr_ref = vocab ruleRef");
        assert_eq!(m.cr_ref, cr, "{id}: cr_ref = the brief's heading");
        assert!(!m.name.is_empty(), "{id}: name");
    }
}

/// REQ-DSL-014 (SRS 14.7: each macro carries its CR reference): `cr_rules` is non-empty and
/// every entry is a lettered sub-rule of `cr_ref`; the rules under test are among them.
#[test]
fn req_dsl_014_combat_cr_rules_are_sub_rules() {
    let r = reg();
    for id in COMBAT {
        let m = r.get(id).expect("registered");
        assert!(!m.cr_rules.is_empty(), "{id}");
        for rule in m.cr_rules {
            let rest = rule.strip_prefix(m.cr_ref).unwrap_or("");
            assert!(
                !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase()),
                "{id}: {rule} is not a lettered sub-rule of {}",
                m.cr_ref
            );
        }
    }
    // CR 702.22j, 702.22k, 702.22m are what BANDING implements (the brief).
    let banding = r.get("BANDING").expect("registered");
    for rule in ["702.22j", "702.22k", "702.22m"] {
        assert!(banding.cr_rules.contains(&rule), "BANDING cites {rule}");
    }
    // CR 702.14c, 702.14d for LANDWALK; CR 702.28b for SHADOW.
    assert!(
        r.get("LANDWALK")
            .expect("reg")
            .cr_rules
            .contains(&"702.14c")
    );
    assert!(
        r.get("LANDWALK")
            .expect("reg")
            .cr_rules
            .contains(&"702.14d")
    );
    assert!(r.get("SHADOW").expect("reg").cr_rules.contains(&"702.28b"));
}

fn expand_nothing(_args: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(Expansion::default())
}

/// A synthetic macro squatting on a combat id (R5: not card data).
fn squatter(id: &'static str) -> KeywordMacro {
    KeywordMacro {
        id,
        name: "Test Squatter",
        cr_ref: "702.1",
        cr_rules: &["702.1b"],
        params: &[],
        multiplicity: Multiplicity::Redundant,
        expand: expand_nothing,
    }
}

/// REQ-DSL-014: `register_combat` twice, or on a registry that already holds one of the ids,
/// is `DuplicateMacro`; evergreen and combat share no id and compose in either order.
#[test]
fn req_dsl_014_register_combat_duplicates_and_disjointness() {
    let mut r = reg();
    assert!(
        matches!(
            register_combat(&mut r),
            Err(KeywordError::DuplicateMacro(_))
        ),
        "a second register_combat"
    );
    for id in COMBAT {
        let mut r = KeywordRegistry::new();
        r.register(squatter(id)).expect("an empty registry");
        assert_eq!(
            register_combat(&mut r),
            Err(KeywordError::DuplicateMacro(id.to_owned())),
            "{id} already held"
        );
    }
    let evergreen: BTreeSet<&str> = EVERGREEN_IDS.iter().copied().collect();
    for id in COMBAT {
        assert!(!evergreen.contains(id), "{id} is also evergreen");
    }
    // Either order composes.
    let mut a = KeywordRegistry::new();
    register_combat(&mut a).expect("combat first");
    register_evergreen(&mut a).expect("then evergreen");
    assert_eq!(a.ids(), reg().ids());
    assert_eq!(KeywordRegistry::with_combat().ids(), reg().ids());
    // The evergreen registry alone does not know the combat ids.
    assert_eq!(
        KeywordRegistry::evergreen().expand(&bare("SHADOW")),
        Err(KeywordError::UnknownKeyword("SHADOW".to_owned()))
    );
}

// =============================================================================================
// The block host (CR 509.1a-c)
// =============================================================================================

/// P1 attacks with `attackers`; P2 declares blockers among its creatures. Every selector is
/// evaluated by the real interpreter over the board (support `Board`).
struct Blocks {
    b: Board,
    attackers: Vec<u64>,
}

impl BlockHost for Blocks {
    fn rule_set(&self) -> &RuleSet {
        &self.b.set
    }

    fn defending_player(&self) -> PlayerId {
        P2
    }

    fn candidates(&self) -> Vec<BlockCandidate> {
        self.b
            .objs
            .values()
            .filter(|o| o.controller == P2 && o.card_types.contains("Creature"))
            .map(|o| BlockCandidate {
                id: oid(o.id),
                tapped: o.tapped,
                is_battle: false,
            })
            .collect()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.attackers.iter().map(|&a| oid(a)).collect()
    }

    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.b.entry_selects(entry, "blockers", blocker.get())
    }

    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.b.entry_selects(entry, "attackers", attacker.get())
    }

    /// DECISIONS #71 seam gap 7: read in the context of the entry's source (`SELF` = the
    /// attacker whose evasion it is), the blocker the subject.
    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, _attacker: ObjectId) -> bool {
        self.b.entry_selects(entry, "blockedOnlyBy", blocker.get())
    }
}

fn blocks(objs: Vec<Obj>, attackers: &[u64]) -> Blocks {
    Blocks {
        b: Board::new(objs),
        attackers: attackers.to_vec(),
    }
}

fn bd(pairs: &[(u64, &[u64])]) -> BlockDeclaration {
    pairs
        .iter()
        .map(|(b, a)| (oid(*b), a.iter().map(|&x| oid(x)).collect::<BTreeSet<_>>()))
        .collect()
}

fn block_ok(h: &Blocks, pairs: &[(u64, &[u64])]) -> bool {
    check_block_declaration(h, &bd(pairs)).is_ok()
}

fn block_restricted(h: &Blocks, pairs: &[(u64, &[u64])]) -> bool {
    matches!(
        check_block_declaration(h, &bd(pairs)),
        Err(BlockIllegal::RestrictionDisobeyed(_))
    )
}

/// The single STATIC ability of an evasion expansion, as JSON.
fn single_static(e: &Expansion) -> Value {
    let all = abilities_json(e);
    assert_eq!(all.len(), 1, "one ability: {all:?}");
    assert_eq!(all[0]["kind"], json!("STATIC"));
    assert_eq!(all[0]["abilityId"], json!("a1.k0"));
    all[0].clone()
}

fn rule_json(kind: &str, params: Value) -> Value {
    let mut m = Map::new();
    m.insert("type".to_owned(), json!("RULE"));
    m.insert("kind".to_owned(), json!(kind));
    if let Value::Object(p) = params {
        m.extend(p);
    }
    Value::Object(m)
}

// =============================================================================================
// 2. One behavioural test per macro: evasion (CR 509.1b)
// =============================================================================================

/// REQ-DSL-014, REQ-TURN-002 (CR 702.28b, 509.1b): "A creature with shadow can't be blocked by
/// creatures without shadow, and a creature without shadow can't be blocked by creatures with
/// shadow." Through the block solver, both directions illegal and shadow-vs-shadow legal.
#[test]
fn req_dsl_014_shadow_blocks_only_between_shadow_creatures() {
    // CR 702.28a, CR 702.28b, CR 509.1b
    let st = single_static(&expand(&bare("SHADOW")));
    assert_eq!(
        st["effects"],
        json!([
            rule_json(
                "EVASION",
                json!({"attackers": s(), "blockedOnlyBy": hk("SHADOW")})
            ),
            rule_json(
                "BLOCK_RESTRICTION",
                json!({"attackers": {"op": "NOT", "condition": hk("SHADOW")}, "blockers": hk("SHADOW")})
            ),
        ]),
        "one STATIC, EVASION then BLOCK_RESTRICTION (pinned)"
    );
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2).kw(&["SHADOW"]).attacking(),
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 2, 2).kw(&["SHADOW"]),
            Obj::creature(11, P2, 2, 2),
        ],
        &[1, 2],
    );
    assert!(
        block_restricted(&h, &[(11, &[1])]),
        "shadow attacker, blocker without shadow"
    );
    assert!(
        block_restricted(&h, &[(10, &[2])]),
        "attacker without shadow, blocker with shadow"
    );
    assert!(block_ok(&h, &[(10, &[1])]), "shadow blocks shadow");
    assert!(block_ok(&h, &[(11, &[2])]), "neither has shadow");
    assert!(block_ok(&h, &[(10, &[1]), (11, &[2])]));
    assert!(block_restricted(&h, &[(10, &[1]), (11, &[1])]));
    assert!(block_ok(&h, &[]), "not blocking is legal");
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.31b, 509.1b): a creature with horsemanship can't be
/// blocked by creatures without horsemanship; a horsemanship creature can block a creature
/// with or without horsemanship.
#[test]
fn req_dsl_014_horsemanship_blocked_only_by_horsemanship() {
    // CR 702.31a, CR 702.31b, CR 509.1b
    let st = single_static(&expand(&bare("HORSEMANSHIP")));
    assert_eq!(
        st["effects"],
        json!([rule_json(
            "EVASION",
            json!({"attackers": s(), "blockedOnlyBy": hk("HORSEMANSHIP")})
        )])
    );
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2).kw(&["HORSEMANSHIP"]).attacking(),
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 2, 2).kw(&["HORSEMANSHIP"]),
            Obj::creature(11, P2, 2, 2),
        ],
        &[1, 2],
    );
    assert!(
        block_restricted(&h, &[(11, &[1])]),
        "blocker without horsemanship"
    );
    assert!(
        block_ok(&h, &[(10, &[1])]),
        "horsemanship blocks horsemanship"
    );
    assert!(
        block_ok(&h, &[(10, &[2])]),
        "a horsemanship creature blocks a plain attacker"
    );
    assert!(block_ok(&h, &[(11, &[2])]));
    assert!(block_ok(&h, &[]));
}

/// The pinned "artifact creature" disjunct of FEAR and INTIMIDATE.
fn artifact_creature() -> Value {
    json!({"op": "AND", "conditions": [
        {"pred": "IS_CREATURE"},
        {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}
    ]})
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.36b, 509.1b): "A creature with fear can't be blocked
/// except by artifact creatures and/or black creatures."
#[test]
fn req_dsl_014_fear_blocked_only_by_artifact_or_black() {
    // CR 702.36a, CR 702.36b, CR 509.1b
    let st = single_static(&expand(&bare("FEAR")));
    let only_by = json!({"op": "OR", "conditions": [
        artifact_creature(),
        {"op": "AND", "conditions": [
            {"pred": "IS_CREATURE"},
            {"pred": "HAS_COLOR", "value": {"name": "black"}}
        ]}
    ]});
    assert_eq!(
        st["effects"],
        json!([rule_json(
            "EVASION",
            json!({"attackers": s(), "blockedOnlyBy": only_by})
        )])
    );
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2)
                .color("red")
                .kw(&["FEAR"])
                .attacking(),
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 2, 2).color("green"),
            Obj::creature(11, P2, 2, 2).color("black"),
            Obj::creature(12, P2, 2, 2).card_type("Artifact"),
            Obj::creature(13, P2, 2, 2)
                .color("green")
                .card_type("Artifact"),
            Obj::creature(14, P2, 2, 2).color("black").color("white"),
            Obj::creature(15, P2, 2, 2),
        ],
        &[1, 2],
    );
    assert!(block_restricted(&h, &[(10, &[1])]), "a green blocker");
    assert!(
        block_restricted(&h, &[(15, &[1])]),
        "a colorless non-artifact"
    );
    assert!(block_ok(&h, &[(11, &[1])]), "a black blocker");
    assert!(block_ok(&h, &[(12, &[1])]), "an artifact creature");
    assert!(block_ok(&h, &[(13, &[1])]), "a green artifact creature");
    assert!(block_ok(&h, &[(14, &[1])]), "a black and white creature");
    assert!(
        block_ok(&h, &[(10, &[2])]),
        "fear is only its own creature's"
    );
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.13b, 509.1b): "A creature with intimidate can't be blocked
/// except by artifact creatures and/or creatures that share a color with it." A colorless
/// attacker shares no color: only artifact creatures can block it.
#[test]
fn req_dsl_014_intimidate_blocked_only_by_artifact_or_shared_color() {
    // CR 702.13a, CR 702.13b, CR 509.1b
    let st = single_static(&expand(&bare("INTIMIDATE")));
    let mut conditions = vec![artifact_creature()];
    for c in COLOR_WORDS {
        conditions.push(json!({"op": "AND", "conditions": [
            {"pred": "IS_CREATURE"},
            {"pred": "HAS_COLOR", "value": {"name": c}},
            {"pred": "COMPARE", "cmp": "GE",
             "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                 {"pred": "SAME_AS", "ref": "SELF"},
                 {"pred": "HAS_COLOR", "value": {"name": c}}
             ]}},
             "rhs": {"LITERAL": 1}}
        ]}));
    }
    assert_eq!(
        st["effects"],
        json!([rule_json(
            "EVASION",
            json!({"attackers": s(), "blockedOnlyBy": {"op": "OR", "conditions": conditions}})
        )]),
        "pinned: artifact creature, then SHARES(c) over COLOR_WORDS in order"
    );
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2)
                .color("red")
                .kw(&["INTIMIDATE"])
                .attacking(),
            Obj::creature(3, P1, 2, 2).kw(&["INTIMIDATE"]).attacking(),
            Obj::creature(4, P1, 2, 2)
                .color("white")
                .color("blue")
                .kw(&["INTIMIDATE"])
                .attacking(),
            Obj::creature(10, P2, 2, 2).color("red"),
            Obj::creature(11, P2, 2, 2).color("green"),
            Obj::creature(12, P2, 2, 2).card_type("Artifact"),
            Obj::creature(13, P2, 2, 2).color("red").color("green"),
            Obj::creature(14, P2, 2, 2).color("blue"),
            Obj::creature(15, P2, 2, 2),
        ],
        &[1, 3, 4],
    );
    // A red attacker.
    assert!(block_ok(&h, &[(10, &[1])]), "red blocks red");
    assert!(block_ok(&h, &[(12, &[1])]), "artifact creature blocks red");
    assert!(block_ok(&h, &[(13, &[1])]), "red-green shares red");
    assert!(block_restricted(&h, &[(11, &[1])]), "green does not share");
    assert!(
        block_restricted(&h, &[(15, &[1])]),
        "colorless does not share"
    );
    // A colorless attacker: only artifact creatures.
    assert!(
        block_ok(&h, &[(12, &[3])]),
        "artifact creature blocks colorless"
    );
    for b in [10, 11, 13, 14, 15] {
        assert!(
            block_restricted(&h, &[(b, &[3])]),
            "colorless attacker, blocker {b}"
        );
    }
    // A white-blue attacker: blue shares, red does not.
    assert!(block_ok(&h, &[(14, &[4])]));
    assert!(block_restricted(&h, &[(10, &[4])]));
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.118b, 509.1b): "A creature with skulk can't be blocked by
/// creatures with greater power." Attacker power 2: blocker power 3 illegal, 2 and 1 legal.
#[test]
fn req_dsl_014_skulk_not_blocked_by_greater_power() {
    // CR 702.118a, CR 702.118b, CR 509.1b
    let st = single_static(&expand(&bare("SKULK")));
    assert_eq!(
        st["effects"],
        json!([rule_json(
            "EVASION",
            json!({"attackers": s(), "blockedOnlyBy": {"pred": "POWER", "cmp": "LE",
                "value": {"ATTR": {"ref": "SELF", "attr": "POWER"}}}})
        )])
    );
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2).kw(&["SKULK"]).attacking(),
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 3, 3),
            Obj::creature(11, P2, 2, 5),
            Obj::creature(12, P2, 1, 1),
        ],
        &[1, 2],
    );
    assert!(block_restricted(&h, &[(10, &[1])]), "power 3 > 2");
    assert!(block_ok(&h, &[(11, &[1])]), "power 2 = 2 (not greater)");
    assert!(block_ok(&h, &[(12, &[1])]), "power 1 < 2");
    assert!(block_ok(&h, &[(11, &[1]), (12, &[1])]));
    assert!(block_restricted(&h, &[(10, &[1]), (12, &[1])]));
    assert!(
        block_ok(&h, &[(10, &[2])]),
        "skulk is only its own creature's"
    );
}

/// The pinned LANDWALK node for `words` (each `(pred, word, not)`).
fn landwalk_node(words: &[(&str, &str, bool)]) -> Value {
    let mut land = vec![json!({"pred": "IS_LAND"})];
    for (pred, word, not) in words {
        let w = json!({"pred": pred, "value": {"name": word}});
        land.push(if *not {
            json!({"op": "NOT", "condition": w})
        } else {
            w
        });
    }
    rule_json(
        "EVASION",
        json!({
            "attackers": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                {"pred": "SAME_AS", "ref": "SELF"},
                {"pred": "CONTROLS",
                 "selector": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": land},
                 "player": {"ref": "DEFENDING_PLAYER"}}
            ]},
            "blockedOnlyBy": {"op": "AND", "conditions": [
                {"pred": "IS_CREATURE"},
                {"op": "NOT", "condition": {"pred": "IS_CREATURE"}}
            ]}
        }),
    )
}

fn snow_swamp() -> Value {
    json!({"types": [{"kind": "SUPERTYPE", "value": "Snow"}, {"kind": "SUBTYPE", "value": "Swamp"}]})
}

fn nonbasic() -> Value {
    json!({"types": [{"kind": "SUPERTYPE", "value": "Basic", "not": true}]})
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.14c, 702.14d, 509.1b): a creature with landwalk can't be
/// blocked as long as the defending player controls at least one land with the specified
/// characteristics ("snow swampwalk": both the supertype and the subtype; "nonbasic
/// landwalk": without the supertype); landwalk abilities don't cancel one another.
#[test]
fn req_dsl_014_landwalk_unblockable_while_defender_controls_the_land() {
    // CR 702.14a, CR 702.14b, CR 702.14c, CR 702.14d, CR 509.1b
    let e = expand(&inst("a1", "LANDWALK", Some(snow_swamp())));
    assert_eq!(
        single_static(&e)["effects"],
        json!([landwalk_node(&[
            ("HAS_SUPERTYPE", "Snow", false),
            ("HAS_SUBTYPE", "Swamp", false)
        ])])
    );
    let e = expand(&inst("a1", "LANDWALK", Some(nonbasic())));
    assert_eq!(
        single_static(&e)["effects"],
        json!([landwalk_node(&[("HAS_SUPERTYPE", "Basic", true)])])
    );
    let e = expand(&inst("a1", "LANDWALK", Some(json!({"types": ["Island"]}))));
    assert_eq!(
        single_static(&e)["effects"],
        json!([landwalk_node(&[("HAS_SUBTYPE", "Island", false)])]),
        "a bare word is a land subtype"
    );

    let walker = |lands: Vec<Obj>, defender_walks: bool| {
        let mut objs = vec![
            Obj::creature(1, P1, 2, 2)
                .kwp("LANDWALK", snow_swamp())
                .attacking(),
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 2, 2),
        ];
        let mut d = Obj::creature(11, P2, 2, 2);
        if defender_walks {
            d = d.kwp("LANDWALK", snow_swamp());
        }
        objs.push(d);
        objs.extend(lands);
        blocks(objs, &[1, 2])
    };
    // The defending player controls a snow Swamp: no block of the walker is legal.
    let h = walker(vec![Obj::land(20, P2, &["Snow"], &["Swamp"])], true);
    assert!(
        block_restricted(&h, &[(10, &[1])]),
        "snow Swamp: unblockable"
    );
    // CR 702.14d: the blocker's own identical landwalk does not cancel it.
    assert!(
        block_restricted(&h, &[(11, &[1])]),
        "702.14d: landwalk does not cancel"
    );
    assert!(
        block_ok(&h, &[(10, &[2])]),
        "landwalk is only its own creature's"
    );
    assert!(block_ok(&h, &[]));
    // A non-snow Swamp: blockable.
    let h = walker(vec![Obj::land(21, P2, &[], &["Swamp"])], false);
    assert!(block_ok(&h, &[(10, &[1])]), "a non-snow Swamp");
    // A snow land that is not a Swamp: blockable (both are needed on ONE land).
    let h = walker(
        vec![
            Obj::land(22, P2, &["Snow"], &["Forest"]),
            Obj::land(21, P2, &[], &["Swamp"]),
        ],
        false,
    );
    assert!(block_ok(&h, &[(10, &[1])]), "snow Forest + plain Swamp");
    // The attacking player's snow Swamp does not count.
    let h = walker(vec![Obj::land(23, P1, &["Snow"], &["Swamp"])], false);
    assert!(
        block_ok(&h, &[(10, &[1])]),
        "only the defending player's lands"
    );

    // "Nonbasic landwalk": only basic lands => blockable; one nonbasic land => unblockable.
    let nb = |lands: Vec<Obj>| {
        let mut objs = vec![
            Obj::creature(1, P1, 2, 2)
                .kwp("LANDWALK", nonbasic())
                .attacking(),
            Obj::creature(10, P2, 2, 2),
        ];
        objs.extend(lands);
        blocks(objs, &[1])
    };
    let h = nb(vec![
        Obj::land(20, P2, &["Basic"], &["Swamp"]),
        Obj::land(21, P2, &["Basic"], &["Island"]),
    ]);
    assert!(block_ok(&h, &[(10, &[1])]), "only basic lands");
    let h = nb(vec![
        Obj::land(20, P2, &["Basic"], &["Swamp"]),
        Obj::land(21, P2, &[], &[]),
    ]);
    assert!(block_restricted(&h, &[(10, &[1])]), "a nonbasic land");
    // "Islandwalk" (a bare subtype word).
    let h = blocks(
        vec![
            Obj::creature(1, P1, 2, 2)
                .kwp("LANDWALK", json!({"types": ["Island"]}))
                .attacking(),
            Obj::creature(10, P2, 2, 2),
            Obj::land(20, P2, &["Basic"], &["Island"]),
        ],
        &[1],
    );
    assert!(block_restricted(&h, &[(10, &[1])]), "an Island");
}

// =============================================================================================
// The damage host for BANDING (CR 510.1c-d, 702.22j-k)
// =============================================================================================

/// P1 attacks; `blocks` maps each attacker to its blockers. `banding_chooser` and
/// `blocks_banding` are derived from the real DAMAGE_ASSIGNMENT rule entries of the board
/// (DECISIONS #71 seam gap 5): `"assignment": "BANDING"`, or `"BANDS_WITH_OTHER"` with a
/// `"quality"` (canonical selector text) evaluated by the real interpreter.
#[derive(Clone, Debug)]
struct Fight {
    b: Board,
    attackers: Vec<u64>,
    blocks: BTreeMap<u64, BTreeSet<u64>>,
    trample: BTreeSet<u64>,
    dealt: Vec<CombatDamage>,
}

impl Fight {
    fn new(objs: Vec<Obj>, attackers: &[u64], blocks: &[(u64, &[u64])]) -> Fight {
        Fight {
            b: Board::new(objs),
            attackers: attackers.to_vec(),
            blocks: blocks
                .iter()
                .map(|(a, bs)| (*a, bs.iter().copied().collect()))
                .collect(),
            trample: BTreeSet::new(),
            dealt: Vec::new(),
        }
    }

    /// CR 702.22j-k: the group contains a creature with banding, or a [quality] creature with
    /// "bands with other [quality]" and another [quality] creature.
    fn group_bands(&self, group: &BTreeSet<u64>) -> bool {
        for entry in self.b.set.entries(RuleKind::DamageAssignment) {
            let Some(src) = entry.source.map(|s| s.get()) else {
                continue;
            };
            if !group.contains(&src) || !self.b.entry_selects(entry, "objects", src) {
                continue;
            }
            match entry
                .modification
                .params
                .get("assignment")
                .and_then(Value::as_str)
            {
                Some("BANDING") => return true,
                Some("BANDS_WITH_OTHER") => {
                    let Some(q) = entry
                        .modification
                        .params
                        .get("quality")
                        .and_then(Value::as_str)
                        .and_then(|t| serde_json::from_str::<Value>(t).ok())
                    else {
                        continue;
                    };
                    let has_q = |c: u64| self.b.selects(&q, c, src);
                    if has_q(src) && group.iter().any(|&o| o != src && has_q(o)) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
}

impl DamageHost for Fight {
    fn active_player(&self) -> PlayerId {
        P1
    }

    fn defending_players(&self) -> Vec<PlayerId> {
        vec![P2]
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.attackers.iter().map(|&a| oid(a)).collect()
    }

    fn blockers(&self) -> Vec<ObjectId> {
        self.blocks.values().flatten().map(|&b| oid(b)).collect()
    }

    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
        let o = self.b.objs.get(&creature.get())?;
        if !o.card_types.contains("Creature") {
            return None;
        }
        Some(CombatantFacts {
            controller: o.controller,
            power: o.power.unwrap_or(0),
            toughness: o.toughness.unwrap_or(0),
            marked_damage: 0,
            first_strike: false,
            double_strike: false,
            deathtouch: false,
            trample: if self.trample.contains(&o.id) {
                Trample::Trample
            } else {
                Trample::None
            },
        })
    }

    fn attacked(&self, _attacker: ObjectId) -> Attacked {
        Attacked::Player(P2)
    }

    fn is_blocked(&self, attacker: ObjectId) -> bool {
        self.blocks.contains_key(&attacker.get())
    }

    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .get(&attacker.get())
            .map(|s| s.iter().map(|&b| oid(b)).collect())
            .unwrap_or_default()
    }

    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .iter()
            .filter(|(_, bs)| bs.contains(&blocker.get()))
            .map(|(a, _)| oid(*a))
            .collect()
    }

    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
        let group = self.blocks.get(&attacker.get())?;
        // The defending player: the blockers' controller.
        self.group_bands(group).then_some(P2)
    }

    fn blocks_banding(&self, blocker: ObjectId) -> bool {
        let group: BTreeSet<u64> = self.blocking(blocker).iter().map(|a| a.get()).collect();
        self.group_bands(&group)
    }
}

impl DamageState for Fight {
    fn deal_combat_damage(&mut self, damage: &[CombatDamage]) {
        self.dealt.extend_from_slice(damage);
    }
}

impl Transactional for Fight {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(P1)
    }

    fn carry_durable(restored: Fight, _before: &Fight, _after: &Fight) -> Fight {
        restored
    }
}

type DamageProc =
    Box<dyn Fn(&mut Fight, &mut ChoiceContext<'_>) -> Result<DamageOutcome, Interrupt>>;

/// One combat damage step (`DamageStep::Only`) as a choice procedure.
fn damage_procedure() -> DamageProc {
    Box::new(|state, ctx| {
        let mut txn = Transactions::new(state.clone());
        let start = begin_damage(txn.state());
        let out = combat_damage_step(&mut txn, ctx, &start, DamageStep::Only)?;
        *state = txn.state().clone();
        Ok(out)
    })
}

/// The first pending request of the damage step: (chooser, CR reason, recipients).
fn first_division(
    f: Fight,
) -> (
    PlayerId,
    String,
    Vec<ChoiceTarget>,
    ChoiceSession<Fight, DamageOutcome, DamageProc>,
) {
    let s = ChoiceSession::start(f, damage_procedure()).expect("the damage step starts");
    let (chooser, cr, recipients) = match s.status() {
        Status::Pending(p) => {
            let recipients = match &p.payload {
                ChoicePayload::DivideValue { recipients, .. } => {
                    recipients.iter().map(|(t, _)| *t).collect()
                }
                other => panic!("expected DIVIDE_VALUE, got {other:?}"),
            };
            (p.chooser, p.reason.cr.clone(), recipients)
        }
        Status::Done { .. } => panic!("expected a division request"),
    };
    (chooser, cr, recipients, s)
}

fn submit_division(
    mut s: ChoiceSession<Fight, DamageOutcome, DamageProc>,
    parts: &[(u64, u64)],
) -> Vec<CombatDamage> {
    let id = match s.status() {
        Status::Pending(p) => p.request_id,
        Status::Done { .. } => panic!("nothing pending"),
    };
    let assignments = parts
        .iter()
        .map(|&(o, a)| (ChoiceTarget::Object(oid(o)), a))
        .collect();
    s.submit(id, ChoiceResponse::SubmitDivision { assignments })
        .expect("a valid division");
    match s.status() {
        Status::Done { output, .. } => output.dealt.clone(),
        Status::Pending(p) => panic!("unexpected further request {:?}", p.choice_type),
    }
}

fn dmg(source: u64, target: u64, amount: u64) -> CombatDamage {
    CombatDamage {
        source: oid(source),
        target: DamageTarget::Object(oid(target)),
        amount,
    }
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.22j, 702.22k, 702.22m, 510.1c, 510.1d): BANDING expands to
/// the pinned DAMAGE_ASSIGNMENT node; driven through the real combat damage step with a host
/// that derives `banding_chooser` / `blocks_banding` from those nodes: an attacker blocked by a
/// banding creature has its damage divided by the defending player among its blockers only; a
/// blocker blocking a banding attacker has its damage divided by the active player; without
/// banding, the creature's controller divides. Nothing is asserted about lethal-damage floors
/// under banding (decision D-A).
#[test]
fn req_dsl_014_banding_moves_the_damage_division_choice() {
    // CR 702.22a, CR 702.22j, CR 702.22k, CR 510.1c, CR 510.1d
    let st = single_static(&expand(&bare("BANDING")));
    assert_eq!(
        st["effects"],
        json!([rule_json(
            "DAMAGE_ASSIGNMENT",
            json!({"objects": s(), "assignment": "BANDING"})
        )])
    );
    let black = json!({"pred": "HAS_COLOR", "value": {"name": "black"}});
    let e = expand(&inst(
        "a1",
        "BANDING",
        Some(json!({"bandsWithOther": black.clone()})),
    ));
    let text = String::from_utf8(
        canonicalize(&serde_json::to_vec(&black).expect("json")).expect("canonical"),
    )
    .expect("utf8");
    assert_eq!(
        single_static(&e)["effects"],
        json!([rule_json(
            "DAMAGE_ASSIGNMENT",
            json!({"objects": s(), "assignment": "BANDS_WITH_OTHER", "quality": text})
        )]),
        "the quality is its RFC 8785 canonical JSON text"
    );

    // CR 702.22j: P1's 4-power attacker blocked by a banding blocker and a plain blocker: the
    // defending player divides among the blockers only, even with trample (#69 D5).
    let mut f = Fight::new(
        vec![
            Obj::creature(1, P1, 4, 4),
            Obj::creature(10, P2, 1, 3).kw(&["BANDING"]),
            Obj::creature(11, P2, 1, 3),
        ],
        &[1],
        &[(1, &[10, 11])],
    );
    assert_eq!(f.banding_chooser(oid(1)), Some(P2));
    f.trample.insert(1);
    let (chooser, cr, recipients, s) = first_division(f.clone());
    assert_eq!(chooser, P2, "702.22j: the defending player chooses");
    assert_eq!(cr, "CR 702.22j");
    assert_eq!(
        recipients,
        vec![ChoiceTarget::Object(oid(10)), ChoiceTarget::Object(oid(11))],
        "among its blockers only"
    );
    let dealt = submit_division(s, &[(10, 0), (11, 4)]);
    assert!(dealt.contains(&dmg(1, 11, 4)), "{dealt:?}");
    assert!(
        !dealt
            .iter()
            .any(|d| d.source == oid(1) && d.target == DamageTarget::Player(P2)),
        "nothing to the player"
    );
    // The same division with damage to the player is not a legal assignment.
    let to_player: BTreeMap<ObjectId, Vec<(DamageTarget, u64)>> = [(
        oid(1),
        vec![
            (DamageTarget::Object(oid(10)), 3),
            (DamageTarget::Object(oid(11)), 0),
            (DamageTarget::Player(P2), 1),
        ],
    )]
    .into_iter()
    .collect();
    assert_eq!(
        check_assignment(&f, &to_player),
        Err(DamageIllegal::BadRecipientOrTotal(oid(1)))
    );

    // CR 510.1c: the same block without banding: the attacker's controller divides.
    let f = Fight::new(
        vec![
            Obj::creature(1, P1, 4, 4),
            Obj::creature(10, P2, 1, 3),
            Obj::creature(11, P2, 1, 3),
        ],
        &[1],
        &[(1, &[10, 11])],
    );
    assert_eq!(f.banding_chooser(oid(1)), None);
    let (chooser, cr, _, s) = first_division(f);
    assert_eq!(chooser, P1, "510.1c: the active player");
    assert_eq!(cr, "CR 510.1c");
    let dealt = submit_division(s, &[(10, 3), (11, 1)]);
    assert!(dealt.contains(&dmg(1, 10, 3)) && dealt.contains(&dmg(1, 11, 1)));

    // CR 702.22k: P2's blocker blocks a banding attacker and a plain attacker: the active
    // player divides its damage.
    let f = Fight::new(
        vec![
            Obj::creature(1, P1, 1, 1).kw(&["BANDING"]),
            Obj::creature(2, P1, 1, 1),
            Obj::creature(10, P2, 3, 5),
        ],
        &[1, 2],
        &[(1, &[10]), (2, &[10])],
    );
    assert!(f.blocks_banding(oid(10)));
    let (chooser, cr, recipients, s) = first_division(f);
    assert_eq!(chooser, P1, "702.22k: the active player chooses");
    assert_eq!(cr, "CR 702.22k");
    assert_eq!(
        recipients,
        vec![ChoiceTarget::Object(oid(1)), ChoiceTarget::Object(oid(2))]
    );
    let dealt = submit_division(s, &[(1, 0), (2, 3)]);
    assert!(dealt.contains(&dmg(10, 2, 3)), "{dealt:?}");

    // CR 510.1d: without banding the blocker's controller divides.
    let f = Fight::new(
        vec![
            Obj::creature(1, P1, 1, 1),
            Obj::creature(2, P1, 1, 1),
            Obj::creature(10, P2, 3, 5),
        ],
        &[1, 2],
        &[(1, &[10]), (2, &[10])],
    );
    assert!(!f.blocks_banding(oid(10)));
    let (chooser, cr, _, _) = first_division(f);
    assert_eq!(chooser, P2, "510.1d: the defending player");
    assert_eq!(cr, "CR 510.1d");

    // CR 702.22j "bands with other [quality]": a black creature with "bands with other black"
    // plus another black blocker moves the choice; with a green partner it does not.
    let bwo = |partner: &str| {
        Fight::new(
            vec![
                Obj::creature(1, P1, 4, 4),
                Obj::creature(10, P2, 1, 3)
                    .color("black")
                    .kwp("BANDING", json!({"bandsWithOther": black.clone()})),
                Obj::creature(11, P2, 1, 3).color(partner),
            ],
            &[1],
            &[(1, &[10, 11])],
        )
    };
    let (chooser, cr, _, _) = first_division(bwo("black"));
    assert_eq!((chooser, cr.as_str()), (P2, "CR 702.22j"));
    let (chooser, cr, _, _) = first_division(bwo("green"));
    assert_eq!((chooser, cr.as_str()), (P1, "CR 510.1c"));
    // GAP: band declaration (CR 508.1e, 702.22c-f) and band members becoming blocked together
    // (CR 702.22h-i) are not modelled (decision D-B; DECISIONS #71 seam gap 6): no test.
}

/// REQ-DSL-014 (CR 702.22m): two equal BANDING instances add one node; "bands with other"
/// instances with different qualities both add; plain banding and "bands with other" differ.
#[test]
fn req_dsl_014_banding_instances_are_redundant() {
    // CR 702.22m
    let r = reg();
    let one = r
        .expand_all(&[inst("a1", "BANDING", None)])
        .expect("expands");
    let two = r
        .expand_all(&[inst("a1", "BANDING", None), inst("a2", "BANDING", None)])
        .expect("expands");
    assert_eq!(one, two, "equal instances are redundant");
    assert_eq!(two.rules().len(), 1);
    let q = |c: &str| json!({"bandsWithOther": {"pred": "HAS_COLOR", "value": {"name": c}}});
    let same = r
        .expand_all(&[
            inst("a1", "BANDING", Some(q("black"))),
            inst("a2", "BANDING", Some(q("black"))),
        ])
        .expect("expands");
    assert_eq!(same.rules().len(), 1, "same kind of bands with other");
    let diff = r
        .expand_all(&[
            inst("a1", "BANDING", Some(q("black"))),
            inst("a2", "BANDING", Some(q("red"))),
        ])
        .expect("expands");
    assert_eq!(diff.rules().len(), 2, "different qualities both add");
    let mixed = r
        .expand_all(&[
            inst("a1", "BANDING", None),
            inst("a2", "BANDING", Some(q("red"))),
        ])
        .expect("expands");
    assert_eq!(mixed.rules().len(), 2);
}

// =============================================================================================
// 2. One behavioural test per macro: triggered keywords
// =============================================================================================

/// The single TRIGGERED abilities of an expansion, normalised (support `normalize_pt`).
fn trig(e: &Expansion) -> Vec<Value> {
    assert_eq!(
        e.triggered().len(),
        e.abilities.len(),
        "every ability is TRIGGERED"
    );
    triggered_json(e).iter().map(normalize_pt).collect()
}

fn ev(kind: &str, extra: &[(&str, Value)]) -> Value {
    let mut m = Map::new();
    m.insert("kind".to_owned(), json!(kind));
    for (k, v) in extra {
        m.insert((*k).to_owned(), v.clone());
    }
    Value::Object(m)
}

/// The value expression at `effect[0].effects[0].modification.power`.
fn pump_power(ability: &Value) -> Value {
    ability["effect"][0]["effects"][0]["modification"]["power"].clone()
}

const NS: [i64; 3] = [1, 2, 7];

/// The pinned rampage bonus X for `n`.
fn rampage_x(n: i64) -> Value {
    json!({"MATH": {"op": "MUL", "lhs": {"LITERAL": n}, "rhs": {"MATH": {"op": "MAX",
        "lhs": {"MATH": {"op": "SUB",
            "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                {"pred": "IS_CREATURE"},
                {"pred": "BLOCKING"},
                {"pred": "SAME_AS", "ref": "BOUND", "var": "$rampageBlockers"}
            ]}},
            "rhs": {"LITERAL": 1}}},
        "rhs": {"LITERAL": 0}}}}})
}

/// REQ-DSL-014 (CR 702.23a, 702.23b, 509.3c): "Whenever this creature becomes blocked, it gets
/// +N/+N until end of turn for each creature blocking it beyond the first." One trigger per
/// "becomes blocked" batch; the bonus, evaluated by the real interpreter, is N times the
/// blockers beyond the first (N times 0 for a single blocker), counting only bound blockers.
#[test]
fn req_dsl_014_rampage_bonus_per_blocker_beyond_the_first() {
    // CR 702.23a, CR 702.23b, CR 509.3c
    for n in NS {
        let e = expand(&with_n("RAMPAGE", n));
        let want = triggered(
            "a1.k0",
            ev(
                "BECOMES_BLOCKED",
                &[
                    ("subject", s()),
                    ("bind", json!({"by": "$rampageBlockers"})),
                    ("batch", json!("ONE_OR_MORE")),
                ],
            ),
            &[],
            json!([pump(s(), rampage_x(n), rampage_x(n))]),
        );
        assert_eq!(trig(&e), vec![normalize_pt(&want)], "RAMPAGE {n}");
        let x = pump_power(&trig(&e)[0]);
        let b = Board::new(vec![
            Obj::creature(1, P1, 3, 3)
                .kwp("RAMPAGE", json!({"n": n}))
                .attacking(),
            Obj::creature(10, P2, 1, 1).blocking(),
            Obj::creature(11, P2, 1, 1).blocking(),
            Obj::creature(12, P2, 1, 1).blocking(),
            // Another attacker's blocker: blocking, but not bound by this trigger.
            Obj::creature(13, P2, 1, 1).blocking(),
        ]);
        let bonus = |blockers: &[u64]| {
            let mut c = b.ctx(1);
            c.bindings.insert(
                "$rampageBlockers".to_owned(),
                blockers.iter().map(|&o| robj(o)).collect(),
            );
            b.value_in(&x, &c)
        };
        assert_eq!(bonus(&[10]), 0, "one blocker: N times 0");
        assert_eq!(bonus(&[10, 11]), n, "two blockers");
        assert_eq!(bonus(&[10, 11, 12]), 2 * n, "three blockers");
        // GAP: DECISIONS #71 seam gap 2: `triggers::detect` binds only the first event's
        // blocker of a ONE_OR_MORE batch today, so in the engine the bonus counts at most one
        // blocker; the expression itself (above) is right once all are bound.
    }
    // GAP: the "read once on resolution" half of CR 702.23b is the continuous-effect
    // executor's (the bonus is a value inside MODIFY_PT); no public seam here creates the
    // effect from a resolving trigger, so only the shape (one ONE_OR_MORE trigger, the value in
    // the pump) is pinned.
}

/// REQ-DSL-014 (CR 702.25a, 509.3d, 509.3f): "Whenever this creature becomes blocked by a
/// creature without flanking, the blocking creature gets -1/-1 until end of turn": batch EACH
/// (once per blocker), the `by` filter excludes a blocker with flanking (real interpreter), the
/// pump hits the bound blocker.
#[test]
fn req_dsl_014_flanking_shrinks_each_blocker_without_flanking() {
    // CR 702.25a, CR 509.3d, CR 509.3f
    let e = expand(&bare("FLANKING"));
    let blocker = json!({"ref": "BOUND", "var": "$flankingBlocker"});
    let want = triggered(
        "a1.k0",
        ev(
            "BECOMES_BLOCKED",
            &[
                ("subject", s()),
                (
                    "filters",
                    json!({"by": {"op": "NOT", "condition": hk("FLANKING")}}),
                ),
                ("bind", json!({"by": "$flankingBlocker"})),
                ("batch", json!("EACH")),
            ],
        ),
        &[],
        json!([pump(blocker.clone(), json!(-1), json!(-1))]),
    );
    assert_eq!(trig(&e), vec![normalize_pt(&want)]);
    let t = &trig(&e)[0];
    let filter = &t["trigger"]["event"]["filters"]["by"];
    let b = Board::new(vec![
        Obj::creature(1, P1, 2, 2).kw(&["FLANKING"]).attacking(),
        Obj::creature(10, P2, 2, 2).blocking(),
        Obj::creature(11, P2, 2, 2).kw(&["FLANKING"]).blocking(),
    ]);
    assert!(
        b.pred_in(filter, 10, &b.ctx(1)),
        "a blocker without flanking"
    );
    assert!(!b.pred_in(filter, 11, &b.ctx(1)), "a blocker with flanking");
    // The pump's affected set is the bound blocker, not the flanking creature.
    let mut c = b.ctx(1);
    c.bindings
        .insert("$flankingBlocker".to_owned(), vec![robj(10)]);
    let affected = &t["effect"][0]["effects"][0]["affected"];
    assert!(b.selects_in(affected, 10, &c));
    assert!(!b.selects_in(affected, 1, &c));
}

/// REQ-DSL-014 (CR 702.45a, 509.3a, 509.3c): "Whenever this creature blocks or becomes
/// blocked, it gets +N/+N until end of turn": one ability on BLOCKS and one on
/// BECOMES_BLOCKED, each ONE_OR_MORE (once per combat), each pumping itself by N.
#[test]
fn req_dsl_014_bushido_pumps_on_blocks_and_becomes_blocked() {
    // CR 702.45a, CR 509.3a, CR 509.3c
    for n in NS {
        let e = expand(&with_n("BUSHIDO", n));
        let ability = |id: &str, kind: &str| {
            normalize_pt(&triggered(
                id,
                ev(kind, &[("subject", s()), ("batch", json!("ONE_OR_MORE"))]),
                &[],
                json!([pump(s(), json!(n), json!(n))]),
            ))
        };
        assert_eq!(
            trig(&e),
            vec![
                ability("a1.k0", "BLOCKS"),
                ability("a1.k1", "BECOMES_BLOCKED")
            ],
            "BUSHIDO {n}"
        );
        for t in trig(&e) {
            assert_eq!(pump_power(&t), json!(n));
        }
    }
}

/// REQ-DSL-014 (CR 702.83a, 702.83b): "Whenever a creature you control attacks alone, that
/// creature gets +1/+1 until end of turn." The subject selects a creature its controller
/// controls (real interpreter), and the pump hits the bound attacker, not the exalted
/// permanent.
#[test]
fn req_dsl_014_exalted_pumps_the_lone_attacker() {
    // CR 702.83a, CR 702.83b
    let e = expand(&bare("EXALTED"));
    let subject = json!({"op": "AND", "conditions": [
        {"pred": "IS_CREATURE"},
        {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}
    ]});
    let lone = json!({"ref": "BOUND", "var": "$exaltedAttacker"});
    let want = triggered(
        "a1.k0",
        ev(
            "ATTACKS_ALONE",
            &[
                ("subject", subject.clone()),
                ("bind", json!({"object": "$exaltedAttacker"})),
            ],
        ),
        &[],
        json!([pump(lone.clone(), json!(1), json!(1))]),
    );
    assert_eq!(trig(&e), vec![normalize_pt(&want)]);
    let b = Board::new(vec![
        // The exalted permanent is a P1 creature (it need not attack).
        Obj::creature(1, P1, 1, 1).kw(&["EXALTED"]),
        Obj::creature(2, P1, 2, 2).attacking(),
        Obj::creature(10, P2, 2, 2).attacking(),
        Obj::land(20, P1, &[], &[]),
    ]);
    assert!(b.selects(&subject, 2, 1), "another creature you control");
    assert!(b.selects(&subject, 1, 1), "the exalted creature itself");
    assert!(!b.selects(&subject, 10, 1), "an opponent's creature");
    assert!(!b.selects(&subject, 20, 1), "not a creature");
    let mut c = b.ctx(1);
    c.bindings
        .insert("$exaltedAttacker".to_owned(), vec![robj(2)]);
    let affected = &trig(&e)[0]["effect"][0]["effects"][0]["affected"];
    assert!(b.selects_in(affected, 2, &c));
    assert!(!b.selects_in(affected, 1, &c), "not the exalted permanent");
}

/// REQ-DSL-014 (CR 702.130a, 509.3c): "Whenever this creature becomes blocked, defending
/// player loses N life": once per batch; the player is the defending player (real
/// interpreter) and the amount N.
#[test]
fn req_dsl_014_afflict_defending_player_loses_n() {
    // CR 702.130a, CR 509.3c
    for n in NS {
        let e = expand(&with_n("AFFLICT", n));
        let want = triggered(
            "a1.k0",
            ev(
                "BECOMES_BLOCKED",
                &[("subject", s()), ("batch", json!("ONE_OR_MORE"))],
            ),
            &[],
            json!([{"op": "LOSE_LIFE", "player": {"ref": "DEFENDING_PLAYER"},
                    "amount": {"LITERAL": n}}]),
        );
        assert_eq!(trig(&e), vec![want], "AFFLICT {n}");
        let t = &trig(&e)[0];
        let b = Board::new(vec![
            Obj::creature(1, P1, 2, 2)
                .kwp("AFFLICT", json!({"n": n}))
                .attacking(),
            Obj::creature(10, P2, 2, 2).blocking(),
        ]);
        assert_eq!(
            b.players_in(&t["effect"][0]["player"], &b.ctx(1)),
            vec![P2],
            "the defending player, not the controller"
        );
        assert_eq!(b.value_in(&t["effect"][0]["amount"], &b.ctx(1)), n);
    }
}

/// The pinned provoke target selector.
fn provoke_target() -> Value {
    json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"},
        {"pred": "CONTROLLED_BY", "player": {"ref": "DEFENDING_PLAYER"}}
    ]})
}

/// REQ-DSL-014, REQ-TURN-002 (CR 702.39a, 509.1c): "Whenever this creature attacks, you may have
/// target creature defending player controls untap and block this creature this combat if
/// able." Optional; the target selector selects only the defending player's creatures; the
/// resolved BLOCK_REQUIREMENT, registered with its target bound, makes the block solver demand
/// that the target block the provoker if able.
#[test]
fn req_dsl_014_provoke_untaps_target_which_must_block() {
    // CR 702.39a, CR 509.1c, CR 508.2a
    let e = expand(&bare("PROVOKE"));
    let want = triggered(
        "a1.k0",
        ev("ATTACKS", &[("subject", s())]),
        &[
            ("optional", json!(true)),
            (
                "targets",
                json!([{"slot": 0, "min": 1, "max": 1, "selector": provoke_target()}]),
            ),
        ],
        json!([
            {"op": "CREATE_CONTINUOUS_EFFECT",
             "effects": [{"type": "RULE", "kind": "BLOCK_REQUIREMENT", "blockers": t0(), "attackers": s()}],
             "duration": {"kind": "UNTIL_END_OF_COMBAT"}},
            {"op": "TAP_OR_UNTAP", "objects": t0(), "action": "UNTAP"}
        ]),
    );
    assert_eq!(trig(&e), vec![want]);
    let objs = |provoker_flies: bool| {
        let mut p = Obj::creature(1, P1, 2, 2).kw(&["PROVOKE"]).attacking();
        if provoker_flies {
            p = p.kw(&["FLYING"]);
        }
        vec![
            p,
            Obj::creature(2, P1, 2, 2).attacking(),
            Obj::creature(10, P2, 2, 2),
            Obj::creature(11, P2, 2, 2),
        ]
    };
    let b = Board::new(objs(false));
    assert!(
        b.selects(&provoke_target(), 10, 1),
        "a defending player's creature"
    );
    assert!(
        !b.selects(&provoke_target(), 2, 1),
        "the provoker's controller's creature"
    );
    // The resolved RULE part, with T0 bound to creature 10 (DECISIONS #71 seam gap 4: the
    // registering step binds the target and applies it to the defending player).
    let rule = &trig(&e)[0]["effect"][0]["effects"][0];
    let mut m = RuleModification::new(RuleKind::BlockRequirement);
    for (k, v) in rule.as_object().expect("an object") {
        if k != "type" && k != "kind" {
            m.params.insert(k.clone(), v.clone());
        }
    }
    let provoked = |flies: bool| Blocks {
        b: Board::with_extra(
            objs(flies),
            vec![ExtraRule {
                source: 1,
                modification: m.clone(),
                targets: vec![Some(robj(10))],
            }],
        ),
        attackers: vec![1, 2],
    };
    let h = provoked(false);
    assert!(
        matches!(
            check_block_declaration(&h, &bd(&[])),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
        ),
        "the target must block the provoker"
    );
    assert!(
        check_block_declaration(&h, &bd(&[(10, &[2])])).is_err(),
        "blocking another attacker does not obey it"
    );
    assert_eq!(check_block_declaration(&h, &bd(&[(10, &[1])])), Ok(1));
    assert_eq!(
        check_block_declaration(&h, &bd(&[(10, &[1]), (11, &[2])])),
        Ok(1),
        "the other creature is free"
    );
    // "If able": a flying provoker the target can't block imposes nothing (CR 509.1c).
    let h = provoked(true);
    assert_eq!(check_block_declaration(&h, &bd(&[])), Ok(0));
    // GAP: executing TAP_OR_UNTAP and the optional "you may" choice on resolution belong to the
    // instruction executor and the trigger resolution, which no public seam here drives.
}

/// The pinned mentor target selector.
fn mentor_target() -> Value {
    json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"},
        {"pred": "ATTACKING"},
        {"pred": "POWER", "cmp": "LT", "value": {"ATTR": {"ref": "SELF", "attr": "POWER"}}}
    ]})
}

fn plus_one_counter(objects: Value) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": objects, "kind": "+1/+1", "count": {"LITERAL": 1}})
}

/// REQ-DSL-014 (CR 702.134a, 508.2a): "Whenever this creature attacks, put a +1/+1 counter on
/// target attacking creature with lesser power." The target selector (real interpreter) takes
/// attacking creatures with power strictly less than the mentor's.
#[test]
fn req_dsl_014_mentor_counter_on_attacker_with_lesser_power() {
    // CR 702.134a, CR 508.2a
    let e = expand(&bare("MENTOR"));
    let want = triggered(
        "a1.k0",
        ev("ATTACKS", &[("subject", s())]),
        &[(
            "targets",
            json!([{"slot": 0, "min": 1, "max": 1, "selector": mentor_target()}]),
        )],
        json!([plus_one_counter(t0())]),
    );
    assert_eq!(trig(&e), vec![want]);
    let b = Board::new(vec![
        Obj::creature(1, P1, 3, 3).kw(&["MENTOR"]).attacking(),
        Obj::creature(2, P1, 2, 2).attacking(),
        Obj::creature(3, P1, 3, 1).attacking(),
        Obj::creature(4, P1, 1, 1),
        Obj::creature(5, P1, 0, 4).attacking(),
    ]);
    assert!(b.selects(&mentor_target(), 2, 1), "power 2 < 3");
    assert!(b.selects(&mentor_target(), 5, 1), "power 0 < 3");
    assert!(
        !b.selects(&mentor_target(), 3, 1),
        "power 3 is not less (not 'or equal')"
    );
    assert!(!b.selects(&mentor_target(), 4, 1), "not attacking");
    assert!(!b.selects(&mentor_target(), 1, 1), "the mentor itself");
}

/// The pinned training subject.
fn training_subject() -> Value {
    json!({"op": "AND", "conditions": [
        {"pred": "SAME_AS", "ref": "SELF"},
        {"pred": "COMPARE", "cmp": "GE",
         "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
             {"pred": "IS_CREATURE"},
             {"pred": "ATTACKING"},
             {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}},
             {"pred": "POWER", "cmp": "GT", "value": {"ATTR": {"ref": "SELF", "attr": "POWER"}}}
         ]}},
         "rhs": {"LITERAL": 1}}
    ]})
}

/// REQ-DSL-014 (CR 702.149a, 508.2a): "Whenever this creature and at least one other creature
/// with power greater than this creature's power attack, put a +1/+1 counter on this creature."
/// The subject (real interpreter) holds only with another attacking creature of strictly
/// greater power.
#[test]
fn req_dsl_014_training_counter_when_attacking_with_greater_power() {
    // CR 702.149a, CR 508.2a
    let e = expand(&bare("TRAINING"));
    let want = triggered(
        "a1.k0",
        ev("ATTACKS", &[("subject", training_subject())]),
        &[],
        json!([plus_one_counter(s())]),
    );
    assert_eq!(trig(&e), vec![want]);
    let trains = |other: Option<Obj>| {
        let mut objs = vec![Obj::creature(1, P1, 2, 2).kw(&["TRAINING"]).attacking()];
        objs.extend(other);
        Board::new(objs).selects(&training_subject(), 1, 1)
    };
    assert!(
        trains(Some(Obj::creature(2, P1, 3, 3).attacking())),
        "with a greater attacker"
    );
    assert!(
        !trains(Some(Obj::creature(2, P1, 2, 2).attacking())),
        "equal power is not greater"
    );
    assert!(!trains(None), "attacking alone");
    assert!(
        !trains(Some(Obj::creature(2, P1, 5, 5))),
        "the greater creature does not attack"
    );
    let b = Board::new(vec![
        Obj::creature(1, P1, 2, 2).kw(&["TRAINING"]).attacking(),
        Obj::creature(2, P1, 3, 3).attacking(),
    ]);
    assert!(!b.selects(&training_subject(), 2, 1), "only this creature");
}

/// REQ-DSL-014 (SRS 14.7): every combat TRIGGERED ability round-trips through the DSL encode /
/// decode with a stable canonical JSON, and its ability id is "<instance id>.k<N>".
#[test]
fn req_dsl_014_triggered_abilities_round_trip_with_ids() {
    let cases: Vec<(&str, Option<Value>, usize)> = vec![
        ("RAMPAGE", Some(json!({"n": 2})), 1),
        ("FLANKING", None, 1),
        ("BUSHIDO", Some(json!({"n": 7})), 2),
        ("EXALTED", None, 1),
        ("AFFLICT", Some(json!({"n": 1})), 1),
        ("PROVOKE", None, 1),
        ("MENTOR", None, 1),
        ("TRAINING", None, 1),
    ];
    for (k, p, count) in cases {
        for id in ["a1", "x9", "abl_3"] {
            let e = expand(&inst(id, k, p.clone()));
            assert_eq!(e.triggered().len(), count, "{k}");
            for (i, a) in e.abilities.iter().enumerate() {
                let AbilityAST::Triggered(t) = a else {
                    panic!("{k}: not TRIGGERED: {a:?}");
                };
                assert_eq!(t.base.ability_id, format!("{id}.k{i}"), "{k}");
                let bytes = to_canonical_vec(a).expect("encodes");
                let back: AbilityAST = serde_json::from_slice(&bytes).expect("decodes");
                assert_eq!(&back, a, "{k}: decode(encode(a)) = a");
                assert_eq!(to_canonical_vec(&back).expect("re-encodes"), bytes, "{k}");
                assert_eq!(
                    canonicalize(&bytes).expect("canonical"),
                    bytes,
                    "{k}: already canonical"
                );
            }
        }
    }
    // The STATIC evasion and banding abilities round-trip too.
    for k in [
        "SHADOW",
        "HORSEMANSHIP",
        "FEAR",
        "INTIMIDATE",
        "SKULK",
        "BANDING",
    ] {
        let e = expand(&bare(k));
        for a in &e.abilities {
            let bytes = to_canonical_vec(a).expect("encodes");
            let back: AbilityAST = serde_json::from_slice(&bytes).expect("decodes");
            assert_eq!(&back, a, "{k}");
        }
    }
}

// =============================================================================================
// 3. Parameters (R12)
// =============================================================================================

fn err_of(keyword: &str, params: Option<Value>) -> KeywordError {
    match reg().expand(&inst("a1", keyword, params.clone())) {
        Err(e) => e,
        Ok(x) => panic!("{keyword} {params:?} should fail, expanded to {x:?}"),
    }
}

fn is_bad(e: &KeywordError, keyword: &str, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { keyword: k, param: p, .. } if k == keyword && p == param)
}

/// REQ-DSL-014 (R12): a missing required `n` / `types` is `MissingParam`.
#[test]
fn req_dsl_014_missing_required_params() {
    for k in ["RAMPAGE", "BUSHIDO", "AFFLICT"] {
        let want = KeywordError::MissingParam {
            keyword: k.to_owned(),
            param: "n".to_owned(),
        };
        assert_eq!(err_of(k, None), want, "{k}: absent params");
        assert_eq!(err_of(k, Some(json!({}))), want, "{k}: empty params");
    }
    assert_eq!(
        err_of("LANDWALK", None),
        KeywordError::MissingParam {
            keyword: "LANDWALK".to_owned(),
            param: "types".to_owned()
        }
    );
}

/// REQ-DSL-014 (R12): `n` = 0, negative, a string, a float, null, a bool, an array, an object
/// or 2^53 is `BadParam`; 1 and 2^53 - 1 are accepted.
#[test]
fn req_dsl_014_bad_n_is_bad_param() {
    let float: Value = serde_json::from_str("1.5").expect("json");
    let whole_float: Value = serde_json::from_str("2.0").expect("json");
    let bad = vec![
        json!(0),
        json!(-1),
        json!(-7),
        json!("2"),
        float,
        whole_float,
        Value::Null,
        json!(true),
        json!([1]),
        json!({"LITERAL": 1}),
        json!(9_007_199_254_740_992_i64),
    ];
    for k in ["RAMPAGE", "BUSHIDO", "AFFLICT"] {
        for v in &bad {
            let e = err_of(k, Some(json!({ "n": v })));
            assert!(is_bad(&e, k, "n"), "{k} n = {v}: {e:?}");
        }
        for n in [1_i64, 64, 9_007_199_254_740_991] {
            assert!(
                reg().expand(&with_n(k, n)).is_ok(),
                "{k} n = {n} is accepted"
            );
        }
    }
}

/// REQ-DSL-014 (R12): `types` that is not a non-empty array of land words / descriptors, and
/// `bandsWithOther` that is not a selector, are `BadParam`.
#[test]
fn req_dsl_014_bad_types_and_quality_are_bad_param() {
    let bad_types = vec![
        Value::Null,
        json!([]),
        json!("Swamp"),
        json!(3),
        json!([""]),
        json!([1]),
        json!([null]),
        json!([{"kind": "COLOR", "value": "Swamp"}]),
        json!([{"kind": "SUBTYPE"}]),
        json!([{"kind": "SUBTYPE", "value": ""}]),
        json!([{"kind": "SUBTYPE", "value": "Swamp", "not": null}]),
        json!([{"kind": "SUBTYPE", "value": "Swamp", "not": "yes"}]),
        json!([{"kind": "SUBTYPE", "value": "Swamp", "extra": 1}]),
        json!([{"value": "Swamp"}]),
        json!(["Swamp", 2]),
    ];
    for v in bad_types {
        let e = err_of("LANDWALK", Some(json!({ "types": v })));
        assert!(is_bad(&e, "LANDWALK", "types"), "types = {v}: {e:?}");
    }
    for ok in [
        json!(["Swamp"]),
        json!([{"kind": "TYPE", "value": "Artifact"}]),
        json!([{"kind": "SUBTYPE", "value": "Swamp", "not": false}]),
    ] {
        assert!(
            reg()
                .expand(&inst("a1", "LANDWALK", Some(json!({ "types": ok }))))
                .is_ok(),
            "types = {ok} is accepted"
        );
    }
    for v in [
        Value::Null,
        json!(5),
        json!(true),
        json!([]),
        json!({"pred": "NO_SUCH"}),
    ] {
        let e = err_of("BANDING", Some(json!({ "bandsWithOther": v })));
        assert!(is_bad(&e, "BANDING", "bandsWithOther"), "{v}: {e:?}");
    }
}

/// REQ-DSL-014 (R12): any param on a no-param macro is `UnknownParam`; an undeclared param
/// next to a declared one is `UnknownParam`; unknown + missing => `UnknownParam` first; an
/// undeclared keyword is `UnknownKeyword`.
#[test]
fn req_dsl_014_unknown_params_and_keywords() {
    let no_param = [
        "EXALTED",
        "FEAR",
        "FLANKING",
        "HORSEMANSHIP",
        "INTIMIDATE",
        "MENTOR",
        "PROVOKE",
        "SHADOW",
        "SKULK",
        "TRAINING",
    ];
    for k in no_param {
        for p in ["n", "types", "bandsWithOther", "x"] {
            assert_eq!(
                err_of(k, Some(json!({ p: 1 }))),
                KeywordError::UnknownParam {
                    keyword: k.to_owned(),
                    param: p.to_owned()
                },
                "{k} with {p}"
            );
        }
        assert!(
            reg().expand(&inst("a1", k, Some(json!({})))).is_ok(),
            "{k} {{}}"
        );
    }
    assert_eq!(
        err_of("RAMPAGE", Some(json!({"n": 1, "x": 2}))),
        KeywordError::UnknownParam {
            keyword: "RAMPAGE".to_owned(),
            param: "x".to_owned()
        }
    );
    assert_eq!(
        err_of("BANDING", Some(json!({"n": 1}))),
        KeywordError::UnknownParam {
            keyword: "BANDING".to_owned(),
            param: "n".to_owned()
        }
    );
    // Unknown and missing together: UnknownParam first.
    assert_eq!(
        err_of("LANDWALK", Some(json!({"n": 1}))),
        KeywordError::UnknownParam {
            keyword: "LANDWALK".to_owned(),
            param: "n".to_owned()
        }
    );
    assert_eq!(
        err_of("BUSHIDO", Some(json!({"types": ["Swamp"]}))),
        KeywordError::UnknownParam {
            keyword: "BUSHIDO".to_owned(),
            param: "types".to_owned()
        }
    );
    for k in ["NOT_A_KEYWORD", "shadow", "", "LANDWALK_"] {
        assert_eq!(
            err_of(k, None),
            KeywordError::UnknownKeyword(k.to_owned()),
            "{k:?}"
        );
    }
    assert!(matches!(
        reg().expand_all(&[bare("SHADOW"), bare("NOT_A_KEYWORD")]),
        Err(KeywordError::UnknownKeyword(_))
    ));
}

// =============================================================================================
// 4. Multiplicity (CR 702.13c, 702.14 ..., 113.2c)
// =============================================================================================

/// REQ-DSL-014 (CR 702.28c, 702.31c, 702.36c, 702.13c, 702.118c, 702.22m): equal instances of
/// the Redundant evasion macros add nothing; landwalk with different `types` keeps both.
#[test]
fn req_dsl_014_redundant_evasion_instances_dedupe() {
    // CR 702.28c, CR 702.31c, CR 702.36c, CR 702.13c, CR 702.118c, CR 702.22m
    let r = reg();
    for k in [
        "SHADOW",
        "HORSEMANSHIP",
        "FEAR",
        "INTIMIDATE",
        "SKULK",
        "BANDING",
    ] {
        assert_eq!(
            r.get(k).map(|m| m.multiplicity),
            Some(Multiplicity::Redundant),
            "{k}"
        );
        let one = r.expand_all(&[inst("a1", k, None)]).expect("expands");
        let two = r
            .expand_all(&[inst("a1", k, None), inst("a2", k, None)])
            .expect("expands");
        let three = r
            .expand_all(&[
                inst("a1", k, None),
                inst("a2", k, Some(json!({}))),
                inst("a3", k, None),
            ])
            .expect("expands");
        assert_eq!(one, two, "{k}: two instances");
        assert_eq!(one, three, "{k}: absent and empty params are the same");
    }
    let lw = |id: &str, t: Value| inst(id, "LANDWALK", Some(t));
    assert_eq!(
        r.get("LANDWALK").map(|m| m.multiplicity),
        Some(Multiplicity::Redundant)
    );
    let one = r.expand_all(&[lw("a1", snow_swamp())]).expect("expands");
    let same = r
        .expand_all(&[lw("a1", snow_swamp()), lw("a2", snow_swamp())])
        .expect("expands");
    assert_eq!(one, same, "equal landwalk types");
    let diff = r
        .expand_all(&[
            lw("a1", snow_swamp()),
            lw("a2", json!({"types": ["Island"]})),
        ])
        .expect("expands");
    assert_eq!(diff.rules().len(), 2, "different landwalks both add");
    // A Redundant evasion keyword next to its own: the merged facts are unchanged.
    assert_eq!(one.facts, Expansion::default().facts);
}

/// REQ-DSL-014 (CR 702.23c, 702.25b, 702.39b, 702.45b, 702.83b, 702.130b, 702.134b, 702.149b,
/// 113.2c): two instances of a triggered combat keyword give two abilities (each triggers
/// separately), even with equal params.
#[test]
fn req_dsl_014_independent_triggered_instances_stack() {
    // CR 702.23c, CR 702.25b, CR 702.39b, CR 702.45b, CR 702.83b, CR 702.130b, CR 702.134b,
    // CR 702.149b
    let r = reg();
    let cases: Vec<(&str, Option<Value>, usize)> = vec![
        ("RAMPAGE", Some(json!({"n": 1})), 1),
        ("FLANKING", None, 1),
        ("PROVOKE", None, 1),
        ("BUSHIDO", Some(json!({"n": 1})), 2),
        ("EXALTED", None, 1),
        ("AFFLICT", Some(json!({"n": 2})), 1),
        ("MENTOR", None, 1),
        ("TRAINING", None, 1),
    ];
    for (k, p, per) in cases {
        assert_eq!(
            r.get(k).map(|m| m.multiplicity),
            Some(Multiplicity::Independent),
            "{k}"
        );
        let two = r
            .expand_all(&[inst("a1", k, p.clone()), inst("a2", k, p.clone())])
            .expect("expands");
        assert_eq!(two.triggered().len(), 2 * per, "{k}: two instances");
        let ids: Vec<&str> = two
            .triggered()
            .iter()
            .map(|t| t.base.ability_id.as_str())
            .collect();
        let distinct: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            distinct.len(),
            ids.len(),
            "{k}: distinct ability ids {ids:?}"
        );
        let three = r
            .expand_all(&[
                inst("a1", k, p.clone()),
                inst("a2", k, p.clone()),
                inst("a3", k, p),
            ])
            .expect("expands");
        assert_eq!(three.triggered().len(), 3 * per, "{k}: three instances");
    }
    // Different N: both kept, each with its own amount.
    let two = r
        .expand_all(&[
            with_n("BUSHIDO", 1),
            inst("a2", "BUSHIDO", Some(json!({"n": 3}))),
        ])
        .expect("expands");
    let amounts: Vec<Option<i64>> = triggered_json(&two)
        .iter()
        .map(|t| pt_amount(&pump_power(t)))
        .collect();
    assert_eq!(amounts, vec![Some(1), Some(1), Some(3), Some(3)]);
}

// =============================================================================================
// 5. Properties (fixed seed, bounded)
// =============================================================================================

/// The amount N an `n` macro's expansion carries.
fn amount_of(k: &str, e: &Expansion) -> Vec<i64> {
    let t = triggered_json(e);
    match k {
        "AFFLICT" => vec![
            t[0]["effect"][0]["amount"]["LITERAL"]
                .as_i64()
                .expect("LITERAL"),
        ],
        "BUSHIDO" => t
            .iter()
            .map(|a| pt_amount(&pump_power(a)).expect("an integer pump"))
            .collect(),
        // RAMPAGE: the MUL's left operand.
        _ => vec![
            pump_power(&t[0])["MATH"]["lhs"]["LITERAL"]
                .as_i64()
                .expect("LITERAL"),
        ],
    }
}

/// REQ-DSL-014 (R3): for random n in 1..=64 the expansion is deterministic (equal values and
/// equal canonical JSON) and carries the amount n.
#[test]
fn req_dsl_014_prop_n_expansions_are_deterministic() {
    let mut rng = Rng(0x0071_C0DE_0000_0071);
    for _ in 0..300 {
        let n = 1 + rng.below(64) as i64;
        let k = ["RAMPAGE", "BUSHIDO", "AFFLICT"][rng.below(3) as usize];
        let a = expand(&with_n(k, n));
        let b = reg().expand(&with_n(k, n)).expect("expands");
        assert_eq!(a, b, "{k} {n}");
        let ja: Vec<Vec<u8>> = a
            .abilities
            .iter()
            .map(|x| to_canonical_vec(x).expect("enc"))
            .collect();
        let jb: Vec<Vec<u8>> = b
            .abilities
            .iter()
            .map(|x| to_canonical_vec(x).expect("enc"))
            .collect();
        assert_eq!(ja, jb, "{k} {n}: canonical JSON");
        for amount in amount_of(k, &a) {
            assert_eq!(amount, n, "{k}: amount = n");
        }
    }
}

const PKEYS: [&str; 8] = [
    "n",
    "types",
    "bandsWithOther",
    "kind",
    "value",
    "not",
    "pred",
    "x",
];

const PSTRINGS: [&str; 10] = [
    "SUBTYPE",
    "SUPERTYPE",
    "TYPE",
    "Swamp",
    "Snow",
    "",
    "HAS_COLOR",
    "\u{0}",
    "\u{FFFF}",
    "IS_CREATURE",
];

fn random_json(rng: &mut Rng, depth: u32) -> Value {
    let pick = if depth == 0 {
        rng.below(6)
    } else {
        rng.below(9)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(rng.next_u64() as i64),
        3 => {
            // A JSON float built from text (no float arithmetic in the test, R3).
            let text = format!("{}.{}e{}", rng.below(70), rng.below(100), rng.below(3));
            serde_json::from_str(&text).unwrap_or(Value::Null)
        }
        4 => json!(PSTRINGS[rng.below(PSTRINGS.len() as u64) as usize]),
        5 => json!(rng.below(70) as i64 - 3),
        6 | 7 => {
            let mut m = Map::new();
            for _ in 0..rng.below(4) {
                let k = PKEYS[rng.below(PKEYS.len() as u64) as usize];
                m.insert(k.to_owned(), random_json(rng, depth - 1));
            }
            Value::Object(m)
        }
        _ => Value::Array(
            (0..rng.below(4))
                .map(|_| random_json(rng, depth - 1))
                .collect(),
        ),
    }
}

/// REQ-DSL-014 (R12): random JSON params on every combat macro never panic, are deterministic
/// and every failure is a `KeywordError` naming the keyword (bounded run, fixed seed).
#[test]
fn req_dsl_014_prop_random_params_never_panic() {
    let r = reg();
    let mut rng = Rng(0x5EED_0071_FACE_B00C);
    let (mut ok, mut err) = (0u32, 0u32);
    for k in COMBAT {
        for _ in 0..300 {
            let mut m = Map::new();
            for _ in 0..rng.below(3) {
                let key = PKEYS[rng.below(4) as usize];
                m.insert(key.to_owned(), random_json(&mut rng, 4));
            }
            let i = inst("a1", k, Some(Value::Object(m)));
            let a = r.expand(&i);
            assert_eq!(a, r.expand(&i), "{k}: deterministic");
            match &a {
                Ok(_) => ok += 1,
                Err(
                    KeywordError::MissingParam { keyword, .. }
                    | KeywordError::UnknownParam { keyword, .. }
                    | KeywordError::BadParam { keyword, .. },
                ) => {
                    assert_eq!(keyword, k);
                    err += 1;
                }
                Err(e) => panic!("{k}: unexpected {e:?}"),
            }
            let _ = r.expand_all(&[i.clone(), bare("SHADOW"), i]);
        }
    }
    assert_eq!(ok + err, 300 * 15);
    assert!(
        ok > 0 && err > 0,
        "both outcomes occur ({ok} ok, {err} err)"
    );
}

/// One distinct instance of every combat macro (ids `p0`..`p14`).
fn one_of_each() -> Vec<fineprint_dsl::ability::KeywordInstanceAST> {
    COMBAT
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let p = match *k {
                "RAMPAGE" | "BUSHIDO" | "AFFLICT" => Some(json!({"n": 3})),
                "LANDWALK" => Some(snow_swamp()),
                _ => None,
            };
            inst(&format!("p{i}"), k, p)
        })
        .collect()
}

fn multiset(e: &Expansion) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = e
        .abilities
        .iter()
        .map(|a| to_canonical_vec(a).expect("enc"))
        .collect();
    v.sort();
    v
}

/// REQ-DSL-014 (R3): `expand_all` over a random permutation of distinct keyword instances
/// yields the same facts and the same multiset of abilities.
#[test]
fn req_dsl_014_prop_expand_all_is_permutation_invariant() {
    let r = reg();
    let base = r.expand_all(&one_of_each()).expect("expands");
    // 15 macros: 1 ability each, BUSHIDO 2.
    assert_eq!(base.abilities.len(), 16);
    let want = multiset(&base);
    let mut rng = Rng(0x0BAD_5EED_7100_0001);
    for _ in 0..60 {
        let mut ks = one_of_each();
        rng.shuffle(&mut ks);
        let e = r.expand_all(&ks).expect("expands");
        assert_eq!(e.facts, base.facts);
        assert_eq!(multiset(&e), want);
    }
}

// =============================================================================================
// 7. Both timestamp orders of two pump effects (CR 613.4c, 613.7)
// =============================================================================================

/// One creature (id 1, base 2/2) for the layer system.
struct OneCreature;

impl LayerEnvironment for OneCreature {
    fn objects(&self) -> Vec<ObjectId> {
        vec![oid(1)]
    }

    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        (id == oid(1)).then(|| ObjectBase {
            characteristics: Characteristics {
                names: ["test.object_1".to_owned()].into_iter().collect(),
                mana_cost: None,
                color_indicator: None,
                colors: ColorBitmask::NONE,
                supertypes: BTreeSet::new(),
                card_types: ["Creature".to_owned()].into_iter().collect(),
                subtypes: BTreeSet::new(),
                rules_text: TextTokenStream::default(),
                abilities: Vec::new(),
                power: Some(ValueExpressionAST::Literal(2)),
                toughness: Some(ValueExpressionAST::Literal(2)),
                loyalty: None,
                defense: None,
                hand_modifier: None,
                life_modifier: None,
            },
            controller: Some(P1),
            on_battlefield: true,
        })
    }

    fn matches(&self, _selector: &ObjectSelectorAST, _ctx: &MatchContext<'_>) -> bool {
        false
    }
}

/// The layer and (power, toughness) of a generated pump, the amounts evaluated in `ctx`.
fn pump_effect(
    b: &Board,
    ability: &Value,
    ctx: &fineprint_core::interp::EvalContext,
) -> (Layer, i64, i64) {
    let ce = &ability["effect"][0];
    assert_eq!(ce["op"], json!("CREATE_CONTINUOUS_EFFECT"));
    assert_eq!(ce["duration"], json!({"kind": "UNTIL_END_OF_TURN"}));
    let part = &ce["effects"][0];
    assert_eq!(part["type"], json!("CHAR"));
    assert_eq!(part["modification"]["op"], json!("MODIFY_PT"));
    assert!(part.get("lockAffectedSet").is_none() && part.get("isCDA").is_none());
    let layer: Layer = serde_json::from_value(part["layer"].clone()).expect("a layer");
    let amount = |v: &Value| pt_amount(v).unwrap_or_else(|| b.value_in(v, ctx));
    (
        layer,
        amount(&part["modification"]["power"]),
        amount(&part["modification"]["toughness"]),
    )
}

/// Registers the two pumps on creature 1 with timestamps `ta`, `tb` and returns its P/T.
fn apply_two(a: (Layer, i64, i64), b: (Layer, i64, i64), ta: u64, tb: u64) -> (i64, i64) {
    let mut effects = ContinuousEffects::new();
    for (i, ((layer, p, t), ts)) in [(a, ta), (b, tb)].into_iter().enumerate() {
        effects
            .register(
                EffectId::new(i as u64 + 1),
                ContinuousEffect {
                    source: Some(oid(1)),
                    controller: P1,
                    timestamp: Timestamp::new(ts),
                    layer,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([oid(1)].into_iter().collect()),
                    modification: LayerModification::ModifyPt {
                        power: p,
                        toughness: t,
                    },
                },
            )
            .expect("a layer 7c MODIFY_PT registers");
    }
    let ev = evaluate(&effects, &OneCreature, oid(1)).expect("evaluates");
    let read =
        |v: &Option<ValueExpressionAST>| v.as_ref().and_then(literal_of).expect("a numeric P/T");
    (
        read(&ev.characteristics.power),
        read(&ev.characteristics.toughness),
    )
}

/// REQ-DSL-014, REQ-TEST-001 (CR 702.23a, 702.25a, 702.45a, 702.83a, 613.4c, 613.7): the
/// rampage, flanking, bushido and exalted pumps are UNTIL_END_OF_TURN layer 7c MODIFY_PT
/// effects; two of them from two instances, applied through the real layer system in both
/// timestamp orders, give the same total.
#[test]
fn req_dsl_014_pump_effects_are_order_independent_in_7c() {
    // CR 613.4c, CR 613.7, CR 702.23a, CR 702.25a, CR 702.45a, CR 702.83a
    let b = Board::new(vec![
        Obj::creature(1, P1, 2, 2).attacking(),
        Obj::creature(10, P2, 1, 1).blocking(),
        Obj::creature(11, P2, 1, 1).blocking(),
        Obj::creature(12, P2, 1, 1).blocking(),
    ]);
    let mut ctx = b.ctx(1);
    ctx.bindings.insert(
        "$rampageBlockers".to_owned(),
        vec![robj(10), robj(11), robj(12)],
    );
    let first = |i: &fineprint_dsl::ability::KeywordInstanceAST| {
        let e = expand(i);
        let t = triggered_json(&e);
        pump_effect(&b, &t[0], &ctx)
    };
    let bushido2 = first(&with_n("BUSHIDO", 2));
    let bushido5 = first(&inst("a2", "BUSHIDO", Some(json!({"n": 5}))));
    let exalted = first(&bare("EXALTED"));
    let flanking = first(&bare("FLANKING"));
    let rampage3 = first(&with_n("RAMPAGE", 3));
    for x in [bushido2, bushido5, exalted, flanking, rampage3] {
        assert_eq!(x.0, Layer::L7c, "layer 7c");
    }
    assert_eq!((bushido2.1, bushido2.2), (2, 2));
    assert_eq!((exalted.1, exalted.2), (1, 1));
    assert_eq!((flanking.1, flanking.2), (-1, -1));
    assert_eq!((rampage3.1, rampage3.2), (6, 6), "3 x (3 blockers - 1)");
    let pairs = [
        (bushido2, bushido5),
        (bushido2, exalted),
        (exalted, exalted),
        (flanking, flanking),
        (rampage3, bushido2),
        (flanking, exalted),
    ];
    for (a, c) in pairs {
        let ab = apply_two(a, c, 1, 2);
        let ba = apply_two(a, c, 2, 1);
        assert_eq!(ab, ba, "both timestamp orders: {a:?} {c:?}");
        assert_eq!(ab, (2 + a.1 + c.1, 2 + a.2 + c.2), "the total");
    }
}
