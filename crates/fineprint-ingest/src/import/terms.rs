// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Translate source vocabulary once, where structured source records enter the toolchain.
//! Exact source labels stay scoped to their type lists. The numbers are stable identities,
//! independent of source ordering. New entries must receive new numbers.

use fineprint_dsl::vocab::RulesVocabulary;

pub(crate) fn format(key: &str) -> &str {
    match key {
        "standard" => "core-duel",
        "pioneer" => "frontier-duel",
        "modern" => "open-duel",
        "legacy" => "heritage-duel",
        "vintage" => "archive-duel",
        "commander" => "leader",
        "oathbreaker" => "spell-leader",
        "brawl" => "short-leader",
        "planechase" => "world-tour",
        "archenemy" => "raid-boss",
        "vanguard" => "persona",
        "conspiracy" => "intrigue",
        "unset" => "carnival",
        "two-headed-giant" => "paired-teams",
        _ => key,
    }
}

pub(crate) fn card_type(input: &str) -> &str {
    match input {
        "Planeswalker" => "Luminary",
        "Vanguard" => "Persona",
        "Conspiracy" => "Intrigue",
        _ => input,
    }
}

pub(crate) fn keyword(input: &str) -> &str {
    match input {
        "Empower Jace" => "Empower Ally",
        "For Mirrodin!" => "Arm Reinforcements",
        "Compleated" => "Remade",
        "Open an Attraction" => "Open a Venue",
        "Roll to Visit Your Attractions" => "Roll to Visit Your Venues",
        "Planeswalk" => "Travel",
        "Will of the Planeswalkers" => "Will of the Luminaries",
        _ => input,
    }
}

// Bound per-word lookups even for malformed type lines with repeated types.
pub(super) fn subtype_domains(types: &[String]) -> Vec<String> {
    let mut domains = Vec::new();
    for kind in types {
        if matches!(
            kind.as_str(),
            "Creature" | "Kindred" | "Plane" | "Luminary" | "Artifact" | "Land"
        ) && !domains.contains(kind)
        {
            domains.push(kind.clone());
        }
    }
    domains
}

pub(super) fn type_line_subtypes(types: &[String], right: &str) -> Vec<String> {
    let domains = subtype_domains(types);
    let source = right.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut words = subtype(&domains, &source).split_whitespace().peekable();
    let mut result = Vec::new();
    while let Some(term) = words.next() {
        if term == "Time"
            && words.peek() == Some(&"Lord")
            && domains
                .iter()
                .any(|kind| matches!(kind.as_str(), "Creature" | "Kindred"))
        {
            words.next();
            result.extend(["Time".to_owned(), "Keeper".to_owned()]);
        } else {
            result.push(subtype(&domains, term).to_owned());
        }
    }
    result
}

pub(super) fn subtype<'a>(types: &[String], input: &'a str) -> &'a str {
    for kind in types {
        let mapped = match kind.as_str() {
            "Creature" | "Kindred" => creature(input),
            "Plane" => realm(input),
            "Luminary" => beacon(input),
            "Artifact" => match input {
                "Attraction" => "Venue",
                "Contraption" => "Device",
                "Vibranium" => "Resonantite",
                _ => input,
            },
            "Land" if matches!(input, "Urza’s" | "Urza's") => "Inventor’s",
            _ => input,
        };
        if mapped != input {
            return mapped;
        }
    }
    input
}

pub(crate) fn catalogue(vocab: &mut RulesVocabulary) {
    for ty in &mut vocab.card_types {
        *ty = card_type(ty).to_owned();
    }
    for group in &mut vocab.subtype_groups {
        if group.group == "planeswalker" {
            group.group = "luminary".into();
        }
        for ty in &mut group.card_types {
            *ty = card_type(ty).to_owned();
        }
        for name in &mut group.subtypes {
            *name = subtype(&group.card_types, name).to_owned();
        }
    }
    for entry in vocab
        .keyword_actions
        .iter_mut()
        .chain(&mut vocab.keyword_abilities)
    {
        let label = keyword(&entry.name);
        if label != entry.name {
            entry.id = label.to_ascii_uppercase().replace(' ', "_");
            entry.name = label.to_owned();
        }
    }
    for token in &mut vocab.predefined_tokens {
        for face in &mut token.faces {
            for ty in &mut face.card_types {
                *ty = card_type(ty).to_owned();
            }
            for name in &mut face.subtypes {
                *name = subtype(&face.card_types, name).to_owned();
            }
            face.name = match face.name.as_str() {
                "Phyrexian Token" => "Augmented Token".into(),
                name => subtype(&face.card_types, name).to_owned(),
            };
        }
        if token.name == "Vibranium" {
            token.name = "Resonantite".into();
        }
    }
}

