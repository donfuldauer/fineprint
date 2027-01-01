// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `validate_deck`: size, copies, sideboard, ban list, digital-only cards and card support
//! policy (REQ-FMT-001, REQ-ING-008, REQ-FMT-004). Pure and deterministic; only reads
//! support status (R11).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_dsl::card::{Legality, SupportStatus};
use serde::{Deserialize, Serialize};

use super::banlist::{BanListRef, BanListSource, CardCatalog};
use super::config::{FormatConfig, PolicyAction};

// CR 701.31a, 701.32a, 701.33a, 701.45a. Check nested scripts too,
// including command objects that do not appear in the regular deck.
fn collect_variants(value: &serde_json::Value, variants: &mut BTreeSet<&'static str>) {
    use serde_json::Value;
    match value {
        Value::Object(o) => {
            if matches!(
                o.get("keyword").and_then(Value::as_str),
                Some("SPACE_SCULPTOR" | "AUGMENT" | "HOST" | "VISIT")
            ) {
                variants.insert("carnival");
            }
            if o.get("op").and_then(Value::as_str) == Some("NATIVE_EFFECT")
                && let Some(id) = o.get("id").and_then(Value::as_str)
            {
                match id {
                    "native.action.travel" => variants.insert("world-tour"),
                    "native.action.abandon" | "native.action.set_in_motion" => {
                        variants.insert("raid-boss")
                    }
                    _ if super::ext_carnival::exclusive_action(id) => variants.insert("carnival"),
                    _ => false,
                };
                return;
            }
            for v in o.values() {
                collect_variants(v, variants);
            }
        }
        Value::Array(a) => {
            for v in a {
                collect_variants(v, variants);
            }
        }
        _ => {}
    }
}

// Registration must exercise the same opt-in rules as deck validation.
pub(crate) fn required_variants(
    card: &fineprint_dsl::card::CardDefinitionDSL,
) -> BTreeSet<&'static str> {
    let mut variants = BTreeSet::new();
    for face in &card.faces {
        if let Ok(value) = serde_json::to_value(&face.abilities) {
            collect_variants(&value, &mut variants);
        }
    }
    variants
}

/// CR 100.2a, 113.6n. How many copies of its card the rule `rule` allows in a deck, if it is one
/// about that: a `ZONE_RULE` with the action `DECK_LIMIT` and `max`, a number or `ANY`
/// (`u64::MAX`). No match reads it.
pub(crate) fn stated_copy_limit(rule: &fineprint_dsl::ability::RuleModification) -> Option<u64> {
    let max = rule.params.get("max")?;
    let sound = rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && rule.params.get("action")? == "DECK_LIMIT"
        && rule.cost.is_none()
        && rule.params.len() == 2;
    let limit = if max == "ANY" {
        u64::MAX
    } else {
        max.as_u64().filter(|n| *n > 0)?
    };
    sound.then_some(limit)
}

/// Whether `rule` is one about deck construction with this action and one further member, which no
/// match reads.
fn deck_rule(rule: &fineprint_dsl::ability::RuleModification, action: &str) -> bool {
    rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && rule.params.get("action").is_some_and(|a| a == action)
        && rule.cost.is_none()
        && rule.params.len() == 2
}

/// CR 113.6n. Whether the rule `rule` of a leader lifts the maximum size of its deck: a `ZONE_RULE`
/// with the action `DECK_SIZE` and `max: "ANY"`.
pub(crate) fn lifts_deck_size(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    deck_rule(rule, "DECK_SIZE") && rule.params.get("max").is_some_and(|max| max == "ANY")
}

/// Whether the rule `rule` of a leader has its owner choose its color before the game: a
/// `ZONE_RULE` with the action `LEADER_COLOR` and `choose: "ONE"`.
pub(crate) fn chooses_leader_color(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    deck_rule(rule, "LEADER_COLOR") && rule.params.get("choose").is_some_and(|n| n == "ONE")
}

/// Whether the rule `rule` of a card has its owner choose two colors as the deck is made: a
/// `ZONE_RULE` with the action `DECK_COLORS` and `choose: "TWO"`.
pub(crate) fn chooses_deck_colors(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    deck_rule(rule, "DECK_COLORS") && rule.params.get("choose").is_some_and(|n| n == "TWO")
}

/// The mana value that the cost printed on `face` has off the stack (CR 202.3).
pub(crate) fn printed_mana_value(face: &fineprint_dsl::card::CardFaceDSL) -> i64 {
    let subject = crate::objects::ManaValueSubject::Plain {
        mana_cost: face.mana_cost.as_ref(),
    };
    crate::objects::mana_value(&subject, crate::objects::ManaValueContext::OffStack)
}

