// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A keyword written in a short form plays exactly like the long form, printed and granted
//! (REQ-DSL-014, REQ-ING-008, REQ-ING-010a, REQ-SBA-001; CR 702.5, 702.6, 702.21, 702.37, 702.62,
//! 702.143, 702.168, 702.170). Synthetic definitions only.
use crate::api::test_support::{P1, P2, config, defs};
use crate::api::{ForkOptions, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget, PendingChoiceRequest};
use crate::fork::UnknownCardPrior;
use crate::format::{DeckEntry, DeckSubmission, TimeoutPolicy};
use crate::mana::{ManaType, ManaUnit};
use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use crate::view::Viewer;
use crate::zones::{Position, ZoneId};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SUBJECT: &str = "test.subject";
const BEAR: &str = "test.bear";
const LAND: &str = "test.land";
const LUMINARY: &str = "test.luminary";
const WAKE: &str = "test.wake";
const GRANT: &str = "test.grant";
const BOLT: &str = "test.bolt";
const FILLER: &str = "test.filler";

fn card(id: &str, kind: &str, subtype: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes = vec![subtype.into()];
    f.subtypes.retain(|s| !s.is_empty());
    if kind != "Creature" {
        f.power = None;
        f.toughness = None;
    }
    f.loyalty = (kind == "Luminary").then_some(4);
    f.mana_cost = (kind != "Land")
        .then(|| ManaCostDSL::parse(cost).ok())
        .flatten();
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    d.seal().expect("seals")
}

fn keyword(name: &str, params: &Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"k","keyword":name,"params":params})
}

fn mana(cost: &str) -> Value {
    json!({"cost":"PAY_MANA","mana":cost})
}

fn change(id: &str, effects: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":id,"effects":effects}])
}

