// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Synthetic fixtures shared by the layout-action unit tests (REQ-OBJ-002). Neutral names only
//! (R5).

use std::collections::BTreeMap;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::{
    AbilityAST, CardDefinitionDSL, CardFaceDSL, ColorBitmask, DSL_VERSION, FaceKind,
    LayoutBehavior, Origin, ProvenanceDSL, SupportStatus, TextTokenStream, ValueExpressionAST,
};
use fineprint_dsl::mana::ManaCostDSL;
use fineprint_dsl::vocab::RulesVocabulary;

pub(super) fn vocab() -> &'static RulesVocabulary {
    RulesVocabulary::bundled().unwrap()
}

pub(super) fn cost(text: &str) -> ManaCostDSL {
    ManaCostDSL::parse(text).unwrap()
}

pub(super) fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

pub(super) fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

pub(super) fn pt(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// A synthetic neutral ability (a STATIC ability with one RULE `SKIP` effect) with ability id
/// `test.ability.<tag>`.
pub(super) fn ability(tag: &str) -> AbilityAST {
    serde_json::from_value(serde_json::json!({
        "abilityId": format!("test.ability.{tag}"),
        "kind": "STATIC",
        "effects": [{"type": "RULE", "kind": "SKIP"}],
    }))
    .expect("valid synthetic ability")
}

fn text(tag: &str) -> TextTokenStream {
    TextTokenStream::new(vec![fineprint_dsl::text::TextToken::Literal {
        id: format!("t.{tag}"),
        text: format!("test.text.{tag}"),
    }])
    .expect("valid synthetic text")
}

/// A synthetic face whose name, text and ability are distinguishable by `tag`.
pub(super) fn face(
    kind: FaceKind,
    tag: &str,
    mana_cost: Option<&str>,
    card_types: &[&str],
) -> CardFaceDSL {
    CardFaceDSL {
        face_kind: kind,
        name: format!("test.{tag}"),
        mana_cost: mana_cost.map(cost),
        color_indicator: None,
        supertypes: Vec::new(),
        card_types: card_types.iter().map(|s| (*s).to_owned()).collect(),
        subtypes: Vec::new(),
        power: None,
        toughness: None,
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
        text: text(tag),
        abilities: vec![ability(tag)],
    }
}

pub(super) fn with_pt(mut f: CardFaceDSL, p: i64, t: i64) -> CardFaceDSL {
    f.power = Some(pt(p));
    f.toughness = Some(pt(t));
    f
}

pub(super) fn def(id: &str, layout: LayoutBehavior, faces: Vec<CardFaceDSL>) -> CardDefinitionDSL {
    CardDefinitionDSL {
        card_def_id: id.to_owned(),
        dsl_version: DSL_VERSION.to_owned(),
        definition_hash: String::new(),
        source: ProvenanceDSL {
            rules_text_hash: "0".repeat(64),
            origin: Origin::Parser,
            parser_version: None,
            override_source: None,
            verified_by: None,
            rules_baseline: "test-baseline".to_owned(),
        },
        support_status: SupportStatus::AutoParsed,
        known_gaps: None,
        layout,
        faces,
        meld_partner: None,
        color_identity: ColorBitmask::NONE,
        leader_eligibility: None,
        legalities: BTreeMap::new(),
        digital_only: false,
        sticker_sheet: None,
        related_tokens: None,
    }
}

/// A plain creature card `test.<tag>` with cost `c` and power and toughness `n`.
pub(super) fn creature(tag: &str, layout: LayoutBehavior, c: &str, n: i64) -> CardDefinitionDSL {
    def(
        &format!("test.{tag}"),
        layout,
        vec![with_pt(
            face(FaceKind::Main, tag, Some(c), &["Creature"]),
            n,
            n,
        )],
    )
}

/// A Room: left half `{1}{W}`, right half `{3}{B}`, sharing an enchantment type line.
pub(super) fn room() -> CardDefinitionDSL {
    let sub = vocab()
        .subtypes_of("Enchantment")
        .next()
        .unwrap()
        .to_owned();
    let mut left = face(FaceKind::LeftHalf, "left", Some("{1}{W}"), &["Enchantment"]);
    let mut right = face(
        FaceKind::RightHalf,
        "right",
        Some("{3}{B}"),
        &["Enchantment"],
    );
    left.subtypes = vec![sub.clone()];
    right.subtypes = vec![sub];
    def("test.room_pair", LayoutBehavior::Room, vec![left, right])
}

/// Meld card A (carries the combined face) naming `test.meld_b` as its partner.
pub(super) fn meld_a() -> CardDefinitionDSL {
    let mut d = def(
        "test.meld_a",
        LayoutBehavior::Meld,
        vec![
            with_pt(
                face(FaceKind::Main, "meld_a", Some("{2}{W}"), &["Creature"]),
                2,
                2,
            ),
            with_pt(
                face(FaceKind::MeldResult, "melded", None, &["Creature"]),
                9,
                9,
            ),
        ],
    );
    d.meld_partner = Some("test.meld_b".to_owned());
    d
}

/// Meld card B naming `test.meld_a` as its partner.
pub(super) fn meld_b() -> CardDefinitionDSL {
    let mut d = def(
        "test.meld_b",
        LayoutBehavior::Meld,
        vec![with_pt(
            face(FaceKind::Main, "meld_b", Some("{3}{U}"), &["Creature"]),
            3,
            3,
        )],
    );
    d.meld_partner = Some("test.meld_a".to_owned());
    d
}

/// A preparation card: creature `{2}{G}` 3/3, prepare spell sorcery `{1}{G}`.
pub(super) fn preparation() -> CardDefinitionDSL {
    def(
        "test.prepare_card",
        LayoutBehavior::Preparation,
        vec![
            with_pt(
                face(FaceKind::Main, "normal", Some("{2}{G}"), &["Creature"]),
                3,
                3,
            ),
            face(
                FaceKind::PrepareSpell,
                "prepare",
                Some("{1}{G}"),
                &["Sorcery"],
            ),
        ],
    )
}

/// A card with a Main face and one alternative face of `alt` kind (an instant).
pub(super) fn with_alternative(layout: LayoutBehavior, alt: FaceKind) -> CardDefinitionDSL {
    def(
        "test.alternative_card",
        layout,
        vec![
            with_pt(
                face(FaceKind::Main, "normal", Some("{3}{G}"), &["Creature"]),
                4,
                4,
            ),
            face(alt, "alternative", Some("{1}{G}"), &["Instant"]),
        ],
    )
}