/// Cards that a deck may have whatever their color identity: those with all the types and
/// supertypes named and at least this mana value.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct IdentityException {
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    supertypes: Vec<String>,
    #[serde(default)]
    subtypes: Vec<String>,
    min_mana_value: Option<u32>,
}

impl IdentityException {
    /// Whether it lets a deck have the card with the front face `face`.
    pub(crate) fn admits(&self, face: &fineprint_dsl::card::CardFaceDSL) -> bool {
        self.types.iter().all(|t| face.card_types.contains(t))
            && self.supertypes.iter().all(|t| face.supertypes.contains(t))
            && self.subtypes.iter().all(|t| face.subtypes.contains(t))
            && self
                .min_mana_value
                .is_none_or(|n| printed_mana_value(face) >= i64::from(n))
    }
}

/// CR 113.6n, 903.4. The cards of any color identity that the rule `rule` of a leader allows in its
/// deck, if it is one about that: a `ZONE_RULE` with the action `DECK_IDENTITY` and `anyIdentity`.
/// No match reads it.
pub(crate) fn stated_identity_exceptions(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<Vec<IdentityException>> {
    identity_cards(rule, "anyIdentity")
}

/// CR 113.6n, 903.4. The cards whose color identities can include one color more, the same for all
/// of them: `oneColor` in place of `anyIdentity`.
pub(crate) fn stated_color_choice(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<Vec<IdentityException>> {
    identity_cards(rule, "oneColor")
}

fn identity_cards(
    rule: &fineprint_dsl::ability::RuleModification,
    member: &str,
) -> Option<Vec<IdentityException>> {
    let raw = (rule.params.get(member)).filter(|_| deck_rule(rule, "DECK_IDENTITY"))?;
    let all = Vec::<IdentityException>::deserialize(raw).ok()?;
    // An exception for every card would switch the rule off.
    let limited = |e: &IdentityException| {
        !(e.types.is_empty() && e.supertypes.is_empty() && e.subtypes.is_empty())
    };
    (!all.is_empty() && all.iter().all(limited)).then_some(all)
}

/// What the card says about the number of its copies in a deck. It never lowers the limit of the
/// format.
fn own_copy_limit(card: &fineprint_dsl::card::CardDefinitionDSL) -> Option<u64> {
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    let abilities = card.faces.iter().flat_map(|f| &f.abilities);
    let effects = abilities.filter_map(|a| match a {
        AbilityAST::Static(a) => Some(&a.effects),
        _ => None,
    });
    let limits = effects.flatten().filter_map(|e| match e {
        StaticEffect::Rule(rule) => stated_copy_limit(rule),
        _ => None,
    });
    limits.max()
}

/// One line of a deck list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeckEntry {
    /// Card definition id.
    pub card_def_id: String,
    /// Number of copies.
    pub count: u32,
}

/// A submitted deck.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeckSubmission {
    /// Registered supplementary sheet ids, independent of deck size (CR 123.2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sticker_sheets: Vec<String>,
    /// Ids of cards already counted in main. For community decks, list leader/signature pairs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_zone: Vec<String>,
    /// The color word chosen for each leader that asks for one before the game, by its card
    /// definition id. Without an entry, the color that the deck needs is chosen.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub leader_colors: BTreeMap<String, String>,
    /// The two color words chosen for each card that asks for them as the deck is made, by its card
    /// definition id, for all its copies. Without an entry, those that the other cards of the deck
    /// need most are chosen.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub card_colors: BTreeMap<String, Vec<String>>,
    /// Main deck.
    pub main: Vec<DeckEntry>,
    /// Sideboard.
    pub sideboard: Vec<DeckEntry>,
}

/// Severity of an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueSeverity {
    /// Makes the deck invalid.
    Error,
    /// Does not affect validity.
    Warning,
}

