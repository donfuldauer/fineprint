// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Modifications of continuous effects, `sameAsLayer` links and copy exceptions that play leaves
//! out: the definition is UNSUPPORTED with a fault naming the ability and the reason, and an
//! override holding one is refused. Valid ones, and values known only in play, are unaffected
//! (REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014, REQ-LAYER-001,
//! REQ-LAYER-003; issue #442; CR 613.1, 613.4, 613.6, 707.9). Black-box: public engine API and
//! DSL JSON only; synthetic cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::keywords::KeywordRegistry;
use fineprint_core::support::{CardOverride, Change};
use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
use support::*;

/// The id of the card's own (outermost) ability. Unlikely to occur in a fault by chance.
const OWN: &str = "zq_own";
/// The id of a granted ability.
const INNER: &str = "zq_inner";

// ---------------------------------------------------------------------------------------------
// Effects.

fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn same_as(layer: &str) -> Value {
    json!({ "sameAsLayer": layer })
}
fn node_on(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": layer, "affected": affected, "modification": modification})
}
fn node(layer: &str, modification: Value) -> Value {
    node_on(layer, creatures(), modification)
}
/// A resolved continuous effect with these parts.
fn continuous(nodes: &Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": nodes})
}
fn copy(except: Value) -> Value {
    json!({"op": "CREATE_COPY_TOKEN", "of": creatures(), "except": except})
}
fn grant(ability: Value) -> Value {
    json!({"op": "ADD_ABILITY", "ability": ability})
}
fn grants(abilities: Value) -> Value {
    json!({"op": "ADD_ABILITIES", "abilities": abilities})
}
fn add_keyword(name: &str) -> Value {
    json!({"op": "ADD_KEYWORD", "keyword": name})
}
fn replace(category: &str, from: &str, to: &str) -> Value {
    json!({"op": "REPLACE_TEXT_WORD", "category": category, "from": from, "to": to})
}
fn size(op: &str, power: Value, toughness: Value) -> Value {
    json!({"op": op, "power": power, "toughness": toughness})
}
fn ward() -> Value {
    json!({"cost": [mana("{2}")]})
}

// ---------------------------------------------------------------------------------------------
// Abilities and placements.

fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})
}
fn act(id: &str, instruction: Value) -> Value {
    activated(id, json!([mana("{0}")]), json!([instruction]))
}
fn trig(id: &str, instruction: Value) -> Value {
    triggered(
        id,
        json!({"kind": "ENTERS", "subject": itself()}),
        json!([instruction]),
    )
}
fn stat(id: &str, nodes: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": id, "effects": nodes})
}
/// A printed static ability that grants `ability`.
fn granting(ability: Value) -> Value {
    stat(OWN, json!([node("6", grant(ability))]))
}
/// A spell whose effect grants `ability`.
fn granting_effect(ability: Value) -> Value {
    spell(json!([continuous(&json!([node("6", grant(ability))]))]))
}

fn in_spell(i: Value) -> Value {
    spell(json!([i]))
}
fn in_then(i: Value) -> Value {
    in_spell(json!({"op": "IF", "cond": always(false), "then": [i]}))
}
fn in_else(i: Value) -> Value {
    in_spell(json!({"op": "IF", "cond": always(true), "then": [gain(1)], "else": [i]}))
}
fn modes(i: Value) -> Value {
    json!([{"id": "m1", "effect": [gain(1)]}, {"id": "m2", "effect": [i]}])
}
fn in_choose_mode(i: Value) -> Value {
    in_spell(
        json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
        "modes": modes(i)}),
    )
}
fn in_modal_spell(i: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": [],
        "modes": {"min": 1, "max": 1, "modes": modes(i)}})
}
fn in_activated(i: Value) -> Value {
    act(OWN, i)
}
fn in_triggered(i: Value) -> Value {
    trig(OWN, i)
}
fn in_delayed(i: Value) -> Value {
    act(
        OWN,
        json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [i],
            "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}}),
    )
}
fn in_reflexive(i: Value) -> Value {
    act(
        OWN,
        json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain(1)], "effect": [i]}),
    )
}
fn static_grants_activated(i: Value) -> Value {
    granting(act(INNER, i))
}
fn static_grants_triggered(i: Value) -> Value {
    granting(trig(INNER, i))
}
fn effect_grants_activated(i: Value) -> Value {
    granting_effect(act(INNER, i))
}
fn effect_grants_triggered(i: Value) -> Value {
    granting_effect(trig(INNER, i))
}
fn grant_in_a_grant(i: Value) -> Value {
    granting(stat(INNER, json!([node("6", grant(act("zq_deep", i)))])))
}

fn as_static(nodes: Value) -> Value {
    stat(OWN, nodes)
}
fn static_grants_static(nodes: Value) -> Value {
    granting(stat(INNER, nodes))
}
fn effect_grants_static(nodes: Value) -> Value {
    granting_effect(stat(INNER, nodes))
}