fn creature(input: &str) -> &str {
    match input {
        "Phyrexian" => "Augmented",
        "Eldrazi" => "Voidborn",
        "Time Lord" => "Time Keeper",
        "Myr" => "Gearling",
        "Thopter" => "Rotorling",
        "Sliver" => "Shardling",
        "Saproling" => "Sproutling",
        "Aenar" => "Kin001",
        "Aetherborn" => "Kin002",
        "Andorian" => "Kin003",
        "Astartes" => "Kin004",
        "Atog" => "Kin005",
        "Azra" => "Kin006",
        "Bajoran" => "Kin007",
        "Beeble" => "Kin008",
        "Beholder" => "Kin009",
        "Betazoid" => "Kin010",
        "Blinkmoth" => "Kin011",
        "Bolian" => "Kin012",
        "Borg" => "Kin013",
        "Brikar" => "Kin014",
        "Brushwagg" => "Kin015",
        "Caitian" => "Kin016",
        "Camarid" => "Kin017",
        "Cardassian" => "Kin018",
        "C’tan" | "C'tan" => "Kin019",
        "Custodes" => "Kin020",
        "Cyberman" => "Kin021",
        "Dalek" => "Kin022",
        "Dauthi" => "Kin023",
        "Denobulan" => "Kin024",
        "Drix" => "Kin025",
        "Edosian" => "Kin026",
        "El-Aurian" => "Kin027",
        "Excalbian" => "Kin028",
        "Ferengi" => "Kin029",
        "Gith" => "Kin030",
        "Gorn" => "Kin031",
        "Hirogen" => "Kin032",
        "Homarid" => "Kin033",
        "Illyrian" => "Kin034",
        "Inhuman" => "Kin035",
        "Jem’Hadar" | "Jem'Hadar" => "Kin036",
        "Kavu" => "Kin037",
        "Kelpien" => "Kin038",
        "Kithkin" => "Kin039",
        "Klingon" => "Kin040",
        "Kor" => "Kin041",
        "Kree" => "Kin042",
        "Kwejian" => "Kin043",
        "Lanthanite" => "Kin044",
        "Lhurgoyf" => "Kin045",
        "Licid" => "Kin046",
        "Masticore" => "Kin047",
        "Medusan" => "Kin048",
        "Melkotian" => "Kin049",
        "Metathran" => "Kin050",
        "Moogle" => "Kin051",
        "Na’kuhl" | "Na'kuhl" => "Kin052",
        "Necron" => "Kin053",
        "Noggle" => "Kin054",
        "Ocampa" => "Kin055",
        "Orgg" => "Kin056",
        "Orion" => "Kin057",
        "Pentavite" => "Kin058",
        "Phelddagrif" => "Kin059",
        "Q" => "Kin060",
        "Qu" => "Kin061",
        "Romulan" => "Kin062",
        "Shi’ar" | "Shi'ar" => "Kin063",
        "Skrull" => "Kin064",
        "Slith" => "Kin065",
        "Soltari" => "Kin066",
        "Surrakar" => "Kin067",
        "Talaxian" => "Kin068",
        "Talosian" => "Kin069",
        "Tamarian" => "Kin070",
        "Tellarite" => "Kin071",
        "Tetravite" => "Kin072",
        "Thalakos" => "Kin073",
        "Tholian" => "Kin074",
        "Thrull" => "Kin075",
        "Tiefling" => "Kin076",
        "Tosk" => "Kin077",
        "Tribble" => "Kin078",
        "Trill" => "Kin079",
        "Triskelavite" => "Kin080",
        "Tyranid" => "Kin081",
        "Utrom" => "Kin082",
        "Vau-N’Akat" | "Vau-N'Akat" => "Kin083",
        "Vedalken" => "Kin084",
        "Volver" => "Kin085",
        "Vorta" => "Kin086",
        "Vulcan" => "Kin087",
        "Xindi" => "Kin088",
        "Zubera" => "Kin089",
        _ => input,
    }
}