/// Whether registration takes `d`, and the faults it reports.
fn registered(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![d.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let status = e
        .card_definition(&d.card_def_id)
        .expect("card")
        .support_status;
    let faults = e.get_card_support_report().into_iter();
    (status, faults.flat_map(|r| r.faults).collect())
}

/// `v` without what may differ between two spellings of a keyword: the abilities as written and
/// the hashes over them.
fn plain(v: Value) -> Value {
    match v {
        Value::Object(m) => m
            .into_iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "abilities" | "definitionHash" | "stateHash" | "matchId"
                )
            })
            .map(|(k, v)| (k, plain(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(a) => a.into_iter().map(plain).collect(),
        v => v,
    }
}

/// A match in the first main phase of player 1, arranged card by card.
struct Bench {
    e: RulesEngine,
    id: MatchSessionId,
    /// The state after every step, with the offers.
    story: Vec<Value>,
}

impl Bench {
    fn new(cards: Vec<CardDefinitionDSL>) -> Bench {
        let mut e = RulesEngine::new();
        let mut all = cards;
        all.push(card(FILLER, "Artifact", "", "{99}", json!([])));
        let report = e.register_card_definitions(all);
        assert!(report.rejected.is_empty(), "{report:?}");
        let faults = e.get_card_support_report().into_iter();
        let faults: Vec<_> = faults.flat_map(|r| r.faults).collect();
        assert!(faults.is_empty(), "{faults:?}");
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.deck.max_copies = 60;
        c.format.starting_hand_size = 1;
        c.starting_player = Some(P1);
        c.decks = vec![
            DeckSubmission {
                leader_colors: Default::default(),
                card_colors: Default::default(),
                sticker_sheets: Vec::new(),
                command_zone: vec![],
                main: vec![DeckEntry {
                    card_def_id: FILLER.into(),
                    count: 20,
                }],
                sideboard: vec![],
            };
            2
        ];
        let id = e.create_match(c, 7).expect("match");
        let mut b = Bench {
            e,
            id,
            story: vec![],
        };
        b.until(1, P1);
        b
    }
    fn state(&self) -> Value {
        json!(self.e.get_omniscient_state(self.id).expect("state"))
    }
    fn question(&self) -> PendingChoiceRequest {
        let q = self.e.get_pending_choice(self.id).expect("session");
        q.expect("the match goes on")
    }
    fn offers(&self) -> Vec<R> {
        match self.question().payload {
            ChoicePayload::PriorityAction { actions, .. } => actions,
            q => panic!("no priority: {q:?}"),
        }
    }
    fn answer(&mut self, response: R) {
        let q = self.question();
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        let r = self.e.submit_action(self.id, q.chooser, action);
        r.expect("accepted");
    }
    fn usual(q: &PendingChoiceRequest) -> R {
        match &q.payload {
            ChoicePayload::PriorityAction { .. } => R::PassPriority,
            ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
            ChoicePayload::PayManaAndCosts { auto_pay: true, .. } => R::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
            _ if q.validate(&R::Yes).is_ok() => R::Yes,
            _ => q.default_on_timeout.clone(),
        }
    }
    fn open(&self) -> bool {
        matches!(
            self.question().payload,
            ChoicePayload::PriorityAction { .. }
        )
    }
    fn stack(&self) -> usize {
        self.state()["zones"]["stack"]
            .as_array()
            .expect("stack")
            .len()
    }
    /// Answers with the usual answers until `player` has priority in the main phase of `turn`.
    fn until(&mut self, turn: u64, player: PlayerId) {
        for _ in 0..300 {
            let info = self.state()["turnInfo"].clone();
            if self.open()
                && self.question().chooser == player
                && info["turnNumber"] == turn
                && info["phase"] == "PRECOMBAT_MAIN"
                && self.stack() == 0
            {
                return self.note("turn");
            }
            let answer = Self::usual(&self.question());
            self.answer(answer);
        }
        panic!("not reached: {}", self.state()["turnInfo"]);
    }
    /// Resolves the stack, with the targets `at`. Other questions get their usual answer.
    fn settle(&mut self, at: &[ObjectId]) {
        for _ in 0..80 {
            let q = self.question();
            if self.open() && self.stack() == 0 {
                return self.note("settled");
            }
            let answer = match &q.payload {
                ChoicePayload::ChooseTargets { .. } if !at.is_empty() => R::SelectTargets {
                    targets: at.iter().map(|o| vec![ChoiceTarget::Object(*o)]).collect(),
                },
                _ => Self::usual(&q),
            };
            self.answer(answer);
        }
        panic!("the stack does not empty: {:?}", self.question());
    }
    fn note(&mut self, what: &str) {
        let offers = json!(self.offers());
        self.story.push(plain(json!([what, offers, self.state()])));
    }
    fn arrange(&mut self, command: SandboxCommand) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: true,
        };
        let r = self.e.execute_sandbox_command(self.id, &request);
        r.unwrap_or_else(|e| panic!("{e:?}: {request:?}"));
    }
    /// The newest object of this definition in `zone`, a name in the state.
    fn find(&self, zone: &str, name: &str) -> Option<Value> {
        fn all(v: &Value, name: &str, out: &mut Vec<Value>) {
            match v {
                Value::Object(m) if m.get("cardDefId").is_some_and(|d| d == name) => {
                    out.push(v.clone());
                }
                Value::Object(m) => m.values().for_each(|v| all(v, name, out)),
                Value::Array(a) => a.iter().for_each(|v| all(v, name, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        all(&self.state()["zones"][zone], name, &mut out);
        out.into_iter().max_by_key(|o| id_of(o).get())
    }
    fn get(&self, zone: &str, name: &str) -> ObjectId {
        let found = self.find(zone, name);
        id_of(&found.unwrap_or_else(|| panic!("no {name} in {zone}: {}", self.state()["zones"])))
    }
    fn put(&mut self, name: &str, zone: ZoneId, owner: PlayerId) -> ObjectId {
        self.arrange(SandboxCommand::SpawnCard {
            card_def_id: name.into(),
            zone,
            position: Position::Top,
            owner,
            controller: owner,
            face_down: false,
        });
        let zone = match zone {
            ZoneId::Hand(_) => "hands",
            _ => "battlefield",
        };
        self.get(zone, name)
    }
    fn field(&mut self, name: &str) -> ObjectId {
        self.put(name, ZoneId::Battlefield, P1)
    }
    fn hand(&mut self, name: &str) -> ObjectId {
        self.put(name, ZoneId::Hand(P1), P1)
    }
    /// The permanent leaves without a trace.
    fn bury(&mut self, object: ObjectId) {
        self.arrange(SandboxCommand::MoveObject {
            object,
            to: ZoneId::Graveyard(P1),
            position: Position::Top,
            bypass_replacements: true,
            bypass_triggers: true,
        });
        self.note("buried");
    }
    fn pool(&mut self, player: PlayerId, n: usize) {
        let unit = ManaUnit::new(ManaType::Colorless, ObjectId::new(1));
        self.arrange(SandboxCommand::MutatePlayer {
            player,
            mutations: vec![PlayerMutation::SetManaPool(vec![unit; n])],
        });
        self.note("pool");
    }
    fn mana_left(&self, player: usize) -> i64 {
        let pool = self.state()["players"][player]["manaPool"].clone();
        let pool = pool.as_array().expect("pool").iter();
        pool.map(|u| u["amount"].as_i64().expect("amount")).sum()
    }
    /// Every subject gets the keyword, if [`GRANT`] is a card of this match.
    fn grant(&mut self) {
        if self.e.card_definition(GRANT).is_some() {
            let id = self.field(GRANT);
            assert!(self.take(id, "ACTIVATE", &[]));
        }
    }
    /// The offered action for `object` that `wanted` accepts.
    fn offer(&self, object: ObjectId, wanted: &str) -> Option<R> {
        self.offers().into_iter().find(|a| match a {
            R::Activate {
                object: o,
                ability_id,
            } => {
                *o == object
                    && wanted == "ACTIVATE"
                    && (ability_id.contains(".k0") || ability_id == "grant")
            }
            R::SpecialAction { object: o, kind } => *o == object && wanted == kind,
            R::InitiateCast {
                object: o,
                cast_mode,
                ..
            } => *o == object && wanted == format!("CAST {cast_mode}"),
            _ => false,
        })
    }
    /// Takes that action, if it is offered, and resolves the stack.
    fn take(&mut self, object: ObjectId, wanted: &str, at: &[ObjectId]) -> bool {
        let Some(action) = self.offer(object, wanted) else {
            self.note("not offered");
            return false;
        };
        self.answer(action);
        self.settle(at);
        true
    }
}

fn id_of(o: &Value) -> ObjectId {
    let id = o["objectId"].as_str().expect("id");
    ObjectId::new(id.trim_start_matches("OBJ_").parse().expect("number"))
}

/// The other cards. `granted` is the zone in which [`GRANT`] gives every subject a keyword.
fn others(granted: Option<(&str, &str, &Value)>) -> Vec<CardDefinitionDSL> {
    let lands = json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[{"pred":"IS_LAND"},
        {"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}]});
    let wake = json!([
        {"type":"CHAR","layer":"4","affected":lands,
            "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
        {"type":"CHAR","layer":"7b","affected":lands,
            "modification":{"op":"SET_BASE_PT","power":2,"toughness":2}}]);
    let bolt = json!([{"kind":"SPELL","abilityId":"run",
        "targets":[{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    let mut out = vec![
        card(BEAR, "Creature", "", "{0}", json!([])),
        card(LAND, "Land", "", "", json!([])),
        card(LUMINARY, "Luminary", "", "{0}", json!([])),
        card(WAKE, "Artifact", "", "{0}", change("wake", wake)),
        card(BOLT, "Instant", "", "{0}", bolt),
    ];
    if let Some((zone, name, params)) = granted {
        let subjects =
            ["Equipment", "Aura", "Elf"].map(|s| json!({"pred":"HAS_SUBTYPE","value":{"name":s}}));
        let grant = json!([{"kind":"ACTIVATED","abilityId":"grant","cost":[mana("{0}")],
            "effect":[{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
                "effects":[{"type":"CHAR","layer":"6",
                    "affected":{"zones":[zone],"op":"OR","conditions":subjects},
                    "modification":{"op":"ADD_KEYWORD","keyword":name,"params":params}}]}]}]);
        out.push(card(GRANT, "Artifact", "", "{0}", grant));
    }
    out
}

/// A match with the subject, which has the keyword in print or by [`GRANT`].
fn bench(kind: &str, subtype: &str, kw: &str, params: &Value, granted: bool) -> Bench {
    // An Aura needs an enchant ability of its own.
    let own = match (granted, subtype) {
        (false, _) => json!([keyword(kw, params)]),
        (true, "Aura") => {
            let object = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
            json!([{"kind":"KEYWORD","abilityId":"own","keyword":"ENCHANT","params":{"object":object}}])
        }
        (true, _) => json!([]),
    };
    let zone = if subtype == "Elf" {
        "HAND"
    } else {
        "BATTLEFIELD"
    };
    let mut cards = others(granted.then_some((zone, kw, params)));
    cards.push(card(SUBJECT, kind, subtype, "{1}", own));
    Bench::new(cards)
}

/// What happened, and every state on the way.
type Story = (Value, Vec<Value>);

/// CR 702.6a, 702.6e, 301.5, 704.5n: equips a creature or a luminary for two mana.
fn equip(params: &Value, granted: bool) -> Story {
    let mut b = bench("Artifact", "Equipment", "EQUIP", params, granted);
    b.field(WAKE);
    let gear = b.field(SUBJECT);
    b.grant();
    let bear = b.field(BEAR);
    // Cast, so that it enters with its loyalty.
    let luminary = b.hand(LUMINARY);
    b.take(luminary, "CAST NORMAL", &[]);
    let luminary = b.get("battlefield", LUMINARY);
    let to = if params.get("luminary").is_some() {
        luminary
    } else {
        bear
    };
    b.pool(P1, 1);
    let early = b.offer(gear, "ACTIVATE").is_some();
    b.pool(P1, 5);
    let used = b.take(gear, "ACTIVATE", &[to]);
    let on = b.find("battlefield", SUBJECT).expect("gear")["attachedTo"].clone();
    let seen = json!({"early":early,"used":used,"left":b.mana_left(0),"on":on == format!("OBJ_{}", to.get())});
    (seen, b.story)
}

/// CR 702.5a, 303.4c, 704.5m: an Aura on an animated land, which stops being a creature.
fn enchant(params: &Value, granted: bool) -> Story {
    let mut b = bench("Enchantment", "Aura", "ENCHANT", params, granted);
    let wake = b.field(WAKE);
    let land = b.field(LAND);
    let aura = b.hand(SUBJECT);
    b.pool(P1, 1);
    let used = b.take(aura, "CAST NORMAL", &[land]);
    let on = b.find("battlefield", SUBJECT).is_some();
    b.grant();
    b.bury(wake);
    let left = b.find("graveyards", SUBJECT).is_some();
    (json!({"used":used,"on":on,"left":left}), b.story)
}

/// CR 702.37c, 702.37e, 702.168a, 702.168d: casts the card face down and turns it face up.
fn face_down(kw: &str, params: &Value, granted: bool) -> Story {
    let mut b = bench("Creature", "Elf", kw, params, granted);
    let id = b.hand(SUBJECT);
    b.grant();
    b.pool(P1, 3);
    let cast = b.take(id, &format!("CAST {kw}"), &[]);
    let Some(down) = b.find("battlefield", SUBJECT) else {
        return (json!({ "cast": cast }), b.story);
    };
    let down = id_of(&down);
    b.pool(P1, 1);
    let early = b.offer(down, "TURN_FACE_UP").is_some();
    b.pool(P1, 5);
    let up = b.take(down, "TURN_FACE_UP", &[]);
    let counters = b.find("battlefield", SUBJECT).expect("card")["counters"].clone();
    let seen = json!({"cast":cast,"early":early,"up":up,"left":b.mana_left(0),
        "counters":counters});
    (seen, b.story)
}

/// CR 702.21a, 702.168a: whether a face-down permanent survives a spell of an opponent who has
/// this much mana.
fn survives(kw: &str, params: &Value, pool: usize) -> bool {
    let mut b = bench("Creature", "Elf", kw, params, false);
    let id = b.hand(SUBJECT);
    b.pool(P1, 3);
    assert!(b.take(id, &format!("CAST {kw}"), &[]));
    let down = b.get("battlefield", SUBJECT);
    let bolt = b.put(BOLT, ZoneId::Hand(P2), P2);
    b.pool(P2, pool);
    b.answer(R::PassPriority);
    assert!(b.take(bolt, "CAST NORMAL", &[down]));
    b.find("battlefield", SUBJECT).is_some()
}

/// CR 702.62a, 702.143a, 702.170a: exiles the card with the special action and casts it later.
fn exiled(kw: &str, params: &Value, granted: bool) -> Story {
    let mut b = bench("Creature", "Elf", kw, params, granted);
    let id = b.hand(SUBJECT);
    b.grant();
    b.pool(P1, 5);
    let action = b.take(id, kw, &[]);
    let left = b.mana_left(0);
    if b.find("exile", SUBJECT).is_none() {
        return (json!({ "action": action }), b.story);
    }
    b.until(3, P1);
    b.pool(P1, 5);
    let mut cast = false;
    if let Some(card) = b.find("exile", SUBJECT) {
        cast = b.take(id_of(&card), &format!("CAST {kw}"), &[]);
    }
    let seen = json!({"action":action,"left":left,"cast":cast,"after":b.mana_left(0),
        "on":b.find("battlefield", SUBJECT).is_some()});
    (seen, b.story)
}

/// Asserts that two stories have the same states and offers.
fn same(found: &[Value], expected: &[Value], what: &str) {
    assert_eq!(found.len(), expected.len(), "{what}");
    for (i, (f, e)) in found.iter().zip(expected).enumerate() {
        assert!(f == e, "{what}: step {i}\n{f}\n{e}");
    }
}

/// The story of `kw` with these parameters.
fn story(kw: &str, params: &Value, granted: bool) -> Story {
    match kw {
        "EQUIP" => equip(params, granted),
        "ENCHANT" => enchant(params, granted),
        "MORPH" | "DISGUISE" => face_down(kw, params, granted),
        _ => exiled(kw, params, granted),
    }
}

/// `others` with the cost, or the parameters of an enchant ability.
fn with(others: &Value, cost: &Value) -> Value {
    let mut out = others.clone();
    out["cost"] = cost.clone();
    out
}

/// Each keyword with its other parameters, the long form of its cost {2}, and the short forms.
fn cost_forms() -> Vec<(&'static str, Value, Value, Vec<Value>)> {
    let (text, node) = (json!("{2}"), mana("{2}"));
    let list = json!([node]);
    let single = vec![text.clone(), list.clone()];
    let several = vec![text.clone(), node.clone()];
    vec![
        ("EQUIP", json!({}), list.clone(), vec![text.clone()]),
        ("EQUIP", json!({"luminary":true}), list.clone(), vec![text]),
        ("MORPH", json!({}), node.clone(), single.clone()),
        (
            "MORPH",
            json!({"megamorph":true}),
            node.clone(),
            single.clone(),
        ),
        ("SUSPEND", json!({"n":1}), node, single),
        ("DISGUISE", json!({}), list.clone(), several.clone()),
        ("PLOT", json!({}), list.clone(), several.clone()),
        ("FORETELL", json!({}), list, several),
    ]
}

/// REQ-DSL-014, REQ-ING-008, REQ-ING-010a; CR 702.6a, 702.6e, 702.37c, 702.37e, 702.62a, 702.143a,
/// 702.168d, 702.170a: a card with a short form of a cost is accepted, and a match with it goes
/// through the same states and offers as one with the long form.
#[test]
fn req_dsl_014_printed_short_costs_play_like_long_ones() {
    for (kw, others, long, shorts) in cost_forms() {
        let expected = story(kw, &with(&others, &long), false);
        let counters = match others.get("megamorph") {
            Some(_) => json!({"+1/+1":1}),
            None => json!({}),
        };
        let seen = match kw {
            "EQUIP" => json!({"early":false,"used":true,"left":3,"on":true}),
            "MORPH" | "DISGUISE" => {
                json!({"cast":true,"early":false,"up":true,"left":3,"counters":counters})
            }
            // The last time counter casts the card without an action of its owner.
            "SUSPEND" => json!({"action":true,"left":3,"cast":false,"after":5,"on":true}),
            "PLOT" => json!({"action":true,"left":3,"cast":true,"after":5,"on":true}),
            _ => json!({"action":true,"left":3,"cast":true,"after":3,"on":true}),
        };
        assert_eq!(expected.0, seen, "{kw} {others}");
        for short in shorts {
            let found = story(kw, &with(&others, &short), false);
            assert_eq!(found.0, seen, "{kw} {others} {short}");
            same(&found.1, &expected.1, &format!("{kw} {others} {short}"));
        }
    }
}

/// REQ-CAST-001, REQ-DSL-014; CR 601.2b, 118.9b, 702.143a, 702.170d: a player who answers nothing
/// casts a plotted, foretold or flashback card all the same, in every form of the cost.
#[test]
fn req_cast_001_timeouts_complete_a_cast_for_an_alternative_cost() {
    let forms = [json!("{2}"), json!([mana("{2}")])];
    for (kw, cost) in ["PLOT", "FORETELL", "FLASHBACK"]
        .into_iter()
        .flat_map(|kw| forms.iter().map(move |cost| (kw, cost)))
    {
        // The macro of flashback takes a list only.
        if kw == "FLASHBACK" && cost.is_string() {
            continue;
        }
        let mut b = bench("Creature", "Elf", kw, &json!({ "cost": cost }), false);
        let id = b.hand(SUBJECT);
        let zone = if kw == "FLASHBACK" {
            b.bury(id);
            "graveyards"
        } else {
            b.pool(P1, 5);
            assert!(b.take(id, kw, &[]), "{kw} {cost}");
            b.until(3, P1);
            "exile"
        };
        b.pool(P1, 2);
        let card = b.get(zone, SUBJECT);
        let cast = b.offer(card, &format!("CAST {kw}"));
        b.answer(cast.unwrap_or_else(|| panic!("{kw} {cost}")));
        let mut asked = 0;
        while !b.open() {
            let q = b.question();
            asked += usize::from(matches!(q.payload, ChoicePayload::ChooseCostsAndX { .. }));
            b.e.submit_timeout(b.id, q.chooser).expect("accepted");
        }
        assert_eq!(asked, 1, "{kw} {cost}");
        assert_eq!(b.stack(), 1, "{kw} {cost}");
        assert_eq!(b.mana_left(0), if kw == "PLOT" { 2 } else { 0 });
    }
}

/// REQ-CAST-001, REQ-CORE-004, REQ-API-004 (R12); CR 601.2b: the default answer can depend on the
/// hand of the caster, and nobody else learns it: neither views, nor events, nor forks differ.
#[test]
fn req_core_004_default_of_the_costs_does_not_leak() {
    let discard = json!({"cost":"DISCARD","count":{"LITERAL":1},
        "selector":{"zones":["HAND"],"pred":"IS_CREATURE"}});
    let flashback = |id: &str, cost: Value| json!({"kind":"KEYWORD","abilityId":id,"keyword":"FLASHBACK","params":{"cost":cost}});
    let abilities = json!([
        flashback("k0", json!([mana("{1}"), discard])),
        flashback("k1", json!([mana("{2}")])),
    ]);
    let asked = |hand: &str, library: &str| {
        let mut cards = others(None);
        cards.push(card(SUBJECT, "Creature", "Elf", "{9}", abilities.clone()));
        let mut b = Bench::new(cards);
        let id = b.hand(SUBJECT);
        b.bury(id);
        b.hand(hand);
        b.arrange(SandboxCommand::SpawnCard {
            card_def_id: library.into(),
            zone: ZoneId::Library(P1),
            position: Position::Top,
            owner: P1,
            controller: P1,
            face_down: false,
        });
        b.pool(P1, 2);
        let object = b.get("graveyards", SUBJECT);
        let cast = b.offer(object, "CAST FLASHBACK").expect("offered");
        b.answer(cast);
        b
    };
    let mut benches = [asked(BEAR, WAKE), asked(WAKE, BEAR)];
    for (b, expected) in benches.iter().zip([0, 1]) {
        let R::ConfigureCosts { alternative, .. } = b.question().default_on_timeout else {
            panic!("{:?}", b.question());
        };
        assert_eq!(alternative, Some(expected));
    }
    // What a viewer sees in the match `id`. The state hash covers the hidden cards of a match.
    let seen = |e: &RulesEngine, id: MatchSessionId, viewer: Viewer| {
        json!([
            plain(json!(e.get_player_view(id, viewer).expect("view"))),
            e.get_domain_events(id, viewer).expect("events"),
        ])
    };
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        let [a, b] = benches.each_ref().map(|b| seen(&b.e, b.id, viewer));
        assert_eq!(a, b, "{viewer:?}");
    }
    let own = benches
        .each_ref()
        .map(|b| seen(&b.e, b.id, Viewer::Player(P1)));
    assert_ne!(own[0], own[1]);

    let prior = [(SUBJECT, 1), (BEAR, 6), (WAKE, 6), (FILLER, 20)];
    let list: BTreeMap<_, _> = prior.map(|(k, n)| (k.to_owned(), n)).into();
    let mut defaults = BTreeSet::new();
    for salt in 0..12 {
        let [a, b] = benches.each_mut().map(|b| {
            let options = ForkOptions {
                determinize_for: Some(P2),
                fork_salt: Some(salt),
                unknown_card_prior: UnknownCardPrior {
                    lists: BTreeMap::from([(P1, list.clone())]),
                },
            };
            let child = b.e.fork_match(b.id, options).expect("fork");
            let views = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator]
                .map(|viewer| seen(&b.e, child, viewer));
            (views, b.e.get_pending_choice(child).expect("fork"))
        });
        assert_eq!(a, b, "{salt}");
        defaults.insert(json!(a.1.expect("question").default_on_timeout).to_string());
    }
    // The question of a fork follows the sampled hand.
    assert_eq!(defaults.len(), 2, "{defaults:?}");
}

/// REQ-DSL-014, REQ-ING-008; CR 702.6a, 702.6e: a granted equip ability is offered and resolves in
/// both forms. So are the special actions of cards in hand (#496; CR 116.2, 113.1a). The grant ends
/// when the card is exiled (CR 400.7), so a suspended card stays there; a foretold one keeps the
/// ability it was foretold with, and with it a cost to be cast for; morph and disguise stay with the spell that they allowed (CR 400.7a, 400.7g).
#[test]
fn req_dsl_014_granted_short_costs_play_like_long_ones() {
    for (kw, others, long, shorts) in cost_forms() {
        let expected = story(kw, &with(&others, &long), true);
        let seen = match kw {
            "EQUIP" => json!({"early":false,"used":true,"left":3,"on":true}),
            // The counter of a megamorph is put by the action, not by an ability of the permanent.
            "MORPH" | "DISGUISE" => json!({"cast":true,"early":false,"up":true,"left":3,
                "counters":if others.get("megamorph").is_some() { json!({"+1/+1":1}) } else { json!({}) }}),
            "PLOT" => json!({"action":true,"left":3,"cast":true,"after":5,"on":true}),
            "FORETELL" => json!({"action":true,"left":3,"cast":true,"after":3,"on":true}),
            _ => json!({"action":true,"left":3,"cast":false,"after":5,"on":false}),
        };
        assert_eq!(expected.0, seen, "{kw} {others}");
        for short in shorts {
            let found = story(kw, &with(&others, &short), true);
            assert_eq!(found.0, expected.0, "{kw} {others} {short}");
            same(&found.1, &expected.1, &format!("{kw} {others} {short}"));
        }
    }
}

/// REQ-DSL-014, REQ-ING-008; CR 702.37e, 702.62a: morph and suspend with several costs ask for all
/// of them.
#[test]
fn req_dsl_014_several_costs_are_all_paid() {
    let life = json!({"cost":"PAY_LIFE","amount":{"LITERAL":4}});
    let several = json!([mana("{2}"), life]);
    for (kw, others) in [("MORPH", json!({})), ("SUSPEND", json!({"n":1}))] {
        let (seen, states) = story(kw, &with(&others, &several), false);
        assert_eq!(seen["left"], 3, "{kw}");
        let last = states.last().expect("state");
        assert_eq!(last[2]["players"][0]["life"], 16, "{kw}");
    }
}

/// REQ-SBA-001, REQ-DSL-014; CR 702.5a, 702.5c, 303.4c, 704.5m: an Aura leaves when its permanent
/// stops being a creature, whether it says so in the short or the long form, printed or granted.
#[test]
fn req_sba_001_aura_leaves_when_its_permanent_is_no_creature() {
    let long = json!({"object":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    let short = json!({"what":"CREATURE"});
    for granted in [false, true] {
        let expected = story("ENCHANT", &long, granted);
        assert_eq!(expected.0, json!({"used":true,"on":true,"left":true}));
        let found = story("ENCHANT", &short, granted);
        assert_eq!(found.0, expected.0, "{granted}");
        same(&found.1, &expected.1, &format!("{granted}"));
    }
}

/// REQ-DSL-014; CR 702.21a, 702.168a, 708.2: the ward of a face-down permanent with disguise, which
/// the engine writes with the cost "{2}", counters the spell of an opponent who doesn't pay. A
/// face-down permanent with morph has none.
#[test]
fn req_dsl_014_ward_of_a_face_down_permanent() {
    let cost = json!({"cost":[mana("{2}")]});
    for (pool, alive) in [(0, true), (1, true), (2, false)] {
        assert_eq!(survives("DISGUISE", &cost, pool), alive, "{pool}");
    }
    assert!(!survives("MORPH", &json!({"cost":mana("{2}")}), 0));
}

/// REQ-ING-008, REQ-ING-010a: registration judges a card by what its keyword means, not by the form
/// it is written in. That holds for a cost with {X}, which supplies the X of the card or doesn't
/// (CR 107.3i), and for the limit of an X that a player chooses (CR 107.3f).
#[test]
fn req_ing_008_registration_does_not_depend_on_the_form() {
    use super::undefined_x_tests::{enters, square, tokens};
    let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let mut forms = vec![(
        "ENCHANT",
        json!({"object":creature}),
        json!({"what":"CREATURE"}),
    )];
    for cost in ["{2}", "{X}", "{X}{1}", "two"] {
        let (text, node) = (json!(cost), mana(cost));
        let list = json!([node]);
        for kw in ["WARD", "EQUIP", "DISGUISE", "PLOT", "FORETELL"] {
            forms.push((kw, json!({"cost":list}), json!({"cost":text})));
        }
        for kw in ["PLOT", "FORETELL"] {
            forms.push((kw, json!({"cost":list}), json!({"cost":node})));
        }
        for (kw, others) in [("MORPH", json!({})), ("SUSPEND", json!({"n":2}))] {
            for short in [&text, &list] {
                forms.push((kw, with(&others, &node), with(&others, short)));
            }
        }
    }
    let mut accepted = 0;
    let mut refused = 0;
    for (kw, long, short) in &forms {
        let [long, short] = [long, short].map(|params| {
            let k = keyword(kw, params);
            let word = json!({"op":"ADD_KEYWORD","keyword":kw,"params":params});
            let ability = json!({"op":"ADD_ABILITY","ability":k});
            let grant = |modification: Value| {
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"CHAR","layer":"6","affected":creature,
                        "modification":modification}]})
            };
            let wrapped = json!({"kind":"KEYWORD","abilityId":"s","keyword":"SOLVED",
                "params":{"ability":k}});
            let cards = [
                json!([k]),
                json!([k, enters(None, json!([tokens(square())]))]),
                json!([k, enters(None, json!([tokens(json!("X"))]))]),
                json!([enters(None, json!([grant(word)]))]),
                json!([enters(None, json!([grant(ability)]))]),
                json!([wrapped]),
            ];
            let kind = match *kw {
                "EQUIP" => ("Artifact", "Equipment"),
                "ENCHANT" => ("Enchantment", "Aura"),
                _ => ("Creature", "Elf"),
            };
            cards.map(|a| registered(&card(SUBJECT, kind.0, kind.1, "{1}", a)).0)
        });
        assert_eq!(short, long, "{kw}");
        let ok = |s: &&SupportStatus| **s == SupportStatus::AutoParsed;
        accepted += short.iter().filter(ok).count();
        refused += short.iter().filter(|s| !ok(s)).count();
    }
    assert!(accepted > 100 && refused > 50, "{accepted} {refused}");
}

/// REQ-DSL-014: `clippy.toml` refuses to expand a keyword as it is written anywhere in this crate.
/// If one of its entries stops working, the expectation below is unfulfilled and clippy fails.
#[test]
fn req_dsl_014_raw_expansion_is_a_lint_error() {
    use crate::keywords::{ALL_KEYWORDS, KeywordArgs, KeywordRegistry};
    let k = serde_json::from_value(keyword("EQUIP", &json!({"cost":"{2}"})));
    let k = k.expect("keyword");
    let registry = KeywordRegistry::with_all();
    #[expect(clippy::disallowed_methods, reason = "shows that the lint is on")]
    let one = registry.expand(&k);
    #[expect(clippy::disallowed_methods, reason = "shows that the lint is on")]
    let all = registry.expand_all(std::slice::from_ref(&k));
    #[expect(clippy::disallowed_methods, reason = "shows that the lint is on")]
    let args = KeywordArgs::new(&k);
    let by_hand = registry.get("EQUIP").map(|m| (m.expand)(&args));
    assert!(one.is_err() && all.is_err() && by_hand.is_some_and(|e| e.is_err()));
    assert!(ALL_KEYWORDS.expand(&k).is_ok());
}