/// Which face of the card holds the ability.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Face {
    Front,
    Back,
    RightHalf,
}
/// How the ability holds the content; a granted ability is not typed by the DSL schema.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// An instruction of the card's own ability.
    Effect,
    /// The parts of the card's own STATIC ability.
    Printed,
    /// Within a granted ability.
    Granted,
}
/// Label, shape, face and kind.
type Place = (&'static str, fn(Value) -> Value, Face, Held);

/// The places of an instruction.
const EFFECTS: [Place; 16] = [
    ("spell", in_spell, Face::Front, Held::Effect),
    ("then not taken", in_then, Face::Front, Held::Effect),
    ("else not taken", in_else, Face::Front, Held::Effect),
    ("CHOOSE_MODE", in_choose_mode, Face::Front, Held::Effect),
    ("modal spell", in_modal_spell, Face::Front, Held::Effect),
    ("activated", in_activated, Face::Front, Held::Effect),
    ("triggered", in_triggered, Face::Front, Held::Effect),
    ("delayed", in_delayed, Face::Front, Held::Effect),
    ("reflexive", in_reflexive, Face::Front, Held::Effect),
    ("back face", in_triggered, Face::Back, Held::Effect),
    ("right half", in_spell, Face::RightHalf, Held::Effect),
    (
        "activated granted by a static",
        static_grants_activated,
        Face::Front,
        Held::Granted,
    ),
    (
        "triggered granted by a static",
        static_grants_triggered,
        Face::Front,
        Held::Granted,
    ),
    (
        "activated granted by an effect",
        effect_grants_activated,
        Face::Front,
        Held::Granted,
    ),
    (
        "triggered granted by an effect",
        effect_grants_triggered,
        Face::Front,
        Held::Granted,
    ),
    (
        "grant in a grant",
        grant_in_a_grant,
        Face::Front,
        Held::Granted,
    ),
];
/// The places of the parts of a static ability.
const STATICS: [Place; 4] = [
    ("printed static", as_static, Face::Front, Held::Printed),
    (
        "printed static, back face",
        as_static,
        Face::Back,
        Held::Printed,
    ),
    (
        "static granted by a static",
        static_grants_static,
        Face::Front,
        Held::Granted,
    ),
    (
        "static granted by an effect",
        effect_grants_static,
        Face::Front,
        Held::Granted,
    ),
];

/// Every place of a continuous effect with these parts: label, kind, face and ability.
fn everywhere(nodes: &Value) -> Vec<(&'static str, Held, Face, Value)> {
    let effects = EFFECTS.map(|(n, shape, face, held)| (n, held, face, shape(continuous(nodes))));
    let statics = STATICS.map(|(n, shape, face, held)| (n, held, face, shape(nodes.clone())));
    effects.into_iter().chain(statics).collect()
}

/// A card with these abilities on one face, or why the DSL schema refuses it.
fn build(abilities: Value, face: Face) -> Result<CardDefinitionDSL, String> {
    let is_spell = abilities[0]["kind"] == "SPELL";
    let kind = if is_spell { "Sorcery" } else { "Artifact" };
    let mut d = card(THING, kind, &[], "{0}", json!([]));
    let parsed = serde_json::from_value(abilities).map_err(|e| e.to_string())?;
    if face == Face::Front {
        d.faces[0].abilities = parsed;
    } else {
        let mut second = d.faces[0].clone();
        second.name = "test.second".into();
        second.abilities = parsed;
        if face == Face::Back {
            second.face_kind = FaceKind::Back;
            second.mana_cost = None;
            d.layout = LayoutBehavior::DfcNonmodal;
        } else {
            second.face_kind = FaceKind::RightHalf;
            d.faces[0].face_kind = FaceKind::LeftHalf;
            d.layout = LayoutBehavior::Split;
        }
        d.faces.push(second);
    }
    d.seal().map_err(|e| format!("{e:?}"))
}
#[track_caller]
fn built(ability: Value) -> CardDefinitionDSL {
    build(json!([ability]), Face::Front).unwrap()
}

// ---------------------------------------------------------------------------------------------
// Checks. Each returns what is wrong, so one run shows every gap.

type Checked = Result<(), String>;

fn guarded(run: impl FnOnce() -> Checked) -> Checked {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Err("panicked".into()))
}
fn support_of(engine: &RulesEngine) -> (SupportStatus, Vec<String>) {
    let entry = engine
        .get_card_support_report()
        .into_iter()
        .find(|e| e.card_def_id == THING);
    let status = engine.card_definition(THING).unwrap().support_status;
    match entry {
        Some(e) => {
            assert_eq!(e.status, status, "the report and the definition disagree");
            (status, e.faults)
        }
        None => (status, vec![]),
    }
}
/// Registration, which never rejects the definition ([`register`] asserts it).
fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, _) = register(std::slice::from_ref(d));
    support_of(&engine)
}
/// Whether the fault contains `word`; a word in lower case is matched in any case.
fn mentions(fault: &str, word: &str) -> bool {
    let any_case = !word.chars().any(|c| c.is_ascii_uppercase());
    fault.contains(word) || (any_case && fault.to_lowercase().contains(word))
}
/// UNSUPPORTED, with one fault that names the card's own ability, says more than that, and
/// contains every one of `also`.
fn is_refused(d: &CardDefinitionDSL, also: &[&str]) -> Checked {
    guarded(|| {
        let (status, faults) = judged(d);
        let named = faults.iter().any(|f| {
            f.contains(OWN)
                && f.replace(OWN, "").chars().any(char::is_alphabetic)
                && also.iter().all(|a| mentions(f, a))
        });
        if status == SupportStatus::Unsupported && named {
            Ok(())
        } else {
            Err(format!("{status:?} {faults:?}, wanted {also:?}"))
        }
    })
}
fn is_accepted(d: &CardDefinitionDSL) -> Checked {
    guarded(|| match judged(d) {
        (SupportStatus::AutoParsed, faults) if faults.is_empty() => Ok(()),
        other => Err(format!("{other:?}")),
    })
}
/// [`is_accepted`], or refused only for `limit`: a limit of the engine that is older than issue
/// #442 and has nothing to do with it. The card is then reported, so it never runs silently.
fn is_accepted_or(d: &CardDefinitionDSL, limit: &str) -> Checked {
    guarded(|| match judged(d) {
        (SupportStatus::AutoParsed, faults) if faults.is_empty() => Ok(()),
        (SupportStatus::Unsupported, faults)
            if !faults.is_empty() && faults.iter().all(|f| f.contains(limit)) =>
        {
            Ok(())
        }
        other => Err(format!("{other:?}")),
    })
}
/// The limit on the power and toughness of a printed static ability: an integer or a count.
const STATIC_SIZE: &str = "STATIC P/T value";
/// Whether a power or toughness of these parts is beyond [`STATIC_SIZE`].
fn is_computed(nodes: &Value) -> bool {
    let nodes = nodes.as_array().unwrap().iter();
    nodes.map(|n| &n["modification"]).any(|m| {
        ["power", "toughness"]
            .iter()
            .any(|k| m[k].get("MATH").is_some() || m[k].get("ATTR").is_some())
    })
}
/// Registers `old` and overrides it with `new`: accepted, or refused with a reason and nothing
/// changed, as `accept` says.
fn overridden(old: &CardDefinitionDSL, new: &CardDefinitionDSL, accept: bool) -> Checked {
    guarded(|| {
        let (mut engine, _) = register(std::slice::from_ref(old));
        let definition = engine.card_definition(THING).cloned().unwrap();
        let before = support_of(&engine);
        if before != (SupportStatus::AutoParsed, vec![]) {
            return Err(format!("the old definition: {before:?}"));
        }
        let report = engine.register_card_overrides(vec![CardOverride {
            source_id: THING.into(),
            rules_text_hash: old.source.rules_text_hash.clone(),
            override_source: None,
            change: Change::Definition(Box::new(new.clone())),
            tests: vec![],
        }]);
        let as_wanted = if accept {
            report.accepted.len() == 1 && report.rejected.is_empty()
        } else {
            report.accepted.is_empty()
                && report.rejected.len() == 1
                && !report.rejected[0].reason.is_empty()
        };
        if !as_wanted {
            return Err(format!(
                "the override: accepted {:?}, rejected {:?}",
                report.accepted, report.rejected
            ));
        }
        let same =
            engine.card_definition(THING) == Some(&definition) && support_of(&engine) == before;
        if !accept && !same {
            return Err("a refused override changed the definition".into());
        }
        Ok(())
    })
}