/// Machine-readable issue code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeckIssueCode {
    /// Invalid command-zone selection.
    InvalidLeader,
    /// Outside the permitted color identity.
    ColorIdentity,
    /// `format.check()` failed.
    InvalidFormatConfig,
    /// An entry with count 0.
    InvalidCount,
    /// Main deck below the minimum.
    MainTooSmall,
    /// Main deck above the maximum.
    MainTooLarge,
    /// Sideboard above the maximum.
    SideboardTooLarge,
    /// More copies than allowed.
    TooManyCopies,
    /// Card is banned.
    Banned,
    /// Card is not legal in the format.
    NotLegal,
    /// The referenced ban list could not be resolved.
    BanListUnavailable,
    /// Digital-only card not permitted.
    DigitalOnlyCard,
    /// Card id not in the database.
    UnknownCard,
    /// Card is UNSUPPORTED.
    UnsupportedCard,
    /// Card is PARTIAL.
    PartialCard,
    /// Card is below the minimum support status.
    BelowMinSupport,
}

impl DeckIssueCode {
    /// The wire string of this code.
    pub fn as_str(self) -> &'static str {
        match self {
            DeckIssueCode::InvalidLeader => "INVALID_LEADER",
            DeckIssueCode::ColorIdentity => "COLOR_IDENTITY",
            DeckIssueCode::InvalidFormatConfig => "INVALID_FORMAT_CONFIG",
            DeckIssueCode::InvalidCount => "INVALID_COUNT",
            DeckIssueCode::MainTooSmall => "MAIN_TOO_SMALL",
            DeckIssueCode::MainTooLarge => "MAIN_TOO_LARGE",
            DeckIssueCode::SideboardTooLarge => "SIDEBOARD_TOO_LARGE",
            DeckIssueCode::TooManyCopies => "TOO_MANY_COPIES",
            DeckIssueCode::Banned => "BANNED",
            DeckIssueCode::NotLegal => "NOT_LEGAL",
            DeckIssueCode::BanListUnavailable => "BAN_LIST_UNAVAILABLE",
            DeckIssueCode::DigitalOnlyCard => "DIGITAL_ONLY_CARD",
            DeckIssueCode::UnknownCard => "UNKNOWN_CARD",
            DeckIssueCode::UnsupportedCard => "UNSUPPORTED_CARD",
            DeckIssueCode::PartialCard => "PARTIAL_CARD",
            DeckIssueCode::BelowMinSupport => "BELOW_MIN_SUPPORT",
        }
    }
}

/// Names the first printed line that the definition of `id` leaves out.
fn unread(catalog: &dyn CardCatalog, id: &str, what: &str) -> String {
    match catalog.definition(id).and_then(crate::support::unread_line) {
        Some(line) => format!("{id} has {what}; the engine doesn't read \"{line}\""),
        None => format!("{id} has {what}"),
    }
}

/// One validation finding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeckIssue {
    /// Issue code.
    pub code: DeckIssueCode,
    /// Severity.
    pub severity: IssueSeverity,
    /// The card concerned, if any.
    pub card_def_id: Option<String>,
    /// Human text built from ids and numbers only.
    pub message: String,
}

/// Result of [`validate_deck`]; `valid` is `errors.is_empty()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeckValidationResult {
    /// True when there are no errors.
    pub valid: bool,
    /// Error-severity issues in emission order.
    pub errors: Vec<DeckIssue>,
    /// Warning-severity issues in emission order.
    pub warnings: Vec<DeckIssue>,
}

fn issue(
    code: DeckIssueCode,
    severity: IssueSeverity,
    id: Option<&str>,
    message: String,
) -> DeckIssue {
    DeckIssue {
        code,
        severity,
        card_def_id: id.map(str::to_string),
        message,
    }
}

fn action_severity(a: PolicyAction) -> IssueSeverity {
    match a {
        PolicyAction::Reject => IssueSeverity::Error,
        PolicyAction::Warn => IssueSeverity::Warning,
    }
}

/// Merges duplicate ids with saturating u64 sums; zero-count entries raise InvalidCount.
fn merge(entries: &[DeckEntry], out: &mut Vec<DeckIssue>) -> BTreeMap<String, u64> {
    let mut m = BTreeMap::new();
    let mut zero = BTreeSet::new();
    for e in entries {
        if e.count == 0 {
            zero.insert(e.card_def_id.as_str());
            continue;
        }
        let c = m.entry(e.card_def_id.clone()).or_insert(0u64);
        *c = c.saturating_add(u64::from(e.count));
    }
    for id in zero {
        out.push(issue(
            DeckIssueCode::InvalidCount,
            IssueSeverity::Error,
            Some(id),
            format!("entry for {id} has count 0"),
        ));
    }
    m
}

