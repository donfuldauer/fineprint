// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the shared synthetic card library under `tests/fixtures/cards`
//! (REQ-TEST-001, REQ-NFR-004; REQ-ING-009 for the lint run). Every card is SYNTHETIC (R5).
//! The expected characteristics table is written by hand from each card's cost, not computed.

#[path = "../../../tests/fixtures/cards/loader.rs"]
mod card_library;

use std::collections::BTreeSet;

use fineprint_dsl::card::{CardDefinitionDSL, ColorBitmask};
use fineprint_dsl::lint::{LintContext, SourceCharacteristics, SourceFaceCharacteristics};
use fineprint_dsl::text::TextToken;

const FAMILIES: [&str; 14] = [
    "creatures",
    "lands",
    "keywords",
    "spells",
    "auras",
    "equipment",
    "layers",
    "demo",
    "replacement",
    "layouts",
    "casting",
    "combat",
    "sba",
    "format",
];

const W: u8 = 1;
const U: u8 = 2;
const B: u8 = 4;
const R: u8 = 8;
const G: u8 = 16;

/// Hand-written expectations: (cardDefId, mana value, face colors, color identity), first face (the modal back is checked separately).
/// Lands have no cost and no color; a colored mana land's identity is its produced color.
const EXPECTED: [(&str, u32, u8, u8); 154] = [
    ("test.spell_leader129_leader", 0, 0, 0),
    ("test.spell_leader129_signature", 0, 0, 0),
    ("test.proof_learn", 1, 0, 0),
    ("test.proof_replicate", 1, 0, 0),
    ("test.proof_soulbond", 1, 0, 0),
    ("test.trigger325_affinity", 2, 0, 0),
    ("test.trigger325_both", 1, 0, 0),
    ("test.trigger325_cascade", 1, 0, 0),
    ("test.trigger325_changeling", 1, 0, 0),
    ("test.trigger325_combined", 1, 0, 0),
    ("test.trigger325_devoid", 1, G, G),
    ("test.trigger325_equal", 1, 0, 0),
    ("test.trigger325_evolve", 1, 0, 0),
    ("test.trigger325_first", 0, 0, 0),
    ("test.trigger325_increment", 1, 0, 0),
    ("test.trigger325_infect", 1, 0, 0),
    ("test.trigger325_large", 1, 0, 0),
    ("test.trigger325_large2", 2, 0, 0),
    ("test.trigger325_modular", 1, 0, 0),
    ("test.trigger325_normal", 1, 0, 0),
    ("test.trigger325_persist", 1, 0, 0),
    ("test.trigger325_storm", 1, 0, 0),
    ("test.trigger325_toxic", 1, 0, 0),
    ("test.trigger325_undying", 1, 0, 0),
    ("test.trigger325_wall", 1, 0, 0),
    ("test.trigger325_wither", 1, 0, 0),
    ("test.plane_empty", 0, 0, 0),
    ("test.phenomenon_exit", 0, 0, 0),
    ("test.scheme_once", 0, 0, 0),
    ("test.scheme_ongoing", 0, 0, 0),
    ("test.digital_seek", 0, 0, 0),
    ("test.digital_draft", 0, 0, 0),
    ("test.subgame_after", 0, 0, 0),
    ("test.persona_bonus", 0, 0, 0),
    ("test.persona_offset", 0, 0, 0),
    ("test.intrigue_bonus", 0, 0, 0),
    ("test.sector_guide", 0, 0, 0),
    ("test.visit_every_roll", 0, 0, 0),
    ("test.payment_bestow", 2, 0, 0),
    ("test.payment_blitz", 2, 0, 0),
    ("test.payment_dash", 2, 0, 0),
    ("test.payment_flashback", 2, 0, 0),
    ("test.payment_foretell", 2, 0, 0),
    ("test.payment_gift", 2, 0, 0),
    ("test.payment_impending", 2, 0, 0),
    ("test.payment_kicker", 2, 0, 0),
    ("test.payment_overload", 2, 0, 0),
    ("test.payment_plot", 2, 0, 0),
    ("test.payment_warp", 2, 0, 0),
    ("test.sba_aura", 2, 0, 0),
    ("test.sba_battle_v", 2, 0, 0),
    ("test.sba_battle_w", 2, 0, 0),
    ("test.sba_dungeon", 0, 0, 0),
    ("test.sba_equipment", 2, 0, 0),
    ("test.sba_legend", 2, 0, 0),
    ("test.leader_2_2", 0, 0, 0),
    ("test.leader_21_2", 0, 0, 0),
    ("test.return_units", 2, 0, 0),
    ("test.sba_role", 2, 0, 0),
    ("test.sba_saga", 2, 0, 0),
    ("test.sba_speed", 2, 0, 0),
    ("test.sba_luminary", 2, 0, 0),
    ("test.sba_world", 2, 0, 0),
    ("test.second_hit", 2, 0, 0),
    ("test.combat_flanker", 2, 0, 0),
    ("test.combat_gear", 2, 0, 0),
    ("test.combat_provoke", 2, 0, 0),
    ("test.combat_rampage", 2, 0, 0),
    ("test.team_blocker", 2, 0, 0),
    ("test.toll", 2, 0, 0),
    ("test.twin_hit", 2, 0, 0),
    ("test.two_blockers", 2, 0, 0),
    ("test.luminary_trample", 2, 0, 0),
    ("test.wide_blocker", 2, 0, 0),
    ("test.minimum_three", 2, 0, 0),
    ("test.protected_unit", 2, 0, 0),
    ("test.recycler", 2, 0, 0),
    ("test.reduce_one", 2, 0, 0),
    ("test.reduce_two", 2, 0, 0),
    ("test.repeat_spell", 2, 0, 0),
    ("test.volunteer", 2, 0, 0),
    ("test.water_altar", 2, 0, 0),
    ("test.adventure_unit", 2, 0, 0),
    ("test.omen_unit", 2, 0, 0),
    ("test.pair_one", 2, 0, 0),
    ("test.pair_two", 2, 0, 0),
    ("test.prepared_unit", 2, 0, 0),
    ("test.vessel", 2, 0, 0),
    ("test.split_hall", 0, 0, 0),
    ("test.choose_entry", 2, 0, 0),
    ("test.clear_board", 2, 0, 0),
    ("test.copy_entry", 2, 0, 0),
    ("test.departure_observer", 2, 0, 0),
    ("test.multiply_counters", 2, 0, 0),
    ("test.redirect_exile", 2, 0, 0),
    ("test.take_entry", 2, 0, 0),
    ("test.extra_draws", 2, 0, 0),
    ("test.select_draw", 2, 0, 0),
    ("test.recover_draw", 2, 0, 0),
    ("test.return_leader", 2, 0, 0),
    ("test.search_unit", 3, 0, 0),
    ("test.search_device", 2, 0, 0),
    ("test.reveal_device", 2, 0, G),
    ("test.basic_island", 0, 0, 0),
    ("test.basic_mountain", 0, 0, 0),
    ("test.basic_plains", 0, 0, 0),
    ("test.modal_guard", 1, R, R | W),
    ("test.drone_token", 0, 0, 0),
    ("test.drone_builder", 2, G, G),
    ("test.lore_draw", 2, U, U),
    ("test.counter_or_draw", 2, U, U),
    ("test.vanilla_white_1_1", 1, W, W),
    ("test.vanilla_blue_1_3", 2, U, U),
    ("test.vanilla_black_2_1", 2, B, B),
    ("test.vanilla_red_3_1", 3, R, R),
    ("test.vanilla_green_2_2", 2, G, G),
    ("test.vanilla_colorless_2_2", 2, 0, 0),
    ("test.vanilla_gold_wu_2_2", 2, W | U, W | U),
    ("test.vanilla_green_4_4", 4, G, G),
    ("test.vanilla_red_5_5", 6, R, R),
    ("test.vanilla_white_0_4", 3, W, W),
    ("test.vanilla_black_1_1_no_cost", 0, 0, 0),
    ("test.mana_land_white", 0, 0, W),
    ("test.mana_land_blue", 0, 0, U),
    ("test.mana_land_black", 0, 0, B),
    ("test.mana_land_red", 0, 0, R),
    ("test.mana_land_green", 0, 0, G),
    ("test.mana_land_colorless", 0, 0, 0),
    ("test.flier_2_2", 2, W, W),
    ("test.first_strike_2_1", 2, R, R),
    ("test.trample_3_3", 4, G, G),
    ("test.haste_2_1", 2, R, R),
    ("test.lifelink_2_2", 3, W, W),
    ("test.deathtouch_1_1", 1, B, B),
    ("test.vigilance_2_3", 3, W, W),
    ("test.burn_3_any_target", 1, R, R),
    ("test.draw_two", 3, U, U),
    ("test.aura_plus_2_2", 2, W, W),
    ("test.aura_plus_0_3", 2, U, U),
    ("test.equipment_plus_1_1", 1, 0, 0),
    ("test.equipment_plus_2_0", 2, 0, 0),
    ("test.add_swamp_to_lands", 0, 0, 0),
    ("test.animate_other_enchantments", 4, 0, 0),
    ("test.basic_forest_control", 0, 0, 0),
    ("test.boost_by_color_word", 2, 0, 0),
    ("test.creature_bonus", 2, 0, 0),
    ("test.defines_elf", 2, 0, 0),
    ("test.grant_land_types", 3, 0, 0),
    ("test.land_base_grave_count", 5, 0, 0),
    ("test.land_base_three", 3, 0, 0),
    ("test.rewrite_color_word", 2, 0, 0),
    ("test.set_creature_subtype", 3, 0, 0),
    ("test.set_nonbasic_mountain", 3, 0, 0),
    ("test.strip_and_set_one", 4, 0, 0),
];

