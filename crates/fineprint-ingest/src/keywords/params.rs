// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use fineprint_dsl::{mana::ManaCostDSL, vocab::RulesVocabulary};
use pest::Parser;
use pest_derive::Parser;
use serde_json::{Value, json};

#[derive(Parser)]
#[grammar = "keywords/parameters.pest"]
struct Parameters;

fn number(text: &str) -> Option<u64> {
    Parameters::parse(Rule::quantity, text).ok()?;
    text.parse().ok().filter(|n| *n < (1_u64 << 53))
}

fn count(text: &str) -> Option<u64> {
    number(text).filter(|n| *n > 0)
}

// Probe only the next comma-delimited field. In activated abilities the last
// cost can be followed by the effect, while a final sentence may end in a period.
pub(super) fn cost_continuation(field: &str) -> bool {
    let field = field.split_once(':').map_or(field, |(cost, _)| cost).trim();
    let field = field.strip_suffix('.').unwrap_or(field);
    let field = field.to_ascii_lowercase();
    Parameters::parse(Rule::costs, &field).is_ok()
        || ([
            "sacrifice ",
            "discard ",
            "exile ",
            "return ",
            "tap ",
            "reveal ",
            "pay ",
            "mill ",
            "blight ",
        ]
        .iter()
        .any(|prefix| field.starts_with(prefix))
            && crate::grammar::keyword_payments(&field).is_some())
}

fn costs(text: &str) -> Option<Vec<Value>> {
    basic_costs(text).or_else(|| crate::grammar::keyword_payments(text))
}

fn basic_costs(text: &str) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for p in Parameters::parse(Rule::costs, text)
        .ok()?
        .next()?
        .into_inner()
    {
        out.push(match p.as_rule(){
            Rule::life => json!({"cost":"PAY_LIFE","amount":{"LITERAL":number(p.into_inner().next()?.as_str())?}}),
            Rule::evidence => json!({"cost":"COLLECT_EVIDENCE","n":{"LITERAL":count(p.into_inner().next()?.as_str())?}}),
            Rule::discard => json!({"cost":"DISCARD","selector":{"zones":["HAND"]},"count":{"LITERAL":1}}),
            Rule::sacrifice => json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}),
            Rule::tap => json!({"cost":"TAP_SOURCE"}),
            Rule::mana => {
                let mana = p.as_str().to_ascii_uppercase();
                ManaCostDSL::parse(&mana).ok()?;
                json!({"cost":"PAY_MANA","mana":mana})
            }
            Rule::EOI => break,
            _ => return None,
        });
    }
    Some(out)
}

fn cost(text: &str) -> Option<Value> {
    let mut list = costs(text)?;
    if list.len() == 1 {
        list.pop()
    } else {
        Some(json!({"cost":"COMPOSITE","costs":list}))
    }
}

const COLORS: [&str; 5] = ["white", "blue", "black", "red", "green"];

fn has_color(name: &str) -> Value {
    json!({"pred":"HAS_COLOR","value":{"name":name}})
}

// The quality describes the source being tested, so referencing SELF's color count
// would check the wrong object. Express exactly-one in terms of selector predicates.
fn color_count(word: &str) -> Value {
    let mut pairs = Vec::new();
    for (i, a) in COLORS.iter().enumerate() {
        for b in &COLORS[i + 1..] {
            pairs.push(json!({"op":"AND","conditions":[has_color(a),has_color(b)]}));
        }
    }
    let any = json!({"op":"OR","conditions":COLORS.map(has_color)});
    let many = json!({"op":"OR","conditions":pairs});
    match word {
        "colorless" => json!({"op":"NOT","condition":any}),
        "multicolored" => many,
        _ => json!({"op":"AND","conditions":[any,{"op":"NOT","condition":many}]}),
    }
}

fn article(text: &str) -> &str {
    text.strip_prefix("a ")
        .or_else(|| text.strip_prefix("an "))
        .unwrap_or(text)
}