fn beacon(input: &str) -> &str {
    match input {
        "Ajani" => "Beacon001",
        "Aminatou" => "Beacon002",
        "Angrath" => "Beacon003",
        "Arlinn" => "Beacon004",
        "Arzakon" => "Beacon005",
        "Ashiok" => "Beacon006",
        "Bahamut" => "Beacon007",
        "Basri" => "Beacon008",
        "Bolas" => "Beacon009",
        "Calix" => "Beacon010",
        "Chandra" => "Beacon011",
        "Comet" => "Beacon012",
        "Dack" => "Beacon013",
        "Dakkon" => "Beacon014",
        "Daretti" => "Beacon015",
        "Davriel" => "Beacon016",
        "Dellian" => "Beacon017",
        "Dihada" => "Beacon018",
        "Domri" => "Beacon019",
        "Dovin" => "Beacon020",
        "Dyfed" => "Beacon021",
        "Ellywick" => "Beacon022",
        "Elminster" => "Beacon023",
        "Elspeth" => "Beacon024",
        "Estrid" => "Beacon025",
        "Feroz" => "Beacon026",
        "Freyalise" => "Beacon027",
        "Garruk" => "Beacon028",
        "Gideon" => "Beacon029",
        "Greensleeves" => "Beacon030",
        "Grist" => "Beacon031",
        "Guff" => "Beacon032",
        "Huatli" => "Beacon033",
        "Jace" => "Beacon034",
        "Jared" => "Beacon035",
        "Jaya" => "Beacon036",
        "Jeska" => "Beacon037",
        "Kaito" => "Beacon038",
        "Karn" => "Beacon039",
        "Kasmina" => "Beacon040",
        "Kaya" => "Beacon041",
        "Kiora" => "Beacon042",
        "Koth" => "Beacon043",
        "Liliana" => "Beacon044",
        "Lolth" => "Beacon045",
        "Lukka" => "Beacon046",
        "Minsc" => "Beacon047",
        "Mordenkainen" => "Beacon048",
        "Nahiri" => "Beacon049",
        "Narset" => "Beacon050",
        "Niko" => "Beacon051",
        "Nissa" => "Beacon052",
        "Nixilis" => "Beacon053",
        "Oko" => "Beacon054",
        "Quintorius" => "Beacon055",
        "Ral" => "Beacon056",
        "Rowan" => "Beacon057",
        "Saheeli" => "Beacon058",
        "Samut" => "Beacon059",
        "Sarkhan" => "Beacon060",
        "Serra" => "Beacon061",
        "Sifa" => "Beacon062",
        "Sivitri" => "Beacon063",
        "Sorin" => "Beacon064",
        "Szat" => "Beacon065",
        "Tamiyo" => "Beacon066",
        "Tasha" => "Beacon067",
        "Teferi" => "Beacon068",
        "Teyo" => "Beacon069",
        "Tezzeret" => "Beacon070",
        "Thomil" => "Beacon071",
        "Tibalt" => "Beacon072",
        "Tyvar" => "Beacon073",
        "Ugin" => "Beacon074",
        "Urza" => "Beacon075",
        "Venser" => "Beacon076",
        "Vivien" => "Beacon077",
        "Vraska" => "Beacon078",
        "Vronos" => "Beacon079",
        "Will" => "Beacon080",
        "Windgrace" => "Beacon081",
        "Worzel" => "Beacon082",
        "Wrenn" => "Beacon083",
        "Xenagos" => "Beacon084",
        "Yanggu" => "Beacon085",
        "Yanling" => "Beacon086",
        "Zariel" => "Beacon087",
        _ => input,
    }
}