/// Validates `deck` against `format`: size, sideboard, copies, ban list, digital-only cards
/// and card support policy. Color identity and partners are deferred (REQ-FMT-002).
pub fn validate_deck(
    deck: &DeckSubmission,
    format: &FormatConfig,
    catalog: &dyn CardCatalog,
    banlists: &dyn BanListSource,
) -> DeckValidationResult {
    let mut all: Vec<DeckIssue> = Vec::new();
    if format.check().is_err() {
        all.push(issue(
            DeckIssueCode::InvalidFormatConfig,
            IssueSeverity::Error,
            None,
            "format configuration failed its self-check".to_string(),
        ));
        return finish(all);
    }
    // CR 123.2. A player submits catalog ids only. Identical sheets
    // registered under different ids are still duplicates in constructed.
    if !deck.sticker_sheets.is_empty() {
        let n = deck.sticker_sheets.len();
        let mut seen = BTreeSet::new();
        if (format.deck.limited && n > 3) || (!format.deck.limited && !(10..=4096).contains(&n)) {
            all.push(issue(DeckIssueCode::InvalidCount, IssueSeverity::Error, None,
                "select up to three limited sheets or at least ten constructed sheets (engine limit 4096)".into()));
        } else {
            for id in &deck.sticker_sheets {
                let Some(def) = catalog.definition(id) else {
                    all.push(issue(
                        DeckIssueCode::UnknownCard,
                        IssueSeverity::Error,
                        Some(id),
                        "unknown sticker sheet".into(),
                    ));
                    continue;
                };
                let valid = def.card_def_id == *id
                    && def.valid_sticker_sheet()
                    && def.sticker_sheet.is_some()
                    && matches!(
                        def.support_status,
                        SupportStatus::Verified | SupportStatus::AutoParsed
                    )
                    && (def.support_status == SupportStatus::Verified
                        || format.card_policy.min_support_status != SupportStatus::Verified)
                    && (!def.digital_only
                        || format.digital_extensions.enabled
                            && format.card_policy.allow_digital_only)
                    && (format.deck.limited || seen.insert(def.faces[0].name.to_lowercase()));
                if !valid {
                    all.push(issue(
                        DeckIssueCode::NotLegal,
                        IssueSeverity::Error,
                        Some(id),
                        "invalid, unsupported or duplicate sticker sheet".into(),
                    ));
                }
            }
        }
    }
    if !super::persona_intrigue::valid(deck, format, catalog) {
        all.push(issue(
            DeckIssueCode::NotLegal,
            IssueSeverity::Error,
            None,
            "invalid supplementary or ante card for this format".into(),
        ));
    }
    if let Err(code) = super::leader::validate(deck, format, catalog) {
        all.push(issue(
            code,
            IssueSeverity::Error,
            None,
            "invalid command zone or color identity".into(),
        ));
    }
    if super::deck_colors::chosen(deck, &|id| catalog.definition(id)).is_none() {
        all.push(issue(
            DeckIssueCode::NotLegal,
            IssueSeverity::Error,
            None,
            "card colors: two different color words for a card that asks for them".into(),
        ));
    }
    // Step 1.
    let main = merge(&deck.main, &mut all);
    let side = merge(&deck.sideboard, &mut all);
    // Step 2.
    let main_total = main.values().fold(0u64, |a, c| a.saturating_add(*c));
    let side_total = side.values().fold(0u64, |a, c| a.saturating_add(*c));
    // CR 100.2a (constructed minimum; configurable per format)
    if main_total < u64::from(format.deck.min_main) {
        all.push(issue(
            DeckIssueCode::MainTooSmall,
            IssueSeverity::Error,
            None,
            format!(
                "main deck has {main_total} cards, minimum {}",
                format.deck.min_main
            ),
        ));
    }
    // no CR rule; format policy
    if let Some(m) = format.deck.max_main.filter(|m| main_total > u64::from(*m))
        && !super::leader::any_size(deck, format, catalog)
    {
        all.push(issue(
            DeckIssueCode::MainTooLarge,
            IssueSeverity::Error,
            None,
            format!("main deck has {main_total} cards, maximum {m}"),
        ));
    }
    // CR 100.4a (constructed sideboard limit; formats may modify, CR 100.4)
    let leader_companion = format.leader.as_ref().is_some_and(|f| f.enabled)
        && side_total == 1
        && side.keys().all(|key| {
            catalog
                .definition(key)
                .and_then(|card| card.faces.first())
                .is_some_and(|face| {
                    face.abilities.iter().any(|a| {
                        matches!(a, fineprint_dsl::ability::AbilityAST::Keyword(k)
                        if k.keyword.eq_ignore_ascii_case("Companion"))
                    })
                })
        });
    if side_total > u64::from(format.deck.max_sideboard) && !leader_companion {
        all.push(issue(
            DeckIssueCode::SideboardTooLarge,
            IssueSeverity::Error,
            None,
            format!(
                "sideboard has {side_total} cards, maximum {}",
                format.deck.max_sideboard
            ),
        ));
    }
    // Step 3.
    let mut ban_list = None;
    if let Some(s) = &format.banlist_ref {
        let found = BanListRef::parse(s).ok().and_then(|r| {
            banlists
                .ban_list(&r)
                .filter(|l| l.name == r.name && l.version == r.version)
        });
        match found {
            Some(l) => ban_list = Some(l),
            None => all.push(issue(
                DeckIssueCode::BanListUnavailable,
                IssueSeverity::Error,
                None,
                format!("ban list {s} is unavailable"),
            )),
        }
    }
    // Step 4.
    let ids: BTreeSet<&String> = main
        .keys()
        .chain(side.keys())
        .chain(deck.command_zone.iter())
        .collect();
    let policy = &format.card_policy;
    for id in ids {
        let id = id.as_str();
        let mut restricted = false;
        if let Some(l) = ban_list {
            match l.entries.get(id) {
                Some(Legality::Banned) => all.push(issue(
                    DeckIssueCode::Banned,
                    IssueSeverity::Error,
                    Some(id),
                    format!("{id} is banned"),
                )),
                Some(Legality::NotLegal) => all.push(issue(
                    DeckIssueCode::NotLegal,
                    IssueSeverity::Error,
                    Some(id),
                    format!("{id} is not legal in this format"),
                )),
                Some(Legality::Restricted) => restricted = true,
                Some(Legality::Legal) | None => {}
            }
        }
        if catalog
            .definition(id)
            .is_some_and(|c| c.sticker_sheet.is_some())
        {
            all.push(issue(
                DeckIssueCode::NotLegal,
                IssueSeverity::Error,
                Some(id),
                "submit sheets in stickerSheets, outside the regular deck".into(),
            ));
        }
        if (main.contains_key(id) || side.contains_key(id))
            && catalog.definition(id).is_some_and(|c| {
                super::ext_carnival::supplementary(c)
                    || matches!(
                        c.layout,
                        fineprint_dsl::card::LayoutBehavior::Planar
                            | fineprint_dsl::card::LayoutBehavior::Scheme
                    )
            })
        {
            all.push(issue(
                DeckIssueCode::NotLegal,
                IssueSeverity::Error,
                Some(id),
                "supplementary card in regular deck".into(),
            ));
        }
        if catalog.definition(id).is_some_and(|c| {
            required_variants(c)
                .into_iter()
                .any(|id| id != format.format_id)
        }) {
            all.push(issue(
                DeckIssueCode::NotLegal,
                IssueSeverity::Error,
                Some(id),
                "action requires its variant format".into(),
            ));
        }
        if !super::subgames::enabled(format)
            && catalog
                .definition(id)
                .is_some_and(super::subgames::requires)
        {
            all.push(issue(
                DeckIssueCode::NotLegal,
                IssueSeverity::Error,
                Some(id),
                "subgame effect requires opt-in format".into(),
            ));
        }
        let facts = catalog.card_facts(id);
        let total = main
            .get(id)
            .copied()
            .unwrap_or(0)
            .saturating_add(side.get(id).copied().unwrap_or(0));
        // CR 100.2a copy limit (configurable per format, default 4); CR 100.4a: counted over
        // deck and sideboard combined.
        // no CR rule; format policy (CR 113.6n only acknowledges restricted cards); takes
        // precedence over the basic-land exemption (DECISIONS)
        let limit = if restricted {
            1
        } else {
            catalog
                .definition(id)
                .and_then(own_copy_limit)
                .unwrap_or(0)
                .max(u64::from(format.deck.max_copies))
        };
        // CR 100.2a, CR 205.4c (basic land = basic supertype). Restricted cards are never exempt.
        let exempt =
            !restricted && format.deck.basic_land_exempt && facts.is_some_and(|f| f.is_basic_land);
        if !exempt && total > limit {
            all.push(issue(
                DeckIssueCode::TooManyCopies,
                IssueSeverity::Error,
                Some(id),
                format!("{total} copies of {id}, limit {limit}"),
            ));
        }
        let Some(f) = facts else {
            all.push(issue(
                DeckIssueCode::UnknownCard,
                IssueSeverity::Error,
                Some(id),
                format!("{id} is not in the card database"),
            ));
            continue;
        };
        if f.digital_only && !(format.digital_extensions.enabled && policy.allow_digital_only) {
            all.push(issue(
                DeckIssueCode::DigitalOnlyCard,
                IssueSeverity::Error,
                Some(id),
                format!("{id} is digital-only"),
            ));
        }
        match f.support_status {
            SupportStatus::Unsupported => all.push(issue(
                DeckIssueCode::UnsupportedCard,
                action_severity(policy.on_unsupported),
                Some(id),
                unread(catalog, id, "no usable definition"),
            )),
            SupportStatus::Partial => all.push(issue(
                DeckIssueCode::PartialCard,
                action_severity(policy.on_partial),
                Some(id),
                unread(catalog, id, "a partial definition"),
            )),
            SupportStatus::AutoParsed if policy.min_support_status == SupportStatus::Verified => {
                all.push(issue(
                    DeckIssueCode::BelowMinSupport,
                    IssueSeverity::Error,
                    Some(id),
                    format!("{id} is below the minimum support status"),
                ))
            }
            SupportStatus::AutoParsed | SupportStatus::Verified => {}
        }
        let refused = |i: &DeckIssue| {
            i.severity == IssueSeverity::Error && i.card_def_id.as_deref() == Some(id)
        };
        if !all.iter().any(refused)
            && let Some(def) = catalog.definition(id)
        {
            for (entries, section) in [(&deck.main, "main deck"), (&deck.sideboard, "sideboard")] {
                let listed = |e: &DeckEntry| e.count > 0 && e.card_def_id == id;
                if let Some(slot) = entries.iter().position(listed)
                    && outside_deck(def, section == "sideboard", &format.format_id)
                {
                    all.push(issue(
                        DeckIssueCode::NotLegal,
                        IssueSeverity::Error,
                        Some(id),
                        format!(
                            "{id} ({}) can't be in the {section} (entry {})",
                            def.layout.as_str(),
                            slot.saturating_add(1)
                        ),
                    ));
                }
            }
        }
    }
    finish(all)
}