fn quality(vocab: &RulesVocabulary, text: &str) -> Option<Value> {
    let word = article(text.trim());
    Parameters::parse(Rule::single, word).ok()?;
    if COLORS.contains(&word) {
        return Some(has_color(word));
    }
    if matches!(word, "colorless" | "monocolored" | "multicolored") {
        return Some(color_count(word));
    }
    let singular = match word {
        "sorceries" => "sorcery",
        "luminaries" => "luminary",
        _ => word.strip_suffix('s').unwrap_or(word),
    };
    for (key, names) in [
        ("HAS_CARD_TYPE", &vocab.card_types),
        ("HAS_SUPERTYPE", &vocab.supertypes),
    ] {
        if let Some(name) = names.iter().find(|v| v.eq_ignore_ascii_case(singular)) {
            return Some(json!({"pred":key,"value":{"name":name}}));
        }
    }
    // Use the selector lexicon for irregular plurals, then verify
    // the exact term against this binder's own vocabulary.
    let alias = crate::grammar::subtype_term(word);
    let subtype = vocab
        .subtype_groups
        .iter()
        .flat_map(|g| &g.subtypes)
        .find(|n| {
            n.eq_ignore_ascii_case(word)
                || alias.is_some_and(|a| n.as_str() == a)
                || (alias.is_none() && n.eq_ignore_ascii_case(singular))
        })?;
    Some(json!({"pred":"HAS_SUBTYPE","value":{"name":subtype}}))
}

// Enchant uses an object selector, except for the dedicated player form.
// Scope adjectives, alternatives and controller restrictions to the same host.
fn enchant(vocab: &RulesVocabulary, text: &str) -> Option<Value> {
    match text {
        "player" => return Some(json!({"player":true})),
        "opponent" => return Some(json!({"player":{"ref":"EACH_OPPONENT"}})),
        _ => {}
    }
    if let Some(single) = quality(vocab, text) {
        return Some(single);
    }
    // CR 702.5a, 303.4c. A card outside the battlefield and a
    // permanent have different candidate domains. Preserve the restriction
    // when the Aura enters and whenever legality is checked again.
    if let Some(kind) = text.strip_suffix(" card in a graveyard") {
        let mut filter = crate::grammar::typed_host(kind)?;
        filter["zones"] = json!(["GRAVEYARD"]);
        return Some(filter);
    }
    if let Some(noun) = text.strip_suffix(" with another aura attached to it") {
        let mut filter = crate::grammar::permanent_filter(noun, false)?;
        filter.as_object_mut()?.remove("zones");
        return Some(
            json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,
            {"pred":"HAS_DESIGNATION","kind":"OTHER_AURA"}]}),
        );
    }
    if let Some(noun) = text
        .strip_prefix("noncommander ")
        .or_else(|| text.strip_prefix("nonleader "))
    {
        let mut filter = crate::grammar::permanent_filter(noun, false)?;
        filter.as_object_mut()?.remove("zones");
        return Some(
            json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,
            {"op":"NOT","condition":{"pred":"HAS_DESIGNATION","kind":"LEADER"}}]}),
        );
    }
    crate::grammar::live_permanent_filter(text, false)
}