fn mask(bits: u8) -> ColorBitmask {
    ColorBitmask::new(bits).expect("bits <= 31")
}

/// REQ-TEST-001: at least 30 cards, and each family is non-empty.
#[test]
fn req_test_001_library_has_at_least_30_cards_and_each_family() {
    let cards = card_library::load_all();
    assert!(cards.len() >= 30, "only {} cards", cards.len());
    for family in FAMILIES {
        assert!(
            cards.iter().any(|c| c.family == family),
            "family {family} is empty"
        );
    }
}

/// REQ-TEST-001: every file loads strictly, and its bytes re-hash to the declared hash.
#[test]
fn req_test_001_every_card_loads_strictly() {
    for path in card_library::library_paths() {
        let def = card_library::load_path(&path);
        let bytes = std::fs::read(&path).expect("read card file");
        let again = CardDefinitionDSL::from_json(&bytes).expect("strict reload");
        assert_eq!(
            again.compute_hash().expect("hash"),
            def.definition_hash,
            "{}",
            path.display()
        );
        assert_eq!(again, def, "{}", path.display());
    }
}

/// REQ-ING-009, REQ-TEST-001: every card has zero lint findings against the hand-written
/// characteristics; the table has exactly one entry per library card.
#[test]
fn req_ing_009_every_card_is_lint_clean() {
    let cards = card_library::load_all();
    let in_table: BTreeSet<&str> = EXPECTED.iter().map(|e| e.0).collect();
    assert_eq!(in_table.len(), EXPECTED.len(), "duplicate table entry");
    let in_library: BTreeSet<&str> = cards.iter().map(|c| c.def.card_def_id.as_str()).collect();
    assert_eq!(in_table, in_library, "table and library differ");

    let mut failures = Vec::new();
    for card in &cards {
        let (_, mv, colors, identity) = EXPECTED
            .iter()
            .find(|e| e.0 == card.def.card_def_id)
            .expect("table entry");
        let mut faces = vec![SourceFaceCharacteristics {
            mana_value: Some(*mv),
            colors: Some(mask(*colors)),
        }];
        if matches!(
            card.def.card_def_id.as_str(),
            "test.prepared_unit"
                | "test.omen_unit"
                | "test.adventure_unit"
                | "test.pair_one"
                | "test.split_hall"
        ) {
            faces.push(SourceFaceCharacteristics {
                mana_value: Some(0),
                colors: Some(mask(0)),
            });
        }
        if card.def.card_def_id == "test.modal_guard" {
            faces.push(SourceFaceCharacteristics {
                mana_value: Some(3),
                colors: Some(mask(W)),
            });
        }
        assert_eq!(
            faces.len(),
            card.def.faces.len(),
            "{}",
            card.def.card_def_id
        );
        let ctx = LintContext {
            source: Some(SourceCharacteristics {
                faces,
                color_identity: Some(mask(*identity)),
            }),
            known_token_ids: None,
        };
        assert_eq!(
            card.def.color_identity,
            mask(*identity),
            "{}: declared colorIdentity differs from the table",
            card.path.display()
        );
        let report = fineprint_dsl::lint::lint_definition(&card.def, &ctx);
        if !report.is_empty() {
            for lint in report.errors().chain(report.warnings()) {
                failures.push(format!("{}: {lint}", card.path.display()));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "lint findings:\n{}",
        failures.join("\n")
    );
}

/// REQ-NFR-004, REQ-TEST-001: naming convention and layout.
#[test]
fn req_nfr_004_naming_convention() {
    let mut seen = BTreeSet::new();
    for card in card_library::load_all() {
        let id = &card.def.card_def_id;
        let path = card.path.display();
        let rest = id
            .strip_prefix("test.")
            .unwrap_or_else(|| panic!("{path}: id {id} lacks the test. prefix"));
        assert!(
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "{path}: id {id} has characters outside [a-z0-9_]"
        );
        let stem = card
            .path
            .file_stem()
            .expect("file stem")
            .to_string_lossy()
            .into_owned();
        assert_eq!(rest, stem, "{path}: id does not match the file stem");
        assert!(
            FAMILIES.contains(&card.family.as_str()),
            "{path}: unknown family {}",
            card.family
        );
        let family_dir = card.path.parent().and_then(|p| p.parent());
        assert_eq!(
            family_dir,
            Some(card_library::library_root().as_path()),
            "{path}: not directly under a family directory"
        );
        assert!(!card.def.faces.is_empty(), "{path}: no faces");
        for face in &card.def.faces {
            assert_eq!(&face.name, id, "{path}: face name differs from cardDefId");
        }
        assert!(seen.insert(id.clone()), "{path}: duplicate id {id}");
    }
}

/// REQ-NFR-004: no card-data member names; every LITERAL token text starts with "test ".
#[test]
fn req_nfr_004_no_card_data_members() {
    const FORBIDDEN: [&str; 5] = [
        "rules_text",
        "rulesText",
        "flavor_text",
        "artist",
        "image_uris",
    ];
    for path in card_library::library_paths() {
        let text = std::fs::read_to_string(&path).expect("read card file");
        for word in FORBIDDEN {
            // Quoted, so the allowed member `rulesTextHash` does not match `rulesText`.
            assert!(
                !text.contains(&format!("\"{word}\"")),
                "{}: contains forbidden member name {word}",
                path.display()
            );
        }
    }
    for card in card_library::load_all() {
        for face in &card.def.faces {
            // #232 FP-164: the text position is the typed token stream.
            for token in face.text.tokens() {
                if let TextToken::Literal { text, .. } = token {
                    assert!(
                        text.starts_with("test "),
                        "{}: LITERAL token {text:?} does not start with \"test \"",
                        card.path.display()
                    );
                }
            }
        }
    }
}

/// The generator's strict check of a library file's original bytes (R12): duplicate member
/// names, unsafe integers, noncharacters and over-deep nesting are refused before the file is
/// parsed into a plain `Value`, which would silently keep only the last of two duplicate
/// members and so hash and write an altered definition.
fn check_source(path: &std::path::Path, bytes: &[u8]) {
    if let Err(e) = fineprint_dsl::canonical::parse_checked(bytes) {
        panic!(
            "{}: not strict canonical-loadable JSON: {e}",
            path.display()
        );
    }
}

/// REQ-ING-009, REQ-TEST-001 (R12): the generator's source check refuses a library file whose
/// face holds two `manaCost` members (a duplicate member name), and accepts every library file
/// as it is.
#[test]
fn req_ing_009_seal_library_refuses_duplicate_members() {
    let paths = card_library::library_paths();
    let path = paths.first().expect("a library file");
    let bytes = std::fs::read(path).expect("read card file");
    for p in &paths {
        check_source(p, &std::fs::read(p).expect("read card file"));
    }
    let text = String::from_utf8(bytes).expect("utf8");
    let needle = "\"manaCost\":";
    assert!(text.contains(needle), "{}: has a manaCost", path.display());
    let duplicated = text.replacen(needle, "\"manaCost\": \"{9}\", \"manaCost\":", 1);
    assert!(
        serde_json::from_str::<serde_json::Value>(&duplicated).is_ok(),
        "plain JSON parsing keeps the duplicate silently"
    );
    assert_eq!(
        fineprint_dsl::canonical::parse_checked(duplicated.as_bytes()),
        Err(fineprint_dsl::canonical::CanonicalError::DuplicateKey(
            "manaCost".to_owned()
        ))
    );
    let refused = std::panic::catch_unwind(|| check_source(path, duplicated.as_bytes()));
    assert!(refused.is_err(), "the generator check accepts a duplicate");
}

/// Generator: rewrites `definitionHash` in place for every library file (README, "Adding a card").
/// Run: `cargo test -p fineprint-dsl --test spec_dsl_card_library -- --ignored seal_library`.
#[test]
#[ignore = "generator: rewrites library files in place"]
fn seal_library() {
    for path in card_library::library_paths() {
        let bytes = std::fs::read(&path).expect("read card file");
        check_source(&path, &bytes);
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).expect("plain JSON");
        value["definitionHash"] = serde_json::Value::String(String::new());
        let def: CardDefinitionDSL = serde_json::from_value(value)
            .unwrap_or_else(|e| panic!("{}: not a card definition: {e}", path.display()));
        let sealed = def.seal().expect("seal");
        let value = serde_json::to_value(&sealed).expect("value");
        let mut out = serde_json::to_string_pretty(&value).expect("pretty");
        out.push('\n');
        std::fs::write(&path, out).expect("write card file");
    }
}