/// The failed checks of a table.
#[derive(Default)]
struct Tally {
    total: usize,
    failures: Vec<String>,
}
impl Tally {
    fn note(&mut self, what: impl FnOnce() -> String, result: Checked) {
        self.total += 1;
        if let Err(e) = result {
            let e: String = e.chars().take(400).collect();
            self.failures.push(format!("{}: {e}", what()));
        }
    }
    #[track_caller]
    fn finish(self) {
        assert!(self.total > 0);
        assert!(
            self.failures.is_empty(),
            "{} of {} checks fail:\n{}",
            self.failures.len(),
            self.total,
            self.failures.join("\n")
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The refused modifications.

/// Where the DSL schema lets a refused row be written at all. Elsewhere the document does not
/// parse, so no definition holds it; the tests assert that too.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Writable {
    Anywhere,
    /// Not in a printed STATIC ability, whose links the schema checks.
    NotPrinted,
    /// Only within a granted ability.
    GrantedOnly,
}
impl Writable {
    fn allows(self, held: Held) -> bool {
        match self {
            Writable::Anywhere => true,
            Writable::NotPrinted => held != Held::Printed,
            Writable::GrantedOnly => held == Held::Granted,
        }
    }
}

struct Bad {
    name: String,
    nodes: Value,
    /// What the fault also contains.
    also: Vec<&'static str>,
    writable: Writable,
}
fn bad(name: impl Into<String>, nodes: Value, also: &[&'static str]) -> Bad {
    Bad {
        name: name.into(),
        nodes,
        also: also.to_vec(),
        writable: Writable::Anywhere,
    }
}
/// One modification in `layer`; the row is named after it.
fn one(layer: &str, modification: Value, also: &[&'static str]) -> Bad {
    let name = format!("{modification} in {layer}");
    bad(name, json!([node(layer, modification)]), also)
}

/// Abilities that nothing can grant.
fn bad_abilities() -> Vec<Value> {
    let mut all = vec![
        json!(7),
        json!("FLYING"),
        json!([]),
        json!({}),
        json!({"kind": "KEYWORD", "keyword": "FLYING"}),
        json!({"kind": "ACTIVATED", "cost": [mana("{0}")], "effect": [gain(1)]}),
        json!({"kind": "NO_SUCH_KIND", "abilityId": INNER}),
        keyword(INNER, "WARD", Value::Null),
    ];
    for name in ["double-strike", "", "flying"] {
        all.push(keyword(INNER, name, Value::Null));
    }
    all
}
/// ADD_ABILITY and ADD_ABILITIES (CR 613.1f).
fn bad_grants() -> Vec<Bad> {
    let good = || keyword("zq_good", "FLYING", Value::Null);
    let mut all = vec![
        one("6", json!({"op": "ADD_ABILITY"}), &["ADD_ABILITY"]),
        one("6", json!({"op": "ADD_ABILITIES"}), &["ADD_ABILITIES"]),
        one("6", grants(json!([])), &["ADD_ABILITIES"]),
        one("6", grants(json!(7)), &["ADD_ABILITIES"]),
        one("6", grants(good()), &["ADD_ABILITIES"]),
    ];
    for a in bad_abilities() {
        all.push(one("6", grant(a.clone()), &["ADD_ABILITY"]));
        all.push(one("6", grants(json!([a])), &["ADD_ABILITIES"]));
        all.push(one("6", grants(json!([good(), a])), &["ADD_ABILITIES"]));
    }
    all
}
/// Keywords, and operations that no layer has (CR 613.1f).
fn bad_keywords_and_ops() -> Vec<Bad> {
    let mut all = vec![
        one("6", json!({"op": "ADD_KEYWORD"}), &["ADD_KEYWORD"]),
        one("6", add_keyword("double-strike"), &["ADD_KEYWORD"]),
        one("6", add_keyword(""), &["ADD_KEYWORD"]),
        one("6", add_keyword("WARD"), &["ADD_KEYWORD"]),
        one(
            "6",
            json!({"op": "ADD_KEYWORD", "keyword": 7}),
            &["ADD_KEYWORD"],
        ),
        one("6", json!({"op": "REMOVE_KEYWORD"}), &["REMOVE_KEYWORD"]),
        one(
            "6",
            json!({"op": "REMOVE_KEYWORD", "keyword": 7}),
            &["REMOVE_KEYWORD"],
        ),
        one(
            "6",
            json!({"op": "REMOVE_KEYWORD", "keyword": "FLYING"}),
            &["REMOVE_KEYWORD"],
        ),
    ];
    for row in &mut all[..5] {
        row.also.push("keyword");
    }
    for layer in ["1a", "2", "3", "4", "5", "6", "7b", "7c", "7d"] {
        all.push(one(layer, json!({"op": "NO_SUCH_OP"}), &["NO_SUCH_OP"]));
    }
    all
}
/// REPLACE_TEXT_WORD (CR 612.1, 613.1c).
fn bad_words() -> Vec<Bad> {
    [
        replace("COLOR_WORD", "", "blue"),
        replace("COLOR_WORD", "red", ""),
        replace("NO_SUCH_CATEGORY", "red", "blue"),
        replace("color_word", "red", "blue"),
        replace("", "red", "blue"),
        replace("CARD_NAME", "red", "blue"),
        json!({"op": "REPLACE_TEXT_WORD", "category": 7, "from": "red", "to": "blue"}),
        json!({"op": "REPLACE_TEXT_WORD", "from": "red", "to": "blue"}),
        json!({"op": "REPLACE_TEXT_WORD", "category": "COLOR_WORD", "to": "blue"}),
        json!({"op": "REPLACE_TEXT_WORD", "category": "COLOR_WORD", "from": "red"}),
        json!({"op": "REPLACE_TEXT_WORD", "category": "COLOR_WORD", "from": ["red"],
            "to": "blue"}),
    ]
    .into_iter()
    .map(|m| one("3", m, &["REPLACE_TEXT_WORD"]))
    .collect()
}
/// Types and colors (CR 613.1d, 613.1e).
fn bad_types_and_colors() -> Vec<Bad> {
    let mut all = vec![];
    for op in ["SET_TYPES", "ADD_TYPES"] {
        for members in [
            json!({}),
            json!({"cardTypes": 7}),
            json!({"cardTypes": "Artifact"}),
            json!({"cardTypes": [7]}),
            json!({"cardTypes": [""]}),
            json!({"cardTypes": ["Artifact", ""]}),
            json!({"subtypes": {}}),
            json!({"subtypes": {"name": "Wall"}}),
            json!({"cardTypes": ["Creature"], "subtypes": [[]]}),
            json!({"supertypes": true}),
            json!({"supertypes": [""]}),
        ] {
            let mut m = members;
            m["op"] = json!(op);
            all.push(one("4", m, &[op]));
        }
    }
    for colors in [
        json!(["teal"]),
        json!(["B", "teal"]),
        json!([""]),
        json!([7]),
        json!("B"),
        json!(7),
        json!({}),
    ] {
        let m = json!({"op": "SET_COLORS", "colors": colors});
        all.push(one("5", m, &["SET_COLORS"]));
    }
    all.push(one("5", json!({"op": "SET_COLORS"}), &["SET_COLORS"]));
    all
}
/// Power and toughness (CR 613.4b, 613.4c). The DSL schema types both, so a definition can hold
/// such a modification only within a granted ability.
fn bad_sizes() -> Vec<Bad> {
    let mut all = vec![];
    for (op, layer) in [("SET_BASE_PT", "7b"), ("MODIFY_PT", "7c")] {
        for members in [
            json!({}),
            json!({"power": 1}),
            json!({"toughness": 1}),
            json!({"power": "1", "toughness": 1}),
            json!({"power": 1, "toughness": [1]}),
        ] {
            let mut m = members;
            m["op"] = json!(op);
            let mut row = one(layer, m, &[op]);
            row.writable = Writable::GrantedOnly;
            all.push(row);
        }
    }
    all
}
/// Well-formed operations in a layer that is not theirs (CR 613.1a-613.1g, 613.4a-613.4d).
fn bad_layers() -> Vec<Bad> {
    const LAYERS: [&str; 11] = ["1a", "1b", "2", "3", "4", "5", "6", "7a", "7b", "7c", "7d"];
    let ops: [(&'static str, &str, Value); 11] = [
        (
            "REMOVE_BRACKETED_TEXT",
            "3",
            json!({"op": "REMOVE_BRACKETED_TEXT"}),
        ),
        (
            "REPLACE_TEXT_WORD",
            "3",
            replace("COLOR_WORD", "red", "blue"),
        ),
        ("ADD_KEYWORD", "6", add_keyword("FLYING")),
        ("ADD_ABILITY", "6", grant(haste())),
        ("ADD_ABILITIES", "6", grants(json!([haste()]))),
        (
            "REMOVE_ALL_ABILITIES",
            "6",
            json!({"op": "REMOVE_ALL_ABILITIES"}),
        ),
        ("SET_BASE_PT", "7b", size("SET_BASE_PT", json!(1), json!(1))),
        ("MODIFY_PT", "7c", size("MODIFY_PT", json!(1), json!(1))),
        (
            "ADD_TYPES",
            "4",
            json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"]}),
        ),
        (
            "SET_TYPES",
            "4",
            json!({"op": "SET_TYPES", "cardTypes": ["Artifact"]}),
        ),
        (
            "SET_COLORS",
            "5",
            json!({"op": "SET_COLORS", "colors": ["B"]}),
        ),
    ];
    let mut all = vec![];
    for (op, home, m) in ops {
        for layer in LAYERS.into_iter().filter(|l| *l != home) {
            let mut row = one(layer, m.clone(), &[op, "layer"]);
            if op == "ADD_KEYWORD" {
                row.also.push("keyword");
            }
            all.push(row);
        }
    }
    all
}
/// Links of a group (CR 613.6): the later part applies to the objects of the group's first one.
fn bad_links() -> Vec<Bad> {
    let types = || json!({"op": "ADD_TYPES", "cardTypes": ["Creature"]});
    let base = || size("SET_BASE_PT", json!(3), json!(3));
    let lands = || of_type("Land");
    let linked = |layer: &str, to: &str, m: Value| node_on(layer, same_as(to), m);
    let missing = [
        ("alone", json!([linked("7b", "4", base())])),
        (
            "to a layer no part is in",
            json!([node_on("4", lands(), types()), linked("7b", "6", base())]),
        ),
        ("to itself", json!([linked("7b", "7b", base())])),
        (
            "to a part that is a link",
            json!([
                node_on("4", lands(), types()),
                linked("6", "4", add_keyword("FLYING")),
                linked("7b", "6", base())
            ]),
        ),
    ];
    let misplaced = [
        (
            "to the same layer",
            json!([
                node_on("4", lands(), types()),
                linked("4", "4", json!({"op": "ADD_TYPES", "subtypes": ["Wall"]}))
            ]),
        ),
        (
            "to a later layer",
            json!([node_on("7b", lands(), base()), linked("4", "7b", types())]),
        ),
        (
            "to a later layer, written first",
            json!([linked("4", "7b", types()), node_on("7b", lands(), base())]),
        ),
        (
            "to a layer that is not the first of the group",
            json!([
                node_on("4", lands(), types()),
                node("6", add_keyword("FLYING")),
                linked("7b", "6", base())
            ]),
        ),
    ];
    let missing = missing.map(|(n, nodes)| {
        let mut row = bad(format!("link {n}"), nodes, &["sameAsLayer"]);
        row.writable = Writable::NotPrinted;
        row
    });
    let misplaced = misplaced.map(|(n, nodes)| bad(format!("link {n}"), nodes, &["layer"]));
    missing.into_iter().chain(misplaced).collect()
}
/// A bad part before and after a good one.
fn bad_beside_good() -> Vec<Bad> {
    let good = || node("7c", size("MODIFY_PT", json!(1), json!(1)));
    let broken = || node("5", json!({"op": "SET_COLORS", "colors": ["teal"]}));
    vec![
        bad("good, bad", json!([good(), broken()]), &["SET_COLORS"]),
        bad("bad, good", json!([broken(), good()]), &["SET_COLORS"]),
    ]
}

/// Every row in every place: registration reports it.
#[track_caller]
fn registration_refuses(rows: &[Bad]) {
    let mut tally = Tally::default();
    for row in rows {
        for (place, held, face, ability) in everywhere(&row.nodes) {
            let what = || format!("{}, {place}", row.name);
            match (build(json!([ability]), face), row.writable.allows(held)) {
                (Ok(d), true) => tally.note(what, is_refused(&d, &row.also)),
                (Err(_), false) => {}
                (Ok(_), false) => tally.note(what, Err("the schema should refuse it".into())),
                (Err(e), true) => tally.note(what, Err(format!("the schema refuses it: {e}"))),
            }
        }
    }
    tally.finish();
}
/// Every row in every place: an override is refused. The control in the same place is accepted.
#[track_caller]
fn override_refuses(rows: &[Bad]) {
    let mut tally = Tally::default();
    let good = everywhere(&json!([node("6", add_keyword("FLYING"))]))
        .into_iter()
        .map(|(place, _, face, ability)| (place, build(json!([ability]), face).unwrap()))
        .collect::<Vec<_>>();
    for (place, d) in &good {
        tally.note(|| format!("control, {place}"), overridden(d, d, true));
    }
    for row in rows {
        let places = everywhere(&row.nodes);
        for ((place, held, face, ability), (_, old)) in places.into_iter().zip(&good) {
            if row.writable.allows(held) {
                let result =
                    build(json!([ability]), face).and_then(|new| overridden(old, &new, false));
                tally.note(|| format!("{}, {place}", row.name), result);
            }
        }
    }
    tally.finish();
}

/// REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014 (CR 613.1f): granted abilities.
#[test]
fn req_ing_008_009_010a_dsl_014_bad_grant_is_unsupported() {
    registration_refuses(&bad_grants());
}
/// REQ-ING-007, REQ-ING-008, REQ-DSL-014 (CR 613.1f): the same as overrides.
#[test]
fn req_ing_007_008_dsl_014_bad_grant_override_is_refused() {
    override_refuses(&bad_grants());
}
/// REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014 (CR 613.1f): keyword operations, and
/// operations that don't exist.
#[test]
fn req_ing_008_009_010a_dsl_014_bad_keyword_or_op_is_unsupported() {
    registration_refuses(&bad_keywords_and_ops());
}
/// REQ-ING-007, REQ-ING-008, REQ-DSL-014 (CR 613.1f): the same as overrides.
#[test]
fn req_ing_007_008_dsl_014_bad_keyword_or_op_override_is_refused() {
    override_refuses(&bad_keywords_and_ops());
}
/// REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 612.1, 613.1c): text changes.
#[test]
fn req_ing_008_009_010a_bad_word_is_unsupported() {
    registration_refuses(&bad_words());
}
/// REQ-ING-007, REQ-ING-008 (CR 612.1, 613.1c): the same as overrides.
#[test]
fn req_ing_007_008_bad_word_override_is_refused() {
    override_refuses(&bad_words());
}
/// REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 613.1d, 613.1e): types and colors.
#[test]
fn req_ing_008_009_010a_bad_types_or_colors_are_unsupported() {
    registration_refuses(&bad_types_and_colors());
}
/// REQ-ING-007, REQ-ING-008 (CR 613.1d, 613.1e): the same as overrides.
#[test]
fn req_ing_007_008_bad_types_or_colors_override_is_refused() {
    override_refuses(&bad_types_and_colors());
}
/// REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 613.4b, 613.4c): no power or no toughness.
#[test]
fn req_ing_008_009_010a_bad_size_is_unsupported() {
    registration_refuses(&bad_sizes());
}
/// REQ-ING-007, REQ-ING-008 (CR 613.4b, 613.4c): the same as overrides.
#[test]
fn req_ing_007_008_bad_size_override_is_refused() {
    override_refuses(&bad_sizes());
}
/// REQ-LAYER-001, REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 613.1, 613.4): every operation in
/// every layer that is not its own.
#[test]
fn req_layer_001_ing_008_009_010a_wrong_layer_is_unsupported() {
    registration_refuses(&bad_layers());
}
/// REQ-LAYER-001, REQ-ING-007, REQ-ING-008 (CR 613.1, 613.4): the same as overrides.
#[test]
fn req_layer_001_ing_007_008_wrong_layer_override_is_refused() {
    override_refuses(&bad_layers());
}
/// REQ-LAYER-003, REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 613.6): links.
#[test]
fn req_layer_003_ing_008_009_010a_bad_link_is_unsupported() {
    registration_refuses(&bad_links());
}
/// REQ-LAYER-003, REQ-ING-007, REQ-ING-008 (CR 613.6): the same as overrides.
#[test]
fn req_layer_003_ing_007_008_bad_link_override_is_refused() {
    override_refuses(&bad_links());
}
/// REQ-ING-008, REQ-ING-009, REQ-ING-010a: a good part does not hide a bad one.
#[test]
fn req_ing_008_009_010a_bad_part_beside_a_good_one_is_unsupported() {
    registration_refuses(&bad_beside_good());
}
/// REQ-ING-007, REQ-ING-008: the same as overrides.
#[test]
fn req_ing_007_008_bad_part_beside_a_good_one_override_is_refused() {
    override_refuses(&bad_beside_good());
}

/// REQ-ING-008: the fault names the ability that is at fault, wherever it stands on the card.
#[test]
fn req_ing_008_fault_names_the_right_one_of_several_abilities() {
    let good = |id: &str| stat(id, json!([node("6", add_keyword("FLYING"))]));
    let broken = stat(
        OWN,
        json!([node("5", json!({"op": "SET_COLORS", "colors": ["teal"]}))]),
    );
    let mut tally = Tally::default();
    for (name, abilities) in [
        ("first", json!([broken, good("zq_a"), good("zq_b")])),
        ("middle", json!([good("zq_a"), broken, good("zq_b")])),
        ("last", json!([good("zq_a"), good("zq_b"), broken])),
    ] {
        let d = build(abilities, Face::Front).unwrap();
        tally.note(|| name.into(), is_refused(&d, &["SET_COLORS"]));
        let (_, faults) = judged(&d);
        let innocent = faults
            .iter()
            .any(|f| f.contains("zq_a") || f.contains("zq_b"));
        let result = if innocent {
            Err(format!("a good ability is blamed: {faults:?}"))
        } else {
            Ok(())
        };
        tally.note(|| name.into(), result);
    }
    tally.finish();
}

// ---------------------------------------------------------------------------------------------
// Copy exceptions (CR 707.9).

fn bad_excepts() -> Vec<Value> {
    let mut all = vec![
        json!({"cardTypes": [""]}),
        json!({"cardTypes": ["Creature", ""]}),
        json!({"addSubtypes": ["", "no-such"]}),
        json!({"addSubtypes": [""]}),
        json!({"addSubtypes": ["no-such"]}),
        json!({"addCardTypes": ["double-strike"]}),
        json!({"addCardTypes": [""]}),
        json!({"counters": {"": 1}}),
        json!({"counters": {"charge": 1, "": 1}}),
    ];
    for key in ["abilities", "addAbilities"] {
        for held in [
            json!(["flying"]),
            json!([keyword(INNER, "FLYING", Value::Null)]),
            json!(7),
        ] {
            all.push(json!({ key: held }));
        }
    }
    all
}
fn good_excepts() -> Vec<Value> {
    vec![
        json!({"power": 4, "toughness": 4}),
        json!({"names": ["test.copy"]}),
        json!({"cardTypes": ["Artifact", "Creature"]}),
        json!({"addCardTypes": ["Artifact"]}),
        json!({"addSubtypes": ["Zombie"]}),
        json!({"addSubtypes": ["Wall"], "addCardTypes": ["Artifact"]}),
        json!({"addSubtypes": ["Treasure"]}),
        json!({"addSubtypes": ["Forest"]}),
        json!({"colors": ["red"]}),
        json!({"counters": {"+1/+1": 1, "charge": 2}}),
        json!({"tapped": true}),
    ]
}
/// Every exception in every place of an instruction.
fn excepts(all: Vec<Value>) -> Vec<(String, usize, CardDefinitionDSL)> {
    let mut out = vec![];
    for e in all {
        for (at, (place, shape, face, _)) in EFFECTS.into_iter().enumerate() {
            let d = build(json!([shape(copy(e.clone()))]), face).unwrap();
            out.push((format!("except {e}, {place}"), at, d));
        }
    }
    out
}

/// REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 707.9): an exception no copy can have.
#[test]
fn req_ing_008_009_010a_bad_copy_exception_is_unsupported() {
    let mut tally = Tally::default();
    for (name, _, d) in excepts(bad_excepts()) {
        tally.note(|| name, is_refused(&d, &[]));
    }
    tally.finish();
}
/// REQ-ING-007, REQ-ING-008 (CR 707.9): the same as overrides.
#[test]
fn req_ing_007_008_bad_copy_exception_override_is_refused() {
    let old = excepts(vec![json!({"power": 4})]);
    let mut tally = Tally::default();
    for (name, at, d) in excepts(bad_excepts()) {
        tally.note(|| name, overridden(&old[at].2, &d, false));
    }
    tally.finish();
}
/// REQ-ING-007, REQ-ING-008 (CR 707.9): control. Valid exceptions.
#[test]
fn req_ing_007_008_control_copy_exceptions() {
    let old = excepts(vec![json!({"power": 4})]);
    let mut tally = Tally::default();
    for (name, at, d) in excepts(good_excepts()) {
        tally.note(|| name.clone(), is_accepted(&d));
        tally.note(|| name.clone(), overridden(&old[at].2, &d, true));
    }
    tally.finish();
}

// ---------------------------------------------------------------------------------------------
// Controls.

/// Values that are known only in play.
fn live_values() -> Vec<Value> {
    vec![
        lit(2),
        json!({"COUNT": creatures()}),
        json!({"COUNT": of_type("Land")}),
        json!({"ATTR": {"ref": "SELF", "attr": "POWER"}}),
        math("ADD", json!({"COUNT": creatures()}), lit(1)),
        math("SUB", lit(0), json!({"COUNT": of_type("Artifact")})),
    ]
}
/// Every valid modification, with its layer.
fn good_modifications() -> Vec<(&'static str, Value)> {
    let flying = || keyword(INNER, "FLYING", Value::Null);
    let mut all = vec![
        ("3", json!({"op": "REMOVE_BRACKETED_TEXT"})),
        ("3", replace("COLOR_WORD", "red", "blue")),
        ("3", replace("BASIC_LAND_TYPE", "Swamp", "Island")),
        ("3", replace("CREATURE_TYPE", "Zombie", "Wall")),
        ("3", replace("NUMBER", "two", "three")),
        ("4", json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"]})),
        ("4", json!({"op": "ADD_TYPES", "supertypes": ["Snow"]})),
        ("4", json!({"op": "ADD_TYPES", "subtypes": ["Wall"]})),
        (
            "4",
            json!({"op": "ADD_TYPES", "supertypes": ["Legendary"], "cardTypes": ["Artifact"],
                "subtypes": ["Wall", "Treasure"]}),
        ),
        ("4", json!({"op": "SET_TYPES", "cardTypes": ["Creature"]})),
        ("4", json!({"op": "SET_TYPES", "supertypes": []})),
        ("4", json!({"op": "SET_TYPES", "subtypes": ["Zombie"]})),
        (
            "4",
            json!({"op": "SET_TYPES", "cardTypes": ["Artifact"], "subtypes": []}),
        ),
        ("5", json!({"op": "SET_COLORS", "colors": ["B"]})),
        ("5", json!({"op": "SET_COLORS", "colors": []})),
        (
            "5",
            json!({"op": "SET_COLORS", "colors": ["W", "U", "B", "R", "G"]}),
        ),
        ("6", add_keyword("FLYING")),
        ("6", add_keyword("X_UNKNOWN")),
        (
            "6",
            json!({"op": "ADD_KEYWORD", "keyword": "WARD", "params": ward()}),
        ),
        ("6", grant(flying())),
        ("6", grant(keyword(INNER, "X_UNKNOWN", Value::Null))),
        ("6", grant(keyword(INNER, "WARD", ward()))),
        ("6", grant(act(INNER, gain(1)))),
        ("6", grant(trig(INNER, gain(1)))),
        (
            "6",
            grant(stat(
                INNER,
                json!([node("7c", size("MODIFY_PT", json!(1), json!(1)))]),
            )),
        ),
        ("6", grants(json!([flying()]))),
        ("6", grants(json!([flying(), act("zq_second", gain(1))]))),
        (
            "6",
            grants(json!([
                keyword(INNER, "WARD", ward()),
                keyword("zq_second", "HASTE", Value::Null)
            ])),
        ),
        ("6", json!({"op": "REMOVE_ALL_ABILITIES"})),
        ("7b", size("SET_BASE_PT", json!(1), json!(1))),
        ("7b", size("SET_BASE_PT", json!(0), json!(0))),
        ("7c", size("MODIFY_PT", json!(1), json!(-1))),
        ("7c", size("MODIFY_PT", json!(0), json!(0))),
    ];
    for v in live_values() {
        all.push(("7b", size("SET_BASE_PT", v.clone(), json!(3))));
        all.push(("7c", size("MODIFY_PT", json!(0), v.clone())));
        all.push(("7c", size("MODIFY_PT", v.clone(), v)));
    }
    all
}
/// Valid groups (CR 613.6), and groups with RULE parts.
fn good_groups() -> Vec<(&'static str, Value)> {
    let types = || json!({"op": "ADD_TYPES", "cardTypes": ["Creature"]});
    let base = || size("SET_BASE_PT", json!(3), json!(3));
    let linked = |layer: &str, to: &str, m: Value| node_on(layer, same_as(to), m);
    let lands = || of_type("Land");
    let rule = || {
        json!({"type": "RULE", "kind": "BLOCK_RESTRICTION", "blockers": creatures(),
            "rule": "CANT_BLOCK"})
    };
    vec![
        (
            "7b linked to 4",
            json!([node_on("4", lands(), types()), linked("7b", "4", base())]),
        ),
        (
            "7b linked to 4, link first",
            json!([linked("7b", "4", base()), node_on("4", lands(), types())]),
        ),
        (
            "7b linked to 6",
            json!([
                node("6", json!({"op": "REMOVE_ALL_ABILITIES"})),
                linked("7b", "6", base())
            ]),
        ),
        (
            "4, 5, 6, 7b, 7c",
            json!([
                node_on("4", lands(), types()),
                linked("5", "4", json!({"op": "SET_COLORS", "colors": ["G"]})),
                linked("6", "4", add_keyword("HASTE")),
                linked("7b", "4", base()),
                linked(
                    "7c",
                    "4",
                    size("MODIFY_PT", json!({"COUNT": creatures()}), json!(0))
                )
            ]),
        ),
        (
            "two parts without a link",
            json!([node("6", add_keyword("FLYING")), node("7b", base())]),
        ),
        ("RULE", json!([rule()])),
        ("CHAR and RULE", json!([node("7b", base()), rule()])),
        ("RULE and CHAR", json!([rule(), node("7b", base())])),
    ]
}
/// Whether a part applies before layer 6, where abilities are granted (CR 613.1). Such a part of a
/// granted static ability would do nothing, so issue #459 has it reported.
fn is_before_layer_6(nodes: &Value) -> bool {
    let mut layers = nodes.as_array().unwrap().iter().map(|n| &n["layer"]);
    layers.any(|l| {
        ["1a", "1b", "2", "3", "4", "5"]
            .iter()
            .any(|early| l == early)
    })
}
/// Registration accepts the parts in every place, and so does an override. A granted static ability
/// can't have parts of an earlier layer, so there both refuse them.
#[track_caller]
fn accepted_everywhere(rows: &[(String, Value)]) {
    let old = everywhere(&json!([node("6", add_keyword("FLYING"))]))
        .into_iter()
        .map(|(_, _, face, ability)| build(json!([ability]), face).unwrap())
        .collect::<Vec<_>>();
    let mut tally = Tally::default();
    for (name, nodes) in rows {
        for ((place, held, face, ability), old) in everywhere(nodes).into_iter().zip(&old) {
            let result = build(json!([ability]), face).and_then(|d| {
                if held == Held::Printed && is_computed(nodes) {
                    return is_accepted_or(&d, STATIC_SIZE);
                }
                if place.starts_with("static granted") && is_before_layer_6(nodes) {
                    is_refused(&d, &[INNER, "of an ability granted in layer 6"])?;
                    return overridden(old, &d, false);
                }
                is_accepted(&d)?;
                overridden(old, &d, true)
            });
            tally.note(|| format!("{name}, {place}"), result);
        }
    }
    tally.finish();
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-001, REQ-DSL-014 (CR 613.1, 613.4): control. Every valid
/// modification, on every creature and on the source alone. No value known only in play is a
/// fault, except that a printed static ability takes no computed one (see [`STATIC_SIZE`]).
#[test]
fn req_ing_007_008_layer_001_dsl_014_control_modifications() {
    let mut rows = vec![];
    for (layer, m) in good_modifications() {
        rows.push((format!("{m} in {layer}"), json!([node(layer, m.clone())])));
        rows.push((
            format!("{m} in {layer} on SELF"),
            json!([node_on(layer, itself(), m)]),
        ));
    }
    accepted_everywhere(&rows);
}
/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003 (CR 613.6): control. Links and RULE parts.
#[test]
fn req_ing_007_008_layer_003_control_groups() {
    let rows: Vec<_> = good_groups()
        .into_iter()
        .map(|(n, nodes)| (n.to_owned(), nodes))
        .collect();
    accepted_everywhere(&rows);
}
/// REQ-ING-008: control. X, targets, and objects chosen in play.
#[test]
fn req_ing_008_control_values_and_objects_of_play() {
    let x = || math("ADD", json!("X"), lit(0));
    let mut tally = Tally::default();
    let effect_x = || {
        continuous(&json!([
            node("7c", size("MODIFY_PT", x(), json!(0))),
            node("7b", size("SET_BASE_PT", x(), x()))
        ]))
    };
    let mut x_spell = built(in_spell(effect_x()));
    x_spell.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{X}").unwrap());
    tally.note(|| "X of a spell".into(), {
        is_accepted(&x_spell.seal().unwrap())
    });
    let x_act = activated(OWN, json!([mana("{X}")]), json!([effect_x()]));
    tally.note(|| "X of an ability".into(), is_accepted(&built(x_act)));
    let aimed = json!({"ref": "TARGET", "slot": 0});
    for (layer, m) in good_modifications() {
        for mut ability in [
            in_spell(continuous(&json!([node_on(
                layer,
                aimed.clone(),
                m.clone()
            )]))),
            in_activated(continuous(&json!([node_on(
                layer,
                aimed.clone(),
                m.clone()
            )]))),
        ] {
            ability["targets"] = json!([target(0, creatures())]);
            let what = || format!("{m} in {layer} on a target, {}", ability["kind"]);
            tally.note(what, is_accepted(&built(ability.clone())));
        }
    }
    tally.finish();
}
/// REQ-ING-008, REQ-LAYER-001 (CR 604.3, 613.4a): control. Characteristic-defining abilities.
#[test]
fn req_ing_008_layer_001_control_characteristic_defining_abilities() {
    let mut rows = vec![
        ("4", json!({"op": "ADD_TYPES", "subtypes": ["Wall"]})),
        ("5", json!({"op": "SET_COLORS", "colors": ["B"]})),
        ("7a", size("SET_BASE_PT", json!(2), json!(2))),
    ];
    for v in live_values() {
        // A power that reads itself is not a control.
        if v.get("ATTR").is_none() {
            rows.push(("7a", size("SET_BASE_PT", v.clone(), v)));
        }
    }
    let mut tally = Tally::default();
    for (layer, m) in rows {
        let mut part = node_on(layer, itself(), m);
        part["isCDA"] = json!(true);
        for (place, shape, face, held) in STATICS {
            if held == Held::Printed {
                let nodes = json!([part]);
                let d = build(json!([shape(nodes.clone())]), face).unwrap();
                let result = if is_computed(&nodes) {
                    is_accepted_or(&d, STATIC_SIZE)
                } else {
                    is_accepted(&d)
                };
                tally.note(|| format!("{part}, {place}"), result);
            }
        }
    }
    tally.finish();
}
/// REQ-DSL-014, REQ-ING-008: control. Every keyword without required parameters, printed on a
/// card and granted; among them are the ones whose effects change types and colors. The trial
/// refuses READ_AHEAD on a card without chapter abilities; that is older than issue #442.
#[test]
fn req_dsl_014_ing_008_control_registered_keywords() {
    let registry = KeywordRegistry::with_all();
    let names: Vec<&str> = registry
        .iter()
        .filter(|m| m.params.iter().all(|p| !p.required))
        .map(|m| m.id)
        .collect();
    for needed in ["CHANGELING", "DEVOID", "FLYING"] {
        assert!(names.contains(&needed), "{names:?}");
    }
    // Keywords the trial refuses without a fault allowance, with the fault it accepts.
    const REFUSED_BY_TRIAL: &[(&str, &str)] = &[("READ_AHEAD", "missing chapter")];
    let mut tally = Tally::default();
    for keyword_id in names {
        // Flashback requires one of two alternative price parameters, Bushido one of two for its
        // number. Exercise all five printed and granted cases with an explicit one.
        let k = || {
            let params = if keyword_id == "FLASHBACK" {
                json!({"cost":[{"cost":"PAY_MANA","mana":"{2}{U}"}]})
            } else if keyword_id == "BUSHIDO" {
                json!({"n": 1})
            } else {
                Value::Null
            };
            keyword(OWN, keyword_id, params)
        };
        for kind in ["Creature", "Artifact"] {
            let d = card(THING, kind, &[], "{0}", json!([k()]));
            let result = match REFUSED_BY_TRIAL.iter().find(|(id, _)| *id == keyword_id) {
                Some((_, fault)) => is_accepted_or(&d, fault),
                None => is_accepted(&d),
            };
            tally.note(|| format!("{keyword_id} on a {kind}"), result);
        }
        let mut held = k();
        held["abilityId"] = json!(INNER);
        let nodes = json!([node("6", grant(held))]);
        for d in [
            as_static(nodes.clone()),
            in_spell(continuous(&nodes)),
            in_activated(continuous(&nodes)),
        ] {
            let what = || format!("{keyword_id} granted by a {}", d["kind"]);
            tally.note(what, is_accepted(&built(d.clone())));
        }
    }
    tally.finish();
}

// ---------------------------------------------------------------------------------------------
// Play.

const BEAR: &str = "test.bear";

fn plays_on(ability: Value, faulty: bool) {
    let (d, kind) = (built(ability.clone()), ability["kind"].clone());
    let mut l = open(&[d, bear(BEAR, json!([]))]);
    l.play(BEAR);
    let plain = l.permanent(BEAR)["evaluatedCharacteristics"].clone();
    l.play(THING);
    if kind == "ACTIVATED" {
        assert_eq!(l.counted(), (0, 0), "a fault before the ability resolves");
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, OWN);
        l.resolve();
    }
    // Every viewer is told the kind and no detail: `Live` asserts it after each step.
    assert_eq!(l.counted().1, 0, "{:?}", l.faults);
    assert_eq!(l.counted().0 > 0, faulty, "{:?}", l.faults);
    let now = l.permanent(BEAR)["evaluatedCharacteristics"].clone();
    assert_eq!(now == plain, faulty, "{plain} became {now}");
    let gained = if kind == "STATIC" { 0 } else { 3 };
    assert_eq!(l.life(), (20 + gained, 20), "the other effects happen");
    let mut again = l.restored();
    assert_eq!(again.hash(), l.hash());
    l.goes_on();
    again.goes_on();
    assert_eq!(again.hash(), l.hash());
    assert_eq!(l.restored().hash(), l.hash());
}
/// The abilities that grant `ability` to every creature.
fn granting_in_play(ability: Value) -> [(String, Value); 4] {
    let nodes = json!([node("6", grant(ability))]);
    let effect = json!([gain(1), continuous(&nodes), gain(2)]);
    [
        ("spell".into(), spell(effect.clone())),
        (
            "activated".into(),
            activated(OWN, json!([mana("{0}")]), effect.clone()),
        ),
        (
            "triggered".into(),
            triggered(OWN, json!({"kind": "ENTERS", "subject": itself()}), effect),
        ),
        ("static".into(), as_static(nodes)),
    ]
}
/// REQ-ING-008, REQ-DSL-014: a format may admit the card with a warning. The bare WARD is left
/// out with a public fault, the rest happens, and the match goes on, saves and restores.
#[test]
fn req_ing_008_dsl_014_bare_ward_is_left_out_in_play() {
    each_case(granting_in_play(keyword(INNER, "WARD", Value::Null)), |a| {
        plays_on(a, true)
    });
}
/// REQ-ING-008, REQ-DSL-014: control. A WARD with its cost is granted without a fault.
#[test]
fn req_ing_008_dsl_014_control_ward_is_granted_in_play() {
    each_case(granting_in_play(keyword(INNER, "WARD", ward())), |a| {
        plays_on(a, false);
    });
}

// ---------------------------------------------------------------------------------------------
// Hostile input (R12).

/// What must hold for any definition the schema lets through: no panic, a fault exactly when the
/// card is UNSUPPORTED, and an override accepted exactly when there is none. A definition that is
/// known to be `broken` has a fault that names the ability. Gives whether there was no fault.
fn is_consistent(d: &CardDefinitionDSL, broken: bool) -> Result<bool, String> {
    let mut clean = false;
    guarded(|| {
        let (status, faults) = judged(d);
        clean = faults.is_empty();
        let expected = if clean {
            SupportStatus::AutoParsed
        } else {
            SupportStatus::Unsupported
        };
        if status != expected || (broken && !faults.iter().any(|f| f.contains(OWN))) {
            return Err(format!("{status:?} {faults:?}"));
        }
        overridden(&built(in_spell(gain(1))), d, clean)
    })?;
    Ok(clean)
}

/// REQ-ING-008, REQ-ING-010a: chains of grants up to the depth the schema reads. A good one is
/// accepted, and a bad modification at its end is always found.
#[test]
fn req_ing_008_010a_deep_grants_are_judged() {
    let chain = |depth: usize, end: Value| {
        (0..depth).fold(json!([end]), |nodes, n| {
            json!([node("6", grant(stat(&format!("zq_{n}"), nodes)))])
        })
    };
    let mut tally = Tally::default();
    let mut deepest = 0;
    for depth in 1..200 {
        let good = chain(depth, node("6", add_keyword("FLYING")));
        let broken = chain(depth, node("6", json!({"op": "NO_SUCH_OP"})));
        let shapes: [fn(Value) -> Value; 2] = [as_static, |n| in_spell(continuous(&n))];
        for (what, shape) in ["static", "spell"].into_iter().zip(shapes) {
            if let Ok(d) = build(json!([shape(good.clone())]), Face::Front) {
                deepest = depth;
                tally.note(|| format!("good, {what}, {depth}"), is_accepted(&d));
            }
            if let Ok(d) = build(json!([shape(broken.clone())]), Face::Front) {
                tally.note(|| format!("bad, {what}, {depth}"), is_refused(&d, &[]));
            }
        }
    }
    assert!((5..199).contains(&deepest), "{deepest}");
    tally.finish();
}

fn odd_values() -> Vec<Value> {
    vec![
        json!(null),
        json!(true),
        json!(0),
        json!(-1),
        json!((1_i64 << 53) - 1),
        json!(""),
        json!("x"),
        json!("X"),
        json!("\u{e9}\u{0}\n"),
        json!("Q".repeat(5000)),
        json!([]),
        json!([[]]),
        json!([null]),
        json!([7]),
        json!(["", ""]),
        json!({}),
        json!({"": 1}),
        json!({"LITERAL": 1}),
        json!({"LITERAL": "x"}),
        json!({"MATH": {"op": "MUL", "lhs": {"LITERAL": 9_007_199_254_740_991_i64},
            "rhs": {"LITERAL": 9_007_199_254_740_991_i64}}}),
        json!({"op": "ADD_ABILITY", "ability": {}}),
        json!({"kind": "KEYWORD", "abilityId": {}, "keyword": []}),
    ]
}
/// The operations with their layer and members.
const OPS: [(&str, &str, &[&str]); 13] = [
    ("REMOVE_BRACKETED_TEXT", "3", &["odd"]),
    ("REPLACE_TEXT_WORD", "3", &["category", "from", "to", "odd"]),
    ("ADD_KEYWORD", "6", &["keyword", "params", "odd"]),
    ("REMOVE_KEYWORD", "6", &["keyword"]),
    ("ADD_ABILITY", "6", &["ability", "odd"]),
    ("ADD_ABILITIES", "6", &["abilities", "odd"]),
    ("REMOVE_ALL_ABILITIES", "6", &["odd"]),
    ("SET_BASE_PT", "7b", &["power", "toughness", "odd"]),
    ("MODIFY_PT", "7c", &["power", "toughness", "odd"]),
    (
        "ADD_TYPES",
        "4",
        &["cardTypes", "supertypes", "subtypes", "defines", "odd"],
    ),
    (
        "SET_TYPES",
        "4",
        &["cardTypes", "supertypes", "subtypes", "defines", "odd"],
    ),
    ("SET_COLORS", "5", &["colors", "odd"]),
    ("NO_SUCH_OP", "6", &["odd"]),
];
/// A valid modification of each operation that has one.
fn sample(op: &str) -> Value {
    good_modifications()
        .into_iter()
        .map(|(_, m)| m)
        .find(|m| m["op"] == op)
        .unwrap_or_else(|| json!({"op": op, "keyword": "FLYING"}))
}
/// Whether no modification can work with this value of the member. The rest is not judged here.
fn hopeless(member: &str, v: &Value) -> bool {
    match member {
        "category" | "from" | "to" | "keyword" => v.as_str().is_none_or(str::is_empty),
        "ability" => v.get("abilityId").is_none_or(|id| !id.is_string()),
        "abilities" => v
            .as_array()
            .is_none_or(|a| a.iter().any(|x| !x.is_object())),
        "colors" => v.as_array().is_none_or(|a| {
            a.iter()
                .any(|x| !["W", "U", "B", "R", "G"].iter().any(|c| x == c))
        }),
        "cardTypes" | "supertypes" | "subtypes" if !v.is_null() => v
            .as_array()
            .is_none_or(|a| a.iter().any(|x| x.as_str().is_none_or(str::is_empty))),
        _ => false,
    }
}

/// REQ-ING-008, REQ-ING-010a: any JSON in any member, in a resolved effect, a static ability and
/// a granted one. A value of the wrong type is a fault.
#[test]
fn req_ing_008_010a_odd_members_never_panic() {
    let mut tally = Tally::default();
    for (op, layer, members) in OPS {
        for member in members {
            for v in odd_values() {
                let mut m = sample(op);
                m[*member] = v.clone();
                let nodes = json!([node(layer, m)]);
                for (place, ability) in [
                    ("spell", in_spell(continuous(&nodes))),
                    ("static", as_static(nodes.clone())),
                    ("granted", static_grants_static(nodes.clone())),
                ] {
                    let Ok(d) = build(json!([ability]), Face::Front) else {
                        continue;
                    };
                    let broken =
                        op == "NO_SUCH_OP" || op == "REMOVE_KEYWORD" || hopeless(member, &v);
                    let result = is_consistent(&d, broken).map(|_| ());
                    let short: String = v.to_string().chars().take(60).collect();
                    tally.note(|| format!("{op}.{member} = {short}, {place}"), result);
                }
            }
        }
    }
    assert!(tally.total > 1000, "{}", tally.total);
    tally.finish();
}

/// REQ-ING-008, REQ-LAYER-001 (CR 613.1): generated groups of parts. None panics, and one with an
/// unknown operation or an operation in the wrong layer is never accepted.
#[test]
fn req_ing_008_layer_001_generated_modifications_never_panic() {
    const LAYERS: [&str; 11] = ["1a", "1b", "2", "3", "4", "5", "6", "7a", "7b", "7c", "7d"];
    let mut seed = 0x0442_0442_9E37_79B9_u64;
    let mut below = |n: usize| {
        // xorshift64
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    let odd = odd_values();
    let good = good_modifications();
    let mut tally = Tally::default();
    let (mut accepted, mut wrong) = (0, 0);
    for case in 0..1500 {
        let mut nodes = vec![];
        let mut is_wrong = false;
        for _ in 0..=below(3) {
            let (op, home, members) = OPS[below(OPS.len())];
            let mut m = sample(op);
            let mut layer = home;
            match below(5) {
                0 => m[members[below(members.len())]] = odd[below(odd.len())].clone(),
                1 => layer = LAYERS[below(LAYERS.len())],
                2 => {
                    m.as_object_mut()
                        .unwrap()
                        .remove(members[below(members.len())]);
                }
                _ => {
                    let (l, g) = &good[below(good.len())];
                    (layer, m) = (l, g.clone());
                }
            }
            let op = m["op"].as_str().unwrap();
            let own = OPS.iter().find(|o| o.0 == op).unwrap().1;
            is_wrong |= layer != own || ["NO_SUCH_OP", "REMOVE_KEYWORD"].contains(&op);
            let affected = match below(8) {
                0 => same_as(LAYERS[below(LAYERS.len())]),
                1 => itself(),
                _ => creatures(),
            };
            nodes.push(node_on(layer, affected, m));
        }
        let nodes = json!(nodes);
        let places = everywhere(&nodes);
        let (place, _, face, ability) = places[below(places.len())].clone();
        let Ok(d) = build(json!([ability]), face) else {
            continue;
        };
        let result = is_consistent(&d, is_wrong).map(|clean| {
            accepted += usize::from(clean);
        });
        wrong += usize::from(is_wrong);
        let what: String = format!("case {case}, {place}: {nodes}")
            .chars()
            .take(400)
            .collect();
        tally.note(|| what, result);
    }
    assert!(accepted > 100 && wrong > 100, "{accepted} {wrong}");
    tally.finish();
}