fn qualities(vocab: &RulesVocabulary, text: &str, protection: bool) -> Option<Vec<Value>> {
    let mut from = vec![];
    for item in Parameters::parse(Rule::qualities, text)
        .ok()?
        .next()?
        .into_inner()
        .filter(|p| p.as_rule() == Rule::item)
    {
        let term = item.as_str();
        match term {
            "everything" if protection => from.push(json!("EVERYTHING")),
            "each color" => from.extend(COLORS.map(has_color)),
            "each of your opponents" if protection => {
                from.push(json!({"player":{"ref":"EACH_OPPONENT"}}))
            }
            _ if term.starts_with("mana value ") => {
                let amount = term.strip_prefix("mana value ")?;
                let (value, cmp) = if let Some(n) = amount.strip_suffix(" or less") {
                    (n, "LE")
                } else if let Some(n) = amount.strip_suffix(" or greater") {
                    (n, "GE")
                } else {
                    (amount, "EQ")
                };
                from.push(
                    json!({"pred":"MANA_VALUE","cmp":cmp,"value":{"LITERAL":number(value)?}}),
                );
            }
            _ if term.ends_with(" creatures") => {
                let adjective = term.strip_suffix(" creatures")?;
                let qualifier = if let Some(noun) = adjective.strip_prefix("non-") {
                    json!({"op":"NOT","condition":quality(vocab,noun)?})
                } else {
                    quality(vocab, adjective)?
                };
                from.push(json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},qualifier]}));
            }
            _ => from.push(quality(vocab, term)?),
        }
    }
    (!from.is_empty()).then_some(from)
}