fn realm(input: &str) -> &str {
    match input {
        "The Abyss" => "Realm001",
        "Alara" => "Realm002",
        "Alfava Metraxis" => "Realm003",
        "Amonkhet" => "Realm004",
        "Androzani Minor" => "Realm005",
        "Antausia" => "Realm006",
        "Apalapucia" => "Realm007",
        "Arcavios" => "Realm008",
        "Arkhos" => "Realm009",
        "Avishkar" => "Realm010",
        "Azgol" => "Realm011",
        "Belenon" => "Realm012",
        "Bolas’s Meditation Realm" | "Bolas's Meditation Realm" => "Realm013",
        "Capenna" => "Realm014",
        "Cridhe" => "Realm015",
        "The Dalek Asylum" => "Realm016",
        "Darillium" => "Realm017",
        "Dominaria" => "Realm018",
        "Earth" => "Realm019",
        "Echoir" => "Realm020",
        "Eldraine" => "Realm021",
        "Equilor" => "Realm022",
        "Ergamon" => "Realm023",
        "Fabacin" => "Realm024",
        "Fiora" => "Realm025",
        "Gallifrey" => "Realm026",
        "Gargantikar" => "Realm027",
        "Gobakhan" => "Realm028",
        "Horsehead Nebula" => "Realm029",
        "Ikoria" => "Realm030",
        "Innistrad" => "Realm031",
        "Iquatana" => "Realm032",
        "Ir" => "Realm033",
        "Ixalan" => "Realm034",
        "Kaldheim" => "Realm035",
        "Kamigawa" => "Realm036",
        "Kandoka" => "Realm037",
        "Karsus" => "Realm038",
        "Kephalai" => "Realm039",
        "Kinshala" => "Realm040",
        "Kolbahan" => "Realm041",
        "Kylem" => "Realm042",
        "Kyneth" => "Realm043",
        "The Library" => "Realm044",
        "Lorwyn" => "Realm045",
        "Luvion" => "Realm046",
        "Mars" => "Realm047",
        "Mercadia" => "Realm048",
        "Mirrodin" => "Realm049",
        "Moag" => "Realm050",
        "Mongseng" => "Realm051",
        "Moon" => "Realm052",
        "Muraganda" => "Realm053",
        "Necros" => "Realm054",
        "New Earth" => "Realm055",
        "New Phyrexia" => "Realm056",
        "Outside Mutter’s Spiral" | "Outside Mutter's Spiral" => "Realm057",
        "Phyrexia" => "Realm058",
        "Pyrulea" => "Realm059",
        "Rabiah" => "Realm060",
        "Rath" => "Realm061",
        "Ravnica" => "Realm062",
        "Regatha" => "Realm063",
        "Segovia" => "Realm064",
        "Serra’s Realm" | "Serra's Realm" => "Realm065",
        "Shadowmoor" => "Realm066",
        "Shandalar" => "Realm067",
        "Shenmeng" => "Realm068",
        "Skaro" => "Realm069",
        "Spacecraft" => "Realm070",
        "Tarkir" => "Realm071",
        "Theros" => "Realm072",
        "Time" => "Realm073",
        "Trenzalore" => "Realm074",
        "Ulgrotha" => "Realm075",
        "Unknown Planet" => "Realm076",
        "Valla" => "Realm077",
        "Vryn" => "Realm078",
        "Wildfire" => "Realm079",
        "Xerex" => "Realm080",
        "Zendikar" => "Realm081",
        "Zhalfir" => "Realm082",
        _ => input,
    }
}

// Match the structured subtype first. Several singular labels already end in s.
fn push_creature(output: &mut String, term: &str) -> bool {
    let label = creature(term);
    if label != term {
        output.push_str(label);
        return true;
    }
    let singular = match term {
        "Cybermen" => "Cyberman",
        "Drixes" => "Drix",
        "Lhurgoyves" => "Lhurgoyf",
        _ => match term.strip_suffix('s') {
            Some(base) => base,
            None => return false,
        },
    };
    let label = creature(singular);
    if label == singular {
        return false;
    }
    output.push_str(label);
    output.push('s');
    true
}

// A subtype word is also a possible name. Only normalize the
// adjective immediately before the corresponding card type.
fn luminary_modifier(after: &str) -> bool {
    let Some(tail) = after.strip_prefix(' ') else {
        return false;
    };
    let end = tail
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(tail.len());
    matches!(
        &tail[..end],
        "planeswalker"
            | "planeswalkers"
            | "Planeswalker"
            | "Planeswalkers"
            | "luminary"
            | "luminaries"
    )
}

// A card or a beheld object is described by its subtype alone. The label is capitalized, so an
// ordinary word never matches.
fn luminary_noun(output: &str, after: &str) -> bool {
    let card = after.strip_prefix(" card").is_some_and(|rest| {
        !rest
            .trim_start_matches('s')
            .starts_with(char::is_alphanumeric)
    });
    let before = output
        .strip_suffix(" a ")
        .or_else(|| output.strip_suffix(" an "));
    card || before.is_some_and(|text| text.ends_with("ehold"))
}

