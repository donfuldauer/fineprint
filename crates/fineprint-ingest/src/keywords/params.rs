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
    Parameters::parse(Rule::costs, &field.to_ascii_lowercase()).is_ok()
}

fn costs(text: &str) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for p in Parameters::parse(Rule::costs, text)
        .ok()?
        .next()?
        .into_inner()
    {
        out.push(match p.as_rule(){
            Rule::life => json!({"cost":"PAY_LIFE","amount":{"LITERAL":number(p.into_inner().next()?.as_str())?}}),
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
    let singular = word.strip_suffix('s').unwrap_or(word);
    for (key, names) in [
        ("HAS_CARD_TYPE", &vocab.card_types),
        ("HAS_SUPERTYPE", &vocab.supertypes),
    ] {
        if let Some(name) = names.iter().find(|v| v.eq_ignore_ascii_case(singular)) {
            return Some(json!({"pred":key,"value":{"name":name}}));
        }
    }
    let subtype = vocab
        .subtype_groups
        .iter()
        .flat_map(|g| &g.subtypes)
        .find(|n| n.eq_ignore_ascii_case(word) || n.eq_ignore_ascii_case(singular))?;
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
    let (text, controller) = if let Some(host) = text.strip_suffix(" you control") {
        (host, Some("CONTROLLER"))
    } else if let Some(host) = text.strip_suffix(" an opponent controls") {
        (host, Some("EACH_OPPONENT"))
    } else {
        (text, None)
    };
    let mut parts = vec![];
    let host = match text {
        "permanent" => json!({"pred":"IS_PERMANENT"}),
        "nonland permanent" | "noncreature permanent" => {
            let excluded = text.strip_prefix("non")?.strip_suffix(" permanent")?;
            parts.push(json!({"op":"NOT","condition":quality(vocab,excluded)?}));
            json!({"pred":"IS_PERMANENT"})
        }
        "tapped creature" | "untapped creature" => {
            let (state, kind) = text.split_once(' ')?;
            parts.push(json!({"pred":state.to_ascii_uppercase()}));
            quality(vocab, kind)?
        }
        "basic land" | "artifact creature" | "legendary creature" => {
            let (first, second) = text.split_once(' ')?;
            parts.push(quality(vocab, first)?);
            quality(vocab, second)?
        }
        "creature with flying" | "creature without flying" => {
            let flying = json!({"pred":"HAS_KEYWORD","keyword":"FLYING"});
            parts.push(if text.contains(" without ") {
                json!({"op":"NOT","condition":flying})
            } else {
                flying
            });
            quality(vocab, "creature")?
        }
        _ => {
            if let Some((left, right)) = text.split_once(" or ") {
                json!({"op":"OR","conditions":[quality(vocab,left)?,quality(vocab,right)?]})
            } else {
                quality(vocab, text)?
            }
        }
    };
    parts.insert(0, host);
    if let Some(who) = controller {
        parts.push(json!({"pred":"CONTROLLED_BY","player":{"ref":who}}));
    }
    let mut selector = if parts.len() == 1 {
        parts.pop()?
    } else {
        json!({"op":"AND","conditions":parts})
    };
    selector["zones"] = json!(["BATTLEFIELD"]);
    Some(selector)
}

fn qualities(vocab: &RulesVocabulary, text: &str, protection: bool) -> Option<Vec<Value>> {
    Parameters::parse(Rule::qualities, text)
        .ok()?
        .next()?
        .into_inner()
        .filter(|p| p.as_rule() == Rule::item)
        .map(|p| {
            if protection && p.as_str() == "everything" {
                Some(json!("EVERYTHING"))
            } else {
                quality(vocab, p.as_str())
            }
        })
        .collect()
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
        "AURA_SWAP"
        | "BEAM_ME_UP"
        | "CLEAVE"
        | "CUMULATIVE_UPKEEP"
        | "CYCLING"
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
        "BESTOW" | "BLITZ" | "BUYBACK" | "DASH" | "DISTURB" | "ENTWINE" | "ESCALATE" | "ESCAPE"
        | "EVOKE" | "FLASHBACK" | "FORETELL" | "FREERUNNING" | "HARMONIZE" | "KICKER"
        | "MADNESS" | "OFFSPRING" | "OVERLOAD" | "PLOT" | "SQUAD" | "WARD" | "WARP" => {
            json!({"cost":costs(text)?})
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
            if let Some(c) = text.strip_prefix("luminary ") {
                json!({"cost":costs(c)?,"luminary":true})
            } else if let Some((q, c)) = text
                .split_once(' ')
                .filter(|(q, _)| *q != "pay" && !q.starts_with('{'))
            {
                json!({"cost":costs(c)?,"restriction":quality(vocab,q)?})
            } else {
                json!({"cost":costs(text)?})
            }
        }
        "BOAST" | "EXHAUST" => {
            let (c, body) = text.split_once(':')?;
            json!({"cost":cost(c.trim())?,"effect":effect(body.trim())?})
        }
        "FORECAST" | "INFINITY" | "MAX_SPEED" | "SOLVED" => {
            let (c, body) = text.split_once(':')?;
            json!({"ability":{"kind":"ACTIVATED","abilityId":format!("{instance}.body"),"cost":costs(c.trim())?,"effect":effect(body.trim())?}})
        }
        "PROTECTION" | "HEXPROOF" => json!({"from":qualities(vocab,text,id=="PROTECTION")?}),
        "ENCHANT" => json!({"object":enchant(vocab,text)?}),
        "AFFINITY" => json!({"quality":quality(vocab,text.strip_prefix("for ")?)?}),
        "CHAMPION" | "OFFERING" | "BEHOLD" => json!({"quality":quality(vocab,text)?}),
        "LANDWALK" => {
            let name = vocab
                .subtype_groups
                .iter()
                .find(|g| g.group == "land")?
                .subtypes
                .iter()
                .find(|s| s.eq_ignore_ascii_case(text))?;
            json!({"types":[name]})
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