/// Whether `def` can't be a card of a main deck, or of a sideboard if `sideboard`: a token, an
/// emblem or a dungeon (CR 111.1), another card that starts outside the deck, or one that
/// has no characteristics in a library, so that no match could start with it (REQ-ING-008). The
/// personas and intrigue cards of their own `format` are submitted in the sideboard, where
/// `persona_intrigue` judges them.
fn outside_deck(
    def: &fineprint_dsl::card::CardDefinitionDSL,
    sideboard: bool,
    format: &str,
) -> bool {
    use fineprint_dsl::card::LayoutBehavior::{Intrigue, Persona};
    let selected = matches!(
        (def.layout, format),
        (Persona, "persona") | (Intrigue, "intrigue")
    );
    !(sideboard && selected)
        && crate::support::smoke::characteristics(def, crate::zones::ZoneKind::Library).is_err()
}

/// Step 5: split by severity, preserving emission order.
fn finish(all: Vec<DeckIssue>) -> DeckValidationResult {
    let (errors, warnings): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|i| i.severity == IssueSeverity::Error);
    DeckValidationResult {
        valid: errors.is_empty(),
        errors,
        warnings,
    }
}

// CR 701.31a, 701.32a, 701.33a, 701.45a. REQ-DSL-014, REQ-DSL-015.
#[test]
fn req_dsl_015_variant_actions_check_nested_scripts() {
    use serde_json::json;
    let carnival = super::ext_carnival::preset();
    let planar = super::world_tour::preset();
    let schemes = super::raid_boss::preset();
    let regular = super::multiplayer();
    for (id, enabled) in [
        ("native.action.assemble", &carnival),
        ("native.action.assemble_a_device", &carnival),
        ("native.action.open_a_venue", &carnival),
        ("native.action.roll_to_visit_your_venues", &carnival),
        ("native.action.abandon", &schemes),
        ("native.action.set_in_motion", &schemes),
        ("native.action.travel", &planar),
    ] {
        let script = json!({"effect":[{"op":"MAY","body":[
            {"op":"NATIVE_EFFECT", "id":id, "version":1, "params":{}}
        ]}]});
        let mut variants = BTreeSet::new();
        collect_variants(&script, &mut variants);
        for format in [&regular, &planar, &schemes, &carnival] {
            assert_eq!(
                variants.iter().any(|&id| id != format.format_id),
                format.format_id != enabled.format_id
            );
        }
    }
}