// CR 205.3i. These land subtypes are printed with a possessive one, as on the type line.
fn land_possessive<'t>(term: &str, after: &'t str) -> Option<(&'static str, &'t str)> {
    let rest = after
        .strip_prefix("'s ")
        .or_else(|| after.strip_prefix("’s "))
        .filter(|_| term == "Urza")?;
    ["Mine", "Power-Plant", "Tower"]
        .iter()
        .any(|kind| {
            rest.strip_prefix(kind)
                .is_some_and(|tail| !tail.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
        .then_some(("Inventor’s ", rest))
}

/// Normalize complete source terms without touching card names or words that
/// merely contain the same letters. Punctuation and whitespace stay intact.
pub(super) fn rules_text(text: &str, name: &str) -> String {
    const PHRASES: &[(&str, &str)] = &[
        ("For Mirrodin!", "Arm Reinforcements"),
        ("Empower Jace", "Empower Ally"),
        ("empower Jace", "empower ally"),
        ("Open an Attraction", "Open a Venue"),
        ("open an Attraction", "open a Venue"),
    ];
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        // The untap symbol shares its letter with a subtype.
        if let Some(after) = rest.strip_prefix("{Q}") {
            output.push_str("{Q}");
            rest = after;
            continue;
        }
        if !word(ch) {
            output.push(ch);
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        if let Some((after, label)) = std::iter::once((name, name))
            .chain(PHRASES.iter().copied())
            .filter(|(source, _)| !source.is_empty())
            .find_map(|(source, label)| {
                rest.strip_prefix(source)
                    .filter(|after| !after.starts_with(word))
                    .map(|after| (after, label))
            })
        {
            output.push_str(label);
            rest = after;
            continue;
        }
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (term, after) = rest.split_at(end);
        // Prefer complete multiword and punctuated labels to individual words.
        let compound = if term == "Time" && after.starts_with(' ') {
            let next = &after[1..];
            end + 1 + next.find(|c| !word(c)).unwrap_or(next.len())
        } else {
            // A source label contains at most two internal separators. Avoid
            // rescanning a long chain of hyphenated words for every component.
            rest.char_indices()
                .filter(|(_, c)| !word(*c))
                .take(3)
                .enumerate()
                .find_map(|(index, (offset, c))| {
                    (index == 2 || !matches!(c, '’' | '\'' | '-')).then_some(offset)
                })
                .unwrap_or(rest.len())
        };
        let phrase = rest[..compound].trim_end_matches(['’', '\'', '-']);
        let base = phrase
            .strip_suffix("'s")
            .or_else(|| phrase.strip_suffix("’s"))
            .unwrap_or(phrase);
        if let Some((label, after)) = land_possessive(term, after) {
            output.push_str(label);
            rest = after;
            continue;
        }
        let noun =
            luminary_modifier(&rest[base.len()..]) || luminary_noun(&output, &rest[base.len()..]);
        if noun && beacon(base) != base {
            output.push_str(beacon(base));
            rest = &rest[base.len()..];
            continue;
        }
        if push_creature(&mut output, base) {
            rest = &rest[base.len()..];
            continue;
        }
        output.push_str(match term {
            "planeswalker" => "luminary",
            "planeswalkers" => "luminaries",
            "Planeswalkers" => "Luminaries",
            "planeswalk" => "travel",
            "planeswalks" => "travels",
            "planeswalked" => "traveled",
            "commander" => "leader",
            "commanders" => "leaders",
            "Attraction" => "Venue",
            "Attractions" => "Venues",
            "Contraption" => "Device",
            "Contraptions" => "Devices",
            "Vibranium" => "Resonantite",
            _ => keyword(card_type(term)),
        });
        rest = after;
    }
    output
}

#[cfg(test)]
mod tests {
    use crate::import::normalize::normalize_card;
    use serde_json::json;

    #[test]
    fn req_ing_002_luminary_subtype_scope() {
        for suffix in [" planeswalker.", " planeswalkers you control", " luminary"] {
            assert!(super::luminary_modifier(suffix));
        }
        for suffix in [
            "",
            " planeswalking",
            " planeswalker2",
            " planeswalkers_more",
            "'s planeswalker",
        ] {
            assert!(!super::luminary_modifier(suffix));
        }
        assert_eq!(
            super::rules_text("Alpha planeswalker, Alpha planeswalkers.", "Quartz"),
            "Alpha luminary, Alpha luminaries."
        );
    }

    // REQ-ING-002, REQ-ING-004: translate labels without changing names or symbols.
    #[test]
    fn complete_creature_terms_in_rules_text() {
        assert_eq!(
            super::rules_text(
                "Myr Lab, Myr’s Myrs; Thopters, Time Lords. C’tan, C'tan, El-Aurians, Vau-N’Akat. {Q} Myriad.",
                "Myr Lab"
            ),
            "Myr Lab, Gearling’s Gearlings; Rotorlings, Time Keepers. Kin019, Kin019, Kin027s, Kin083. {Q} Myriad."
        );
    }

    // REQ-ING-004, REQ-ING-006: subtype references become self triggers after import.
    #[test]
    fn imported_creature_self_triggers() {
        use crate::{grammar::Grammar, tokenize::TokenizerConfig};
        use fineprint_dsl::{
            text::{NameRefKind, TextToken},
            vocab::RulesVocabulary,
        };
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (source, target) in [
            ("Myr", "Gearling"),
            ("Time Lord", "Time Keeper"),
            ("Jem’Hadar", "Kin036"),
            ("El-Aurian", "Kin027"),
        ] {
            let record = normalize_card(&json!({
                "oracle_id":"00000000-0000-4000-8000-000000000001",
                "layout":"normal", "name":"Synthetic probe", "mana_cost":"{1}",
                "type_line":format!("Creature — {source}"),
                "oracle_text":format!("When this {source} enters, draw a card.")
            }))
            .unwrap();
            assert_eq!(record.faces[0].subtypes.join(" "), target);
            assert_eq!(
                record.faces[0].rules_text.as_deref(),
                Some(format!("When this {target} enters, draw a card.").as_str())
            );
            let parsed = grammar.parse(&record);
            assert!(
                parsed.faces[0].abilities[0]
                    .body
                    .tokens
                    .tokens()
                    .iter()
                    .any(|t| matches!(
                        t,
                        TextToken::NameRef {
                            kind: NameRefKind::SelfRef,
                            ..
                        }
                    ))
            );
            assert!(parsed.fully_parsed(), "{parsed:?}");
            let node = serde_json::to_value(&parsed.abilities[0][0].ast[0]).unwrap();
            assert_eq!(node["trigger"]["event"]["subject"]["ref"], "SELF");
            assert_eq!(node["effect"][0]["op"], "DRAW");
        }
    }

    // REQ-ING-002: a subtype that stands for a card, a beheld object or a land kind is translated.
    #[test]
    fn req_ing_002_nouns_and_possessives_use_the_shared_labels() {
        for (source, target) in [
            ("Reveal an Ajani card.", "Reveal an Beacon001 card."),
            ("You may behold an Ajani.", "You may behold an Beacon001."),
            ("Urza's Minefield", "Urza's Minefield"),
            ("Ajani cardinal", "Ajani cardinal"),
            ("You see an Ajani.", "You see an Ajani."),
        ] {
            assert_eq!(super::rules_text(source, "Quartz"), target);
        }
        // The three land subtypes that follow the possessive one (CR 205.3i).
        for kind in ["Mine", "Power-Plant", "Tower"] {
            assert_eq!(
                super::rules_text(&format!("If you control an Urza's {kind}"), "Quartz"),
                format!("If you control an Inventor’s {kind}")
            );
        }
    }

    // REQ-ING-002, REQ-DSL-014: source records and the generated vocabulary share labels.
    #[test]
    fn structured_source_terms_and_rules_text_share_identifiers() {
        let mut sample = json!({
            "oracle_id":"00000000-0000-4000-8000-000000000001",
            "layout":"vanguard", "name":"Synthetic subject",
            "type_line":"Planeswalker — Test",
            "oracle_text":"Target planeswalker.\nOpen an Attraction. Noncommander.",
            "keywords":["Open an Attraction"],
            "legalities":{"standard":"legal","modern":"not_legal"}
        });
        let record = normalize_card(&sample).unwrap();
        assert_eq!(record.layout, "persona");
        assert_eq!(record.faces[0].card_types, ["Luminary"]);
        assert_eq!(record.faces[0].subtypes, ["Test"]);
        assert_eq!(
            record.faces[0].rules_text.as_deref(),
            Some("Target luminary.\nOpen a Venue. Noncommander.")
        );
        assert_eq!(record.keywords, ["Open a Venue"]);
        assert_eq!(record.legalities["core-duel"], "legal");
        assert_eq!(record.legalities["open-duel"], "not_legal");
        sample["type_line"] = json!("Creature — Time Lord Doctor");
        let mixed = normalize_card(&sample).unwrap();
        assert_eq!(mixed.faces[0].subtypes, ["Time", "Keeper", "Doctor"]);
        sample["legalities"]["open-duel"] = json!("legal");
        assert!(normalize_card(&sample).is_err());
    }
}