// Narrow instruction/activated-ability forms for embedded parameters. Leave
// unmatched bodies for the general grammar, never manufacture an effect.
fn effect(text: &str) -> Option<Value> {
    let n = match text {
        "draw a card" => 1,
        _ => number(text.strip_prefix("draw ")?.strip_suffix(" cards")?)?,
    };
    Some(json!([{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":n}}]))
}

fn object(text: &str) -> Option<Value> {
    match text {
        "~" => Some(json!({"ref":"SELF"})),
        "target creature" | "target permanent" | "target land" => {
            Some(json!({"ref":"TARGET","slot":0}))
        }
        _ => None,
    }
}

fn dash(text: &str) -> Option<(&str, &str)> {
    text.split_once(['—', '-'])
        .map(|(a, b)| (a.trim(), b.trim()))
}

pub(super) fn params(
    vocab: &RulesVocabulary,
    id: &str,
    text: &str,
    instance: &str,
) -> Option<Value> {
    Some(match id {
        "VANISHING" | "MAYHEM" | "HEXPROOF" | "EXERT" | "HARNESS" if text.is_empty() => json!({}),
        "ABSORB" | "ADAPT" | "AFFLICT" | "AFTERLIFE" | "AMPLIFY" | "ANNIHILATOR" | "BACKUP"
        | "BLOODTHIRST" | "BOLSTER" | "BUSHIDO" | "CASUALTY" | "COLLECT_EVIDENCE" | "CREW"
        | "DEVOUR" | "DREDGE" | "ENDURE" | "FABRICATE" | "FADING" | "FIREBENDING" | "FRENZY"
        | "GRAFT" | "HIDEAWAY" | "MOBILIZE" | "MODULAR" | "MONSTROSITY" | "POISONOUS"
        | "RAMPAGE" | "RENOWN" | "RIPPLE" | "SADDLE" | "SCRY" | "SOULSHIFT" | "SUPPORT"
        | "SURVEIL" | "TEAMWORK" | "TOXIC" | "TRIBUTE" | "VANISHING" => json!({"n":count(text)?}),
        // CR 702.29a, 702.29e. The search quality constrains every
        // candidate in the controller's library, not the discarded card.
        "CYCLING" => {
            if let Some((types, rest)) = text.split_once("cycling") {
                let conditions = types
                    .split(' ')
                    .map(|word| quality(vocab, word))
                    .collect::<Option<Vec<_>>>()?;
                let mut selector = match conditions.as_slice() {
                    [one] => one.clone(),
                    [_, _, ..] => json!({"op":"AND","conditions":conditions}),
                    _ => return None,
                };
                selector["zones"] = json!(["LIBRARY"]);
                let payment = rest.trim_start().strip_prefix('—').unwrap_or(rest).trim();
                json!({"cost":cost(payment)?,"quality":selector})
            } else {
                json!({"cost":cost(text)?})
            }
        }
        "AURA_SWAP"
        | "BEAM_ME_UP"
        | "CLEAVE"
        | "CUMULATIVE_UPKEEP"
        | "DISGUISE"
        | "ECHO"
        | "EMBALM"
        | "EMERGE"
        | "ENCORE"
        | "ETERNALIZE"
        | "FORTIFY"
        | "LEVEL_UP"
        | "MAYHEM"
        | "MIRACLE"
        | "MORE_THAN_MEETS_THE_EYE"
        | "MORPH"
        | "MUTATE"
        | "NINJUTSU"
        | "OUTLAST"
        | "POWER_UP"
        | "PROWL"
        | "RECONFIGURE"
        | "RECOVER"
        | "REPLICATE"
        | "SCAVENGE"
        | "SNEAK"
        | "SPECTACLE"
        | "SURGE"
        | "TRANSFIGURE"
        | "TRANSMUTE"
        | "UNEARTH"
        | "WEB_SLINGING" => json!({"cost":cost(text)?}),
        "FLASHBACK" if text.contains(". ~ costs {x} less to cast this way, where x is ") => {
            let (fee, meaning) =
                text.split_once(". ~ costs {x} less to cast this way, where x is ")?;
            let kind = meaning
                .strip_prefix("the greatest mana value of a ")?
                .strip_suffix(" you own on the battlefield or in the command zone")?;
            if !matches!(kind, "leader" | "commander") {
                return None;
            }
            json!({"cost":costs(fee)?,"discountByGreatestManaValue":{
            "zones":["BATTLEFIELD","COMMAND"],"op":"AND","conditions":[
                {"pred":"HAS_DESIGNATION","kind":"LEADER"},
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}
            ]}})
        }
        "BESTOW" | "BLITZ" | "BUYBACK" | "DASH" | "DISTURB" | "ENTWINE" | "ESCALATE" | "ESCAPE"
        | "EVOKE" | "FLASHBACK" | "FORETELL" | "FREERUNNING" | "HARMONIZE" | "KICKER"
        | "MADNESS" | "OFFSPRING" | "OVERLOAD" | "PLOT" | "SQUAD" | "WARD" | "WARP" => {
            json!({"cost":costs(text)?})
        }
        "SUSPEND" if text.ends_with(". x can't be 0") || text.ends_with(". x can't be zero") => {
            let (price, _) = text.split_once(". x can't be ")?;
            let (n, fee) = dash(price)?;
            if n != "x" || !fee.contains("{x}") {
                return None;
            }
            let fee = cost(fee)?;
            if fee["cost"] != "PAY_MANA" {
                return None;
            }
            json!({"n":1,"cost":fee,"counterCountFromX":true})
        }
        "AWAKEN" | "REINFORCE" | "SUSPEND" | "IMPENDING" => {
            let (n, c) = dash(text)?;
            let c = if id == "IMPENDING" {
                json!(costs(c)?)
            } else {
                cost(c)?
            };
            json!({"n":count(n)?,"cost":c})
        }
        "EQUIP" => {
            let (text, tail) = text.split_at(text.find(". ").unwrap_or(text.len()));
            let mut equipment = if let Some(c) = text.strip_prefix("luminary ") {
                json!({"cost":costs(c)?,"luminary":true})
            } else if let Some(payment) = costs(text) {
                // CR 702.6a. A multiword cost can start with a payment
                // verb. Consume it before considering a target restriction.
                json!({"cost":payment})
            } else {
                let (restriction, payment) = text
                    .split_once('—')
                    .or_else(|| text.find(" {").map(|i| text.split_at(i)))?;
                let q = restriction.trim();
                let selector = if matches!(q, "leader" | "commander") {
                    json!({"pred":"HAS_DESIGNATION","kind":"LEADER"})
                } else {
                    quality(vocab, q).or_else(|| crate::grammar::live_permanent_filter(q, false))?
                };
                json!({"cost":costs(payment.trim())?,"restriction":selector})
            };
            if !tail.is_empty() {
                crate::grammar::equipment_terms(tail, &mut equipment)?;
            }
            equipment
        }
        "BOAST" | "EXHAUST" => {
            let (c, body) = text.split_once(':')?;
            json!({"cost":cost(c.trim())?,"effect":effect(body.trim())?})
        }
        "FORECAST" | "INFINITY" | "MAX_SPEED" | "SOLVED" => {
            let (c, body) = text.split_once(':')?;
            json!({"ability":{"kind":"ACTIVATED","abilityId":format!("{instance}.body"),"cost":costs(c.trim())?,"effect":effect(body.trim())?}})
        }
        "HEXPROOF" if text == "from activated and triggered abilities" => {
            json!({"abilitiesOnly":true})
        }
        "PROTECTION" | "HEXPROOF" => json!({"from":qualities(vocab,text,id=="PROTECTION")?}),
        "ENCHANT" => json!({"object":enchant(vocab,text)?}),
        "AFFINITY" => {
            // CR 702.41a. The expansion appends the controller test
            // to the entire quality, including disjunctive predicates.
            let noun = text.strip_prefix("for ")?;
            let filter =
                quality(vocab, noun).or_else(|| crate::grammar::permanent_filter(noun, false))?;
            json!({"quality":filter})
        }
        "CHAMPION" | "OFFERING" | "BEHOLD" => json!({"quality":quality(vocab,text)?}),
        "LANDWALK" => {
            // CR 702.14a, c. All qualifications refer to one land.
            // "Land" itself is implicit in the keyword expansion.
            let (prefix, subtype) = text
                .rsplit_once(' ')
                .map_or((None, text), |(a, b)| (Some(a), b));
            let mut types = vec![];
            if let Some(prefix) = prefix {
                let (word, negative) = prefix
                    .strip_prefix("non")
                    .map_or((prefix, false), |n| (n, true));
                let mut term = if let Some(value) = vocab
                    .supertypes
                    .iter()
                    .find(|n| n.eq_ignore_ascii_case(word))
                {
                    json!({"kind":"SUPERTYPE","value":value})
                } else {
                    let value = vocab
                        .card_types
                        .iter()
                        .find(|n| n.eq_ignore_ascii_case(word) && word != "land")?;
                    json!({"kind":"TYPE","value":value})
                };
                if negative {
                    term["not"] = json!(true);
                }
                types.push(term);
            }
            if subtype != "land" || prefix.is_none() {
                let name = vocab
                    .subtype_groups
                    .iter()
                    .find(|g| g.group == "land")?
                    .subtypes
                    .iter()
                    .find(|s| s.eq_ignore_ascii_case(subtype))?;
                types.push(json!(name));
            }
            json!({"types":types})
        }
        "GIFT" => {
            let kind = article(text).to_ascii_uppercase().replace(' ', "_");
            if !matches!(
                kind.as_str(),
                "FOOD" | "CARD" | "TAPPED_FISH" | "EXTRA_TURN" | "TREASURE" | "OCTOPUS"
            ) {
                return None;
            }
            json!({"kind":kind})
        }
        "COMPANION" if !text.is_empty() => json!({"condition":text}),
        "CRAFT" | "SPLICE" => {
            let prefix = if id == "CRAFT" { "with " } else { "onto " };
            let (q, c) = text.strip_prefix(prefix)?.split_once(' ')?;
            if id == "CRAFT" {
                json!({"materials":[quality(vocab,q)?],"cost":cost(c)?})
            } else {
                json!({"quality":quality(vocab,q)?,"cost":cost(c)?})
            }
        }
        "PROTOTYPE" => {
            let (c, pt) = dash(text)?;
            let (p, t) = pt.split_once('/')?;
            json!({"cost":cost(c)?,"power":number(p)?,"toughness":number(t)?})
        }
        "TRAMPLE" if text == "over luminaries" => json!({"overLuminaries":true}),
        "AIRBEND" | "ASSIMILATE" | "DETAIN" | "HEAL" | "SUSPECT" | "EXERT" | "HARNESS" => {
            json!({"objects":object(text)?})
        }
        "DOUBLE" | "TRIPLE" => {
            let (what, target) = text.strip_prefix("the ")?.split_once(" of ")?;
            if !matches!(what, "power" | "toughness") {
                return None;
            }
            json!({"what":what.to_ascii_uppercase(),"objects":object(target)?})
        }
        "EARTHBEND" => {
            let (target, n) = text.rsplit_once(' ')?;
            json!({"objects":object(target)?,"n":count(n)?})
        }
        "FATESEAL" => json!({"n":count(text)?,"opponent":{"ref":"TARGET","slot":0}}),
        "FACE_A_VILLAINOUS_CHOICE" => {
            let (a, b) = text.split_once(" or ")?;
            json!({"optionA":effect(a)?,"optionB":effect(b)?})
        }
        "ABANDON"
        | "ACTIVATE"
        | "AFTERMATH"
        | "ASCEND"
        | "ASSEMBLE"
        | "ASSIST"
        | "BANDING"
        | "BARGAIN"
        | "BATTLE_CRY"
        | "CASCADE"
        | "CHANGELING"
        | "CIPHER"
        | "CLASH"
        | "REMADE"
        | "CONSPIRE"
        | "CONVOKE"
        | "DAYBOUND_AND_NIGHTBOUND"
        | "DEATHTOUCH"
        | "DECAYED"
        | "DEFENDER"
        | "DELVE"
        | "DEMONSTRATE"
        | "DETHRONE"
        | "DEVOID"
        | "DOUBLE_STRIKE"
        | "ENLIST"
        | "EPIC"
        | "EVOLVE"
        | "EXALTED"
        | "EXPLOIT"
        | "EXTORT"
        | "FEAR"
        | "FIRST_STRIKE"
        | "FLANKING"
        | "FLASH"
        | "FLYING"
        | "FORAGE"
        | "ARM_REINFORCEMENTS"
        | "FUSE"
        | "GRAVESTORM"
        | "HASTE"
        | "HAUNT"
        | "HORSEMANSHIP"
        | "IMPROVISE"
        | "INCREMENT"
        | "INDESTRUCTIBLE"
        | "INFECT"
        | "INGEST"
        | "INTIMIDATE"
        | "INVESTIGATE"
        | "JOB_SELECT"
        | "JUMP_START"
        | "LEARN"
        | "LIFELINK"
        | "LIVING_METAL"
        | "LIVING_WEAPON"
        | "MANIFEST_DREAD"
        | "MELEE"
        | "MENACE"
        | "MENTOR"
        | "MYRIAD"
        | "OPEN_A_VENUE"
        | "PARADIGM"
        | "PERSIST"
        | "PHASING"
        | "PRISMATIC"
        | "TRAVEL"
        | "PROVOKE"
        | "PROWESS"
        | "RAVENOUS"
        | "REACH"
        | "READ_AHEAD"
        | "REBOUND"
        | "RECRUIT"
        | "RETRACE"
        | "RIOT"
        | "ROLL_TO_VISIT_YOUR_VENUES"
        | "SET_IN_MOTION"
        | "SHADOW"
        | "SHROUD"
        | "SKULK"
        | "SOULBOND"
        | "SPACE_SCULPTOR"
        | "SPLIT_SECOND"
        | "SPREE"
        | "START_YOUR_ENGINES"
        | "STATION"
        | "STORIED"
        | "STORM"
        | "SUNBURST"
        | "TIERED"
        | "TIME_TRAVEL"
        | "TRAINING"
        | "TRAMPLE"
        | "UMBRA_ARMOR"
        | "UNDAUNTED"
        | "UNDYING"
        | "UNLEASH"
        | "VIGILANCE"
        | "WITHER"
            if text.is_empty() =>
        {
            json!({})
        }
        _ => return None,
    })
}
