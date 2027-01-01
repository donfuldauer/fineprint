// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Computer players. They must make exactly the choices of `clients/lumen/src/host/bot.ts`:
//! the same random numbers, the same sums in the same order, the same stable sorting.

use crate::host::{list, seat_id};
use fineprint_bindings::Engine;
use serde_json::{Value, json};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Apprentice,
    Adept,
    Archmage,
}

impl Difficulty {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "apprentice" => Some(Self::Apprentice),
            "adept" => Some(Self::Adept),
            "archmage" => Some(Self::Archmage),
            _ => None,
        }
    }
}

/// The numbers in the definition of a card.
#[derive(Clone, Copy, Default)]
struct Amounts {
    damage: f64,
    toughness: f64,
    power: f64,
}

/// What the definition of a card says it does.
#[derive(Clone, Default)]
struct Intent {
    ops: BTreeSet<String>,
    damage: f64,
    toughness: f64,
    power: f64,
    /// What each point of an announced X adds to the three numbers.
    per_x: Amounts,
}

impl Intent {
    fn has(&self, op: &str) -> bool {
        self.ops.contains(op)
    }
    fn read(&mut self, v: &Value, depth: u32) {
        if depth > 24 {
            return;
        }
        match v {
            Value::Array(items) => items.iter().for_each(|x| self.read(x, depth + 1)),
            Value::Object(map) => {
                // Continuous effects may state a number without the wrapping.
                let literal = |key: &str| {
                    v[key]
                        .as_f64()
                        .unwrap_or_else(|| number(&v[key]["LITERAL"]))
                };
                if let Some(op) = v["op"].as_str() {
                    self.ops.insert(op.to_owned());
                    if op == "DEAL_DAMAGE" {
                        self.damage = self.damage.max(literal("amount"));
                        self.per_x.damage = self.per_x.damage.max(share_of_x(&v["amount"]));
                    } else if op == "MODIFY_PT" {
                        self.power += literal("power");
                        self.toughness += literal("toughness");
                        self.per_x.power += share_of_x(&v["power"]);
                        self.per_x.toughness += share_of_x(&v["toughness"]);
                    }
                }
                map.values().for_each(|x| self.read(x, depth + 1));
            }
            _ => {}
        }
    }
    /// The same with a known X.
    fn with_x(&self, x: f64) -> Self {
        Self {
            ops: self.ops.clone(),
            damage: self.damage.max(self.per_x.damage * x),
            toughness: self.toughness + self.per_x.toughness * x,
            power: self.power + self.per_x.power * x,
            per_x: self.per_x,
        }
    }
}

/// The mana of a cost with this X. A symbol with a choice counts as one mana of any kind.
fn mana_for(cost: &str, x: u64) -> Value {
    let mut out = BTreeMap::<&str, u64>::new();
    let mut rest = cost;
    while let Some((_, after)) = rest.split_once('{') {
        let Some((symbol, after)) = after.split_once('}') else {
            break;
        };
        rest = after;
        let (key, amount) = match symbol {
            "W" => ("white", 1),
            "U" => ("blue", 1),
            "B" => ("black", 1),
            "R" => ("red", 1),
            "G" => ("green", 1),
            "C" => ("colorless", 1),
            "S" => ("snow", 1),
            "X" => ("generic", x),
            n if (1..=6).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) => {
                ("generic", n.parse().unwrap_or(1))
            }
            _ => ("generic", 1),
        };
        if amount > 0 {
            *out.entry(key).or_default() += amount;
        }
    }
    json!(out)
}

/// The greatest X, at most `most`, with which this many mana pay the cost. Colors don't matter here.
fn affordable(cost: &str, mana: f64, most: f64) -> f64 {
    let fixed = mana_for(cost, 0);
    let fixed = sum(fixed
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, n)| number(n)));
    let times = cost.matches("{X}").count() as f64;
    ((mana - fixed) / times).floor().min(most).max(0.0)
}

/// No computer player looks for a greater X.
const MOST_X: f64 = 40.0;

/// How much of X an amount is: 1 for X, 2 for twice X, -1 for minus X, 0 for anything else.
fn share_of_x(v: &Value) -> f64 {
    if v == "X" {
        return 1.0;
    }
    let math = &v["MATH"];
    if math["op"] != "MUL" {
        return 0.0;
    }
    let (factor, other) = if math["lhs"] == "X" {
        (&math["rhs"], &math["lhs"])
    } else {
        (&math["lhs"], &math["rhs"])
    };
    if other == "X" {
        number(&factor["LITERAL"])
    } else {
        0.0
    }
}

/// The mana part of the cost of an activated ability, as its definition states it.
fn find_cost(v: &Value, id: &str, depth: u32, mana: &mut String) {
    if depth > 24 {
        return;
    }
    match v {
        Value::Array(items) => items.iter().for_each(|x| find_cost(x, id, depth + 1, mana)),
        Value::Object(map) => {
            if v["abilityId"] == id && v["cost"].is_array() {
                *mana = list(&v["cost"])
                    .iter()
                    .filter_map(|c| c["mana"].as_str())
                    .collect();
                return;
            }
            map.values().for_each(|x| find_cost(x, id, depth + 1, mana));
        }
        _ => {}
    }
}

/// An object as the player's own view shows it.
#[derive(Clone, Copy)]
struct Card<'a>(&'a Value);

impl<'a> Card<'a> {
    fn face(self) -> &'a Value {
        &self.0["evaluatedCharacteristics"]
    }
    fn id(self) -> &'a str {
        self.0["objectId"].as_str().unwrap_or_default()
    }
    fn definition(self) -> Option<&'a str> {
        self.0["cardDefId"].as_str()
    }
    fn controller(self) -> &'a str {
        self.0["controllerId"].as_str().unwrap_or_default()
    }
    fn has(self, keyword: &str) -> bool {
        list(&self.face()["abilities"])
            .iter()
            .any(|a| a["keyword"] == keyword)
    }
    fn is(self, kind: &str) -> bool {
        list(&self.face()["cardTypes"]).iter().any(|t| t == kind)
    }
    fn mana_value(self) -> f64 {
        number(&self.face()["manaValue"])
    }
    fn mana_cost(self) -> &'a str {
        self.face()["manaCost"].as_str().unwrap_or_default()
    }
    fn power(self) -> f64 {
        number(&self.face()["power"]).max(0.0)
    }
    fn toughness(self) -> f64 {
        number(&self.face()["toughness"]) - number(&self.0["markedDamage"])
    }
    fn tapped(self) -> bool {
        self.0["status"]["tapped"] == true
    }
    /// The player or permanent that this creature attacks.
    fn attacking(self) -> Option<&'a str> {
        self.0["combatState"]["attacking"].as_str()
    }
    fn fighting(self) -> bool {
        self.attacking().is_some() || !list(&self.0["combatState"]["blocking"]).is_empty()
    }
    /// Rough worth of a permanent, in thirds of a card.
    fn worth(self) -> f64 {
        if self.is("LAND") {
            return 1.5;
        }
        if !self.is("CREATURE") {
            return 3.0;
        }
        let mut v = 1.0 + self.power() * 1.4 + self.toughness().max(0.0) * 0.8;
        for (keyword, w) in [
            ("FLYING", 1.5),
            ("LIFELINK", 1.3),
            ("DEATHTOUCH", 1.6),
            ("FIRST_STRIKE", 1.0),
            ("DOUBLE_STRIKE", 2.5),
            ("TRAMPLE", 0.7),
            ("VIGILANCE", 0.6),
            ("INDESTRUCTIBLE", 3.0),
            ("HEXPROOF", 1.0),
            ("MENACE", 0.8),
        ] {
            if self.has(keyword) {
                v += w;
            }
        }
        v
    }
}

/// Everything a decision looks at.
struct Table<'a> {
    view: &'a Value,
    cards: BTreeMap<&'a str, Card<'a>>,
    mine: Vec<Card<'a>>,
    theirs: Vec<Card<'a>>,
    foe: Option<&'a Value>,
    me: String,
    life: f64,
}

impl<'a> Table<'a> {
    fn new(view: &'a Value, seat: u64) -> Self {
        let me = seat_id(seat);
        let zones = &view["zones"];
        let nested = |zone: &str| {
            zones[zone]
                .as_object()
                .into_iter()
                .flat_map(|z| z.values())
                .flat_map(list)
        };
        let board = list(&zones["battlefield"]);
        let cards = board
            .iter()
            .chain(list(&zones["stack"]))
            .chain(list(&zones["command"]))
            .chain(nested("graveyards"))
            .chain(nested("hands"))
            .filter_map(|c| Some((c["objectId"].as_str()?, Card(c))))
            .collect();
        let (mine, theirs) = board.iter().map(Card).partition(|c| c.controller() == me);
        let players = list(&view["players"]);
        let mut foes: Vec<_> = players.iter().filter(|p| is_foe(p, &me)).collect();
        foes.sort_by(|a, b| ascending(life(a), life(b)));
        Self {
            view,
            cards,
            mine,
            theirs,
            foe: foes.first().copied(),
            life: players
                .iter()
                .find(|p| p["playerId"] == me)
                .map_or(20.0, life),
            me,
        }
    }
    fn card(&self, id: &Value) -> Option<Card<'a>> {
        self.cards.get(object(id).as_str()).copied()
    }
    fn foes(&self) -> impl Iterator<Item = &'a Value> {
        list(&self.view["players"])
            .iter()
            .filter(|p| is_foe(p, &self.me))
    }
    fn stack(&self) -> &'a [Value] {
        list(&self.view["zones"]["stack"])
    }
    fn top(&self) -> Option<Card<'a>> {
        self.stack().first().map(Card)
    }
    fn turn(&self, key: &str) -> Option<&'a str> {
        self.view["turnInfo"][key].as_str()
    }
    fn main_phase(&self) -> bool {
        self.turn("activePlayerId") == Some(&self.me)
            && self.turn("phase").is_some_and(|p| p.contains("MAIN"))
            && self.stack().is_empty()
    }
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}
/// How many, from a request.
fn count(v: &Value) -> usize {
    v.as_u64()
        .map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX))
}
fn object(id: &Value) -> String {
    format!("OBJ_{id}")
}
fn life(player: &Value) -> f64 {
    number(&player["life"])
}
fn is_foe(player: &Value, me: &str) -> bool {
    player["playerId"] != me && player["inGame"] == true
}
fn ascending(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}
fn descending(a: f64, b: f64) -> Ordering {
    ascending(b, a)
}
/// Adds in the order given, as floating point sums depend on it.
fn sum(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(0.0, |n, v| n + v)
}

/// Plays from its own redacted view and request only, like a remote player would. It reads
/// the structure of card definitions, never their names, so it copes with any collection.
pub struct Bot {
    seat: u64,
    level: Difficulty,
    state: u32,
    intents: BTreeMap<String, Rc<Intent>>,
    window: String,
    tried: BTreeSet<String>,
    session: u64,
    playing: Option<Playing>,
}

/// What a player is casting or activating. The view doesn't show it before it is paid for, so
/// the first question about it tells the `source` that the later ones name.
struct Playing {
    object: Value,
    ability: Option<String>,
    source: Value,
    x: f64,
}

impl Bot {
    pub fn new(seat: u64, level: Difficulty, seed: u32) -> Self {
        Self {
            seat,
            level,
            state: seed ^ 0x9e37_79b9,
            intents: BTreeMap::new(),
            window: String::new(),
            tried: BTreeSet::new(),
            session: 0,
            playing: None,
        }
    }

    fn random(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
    fn slips(&mut self, chance: f64) -> bool {
        self.level == Difficulty::Apprentice && self.random() < chance
    }

    fn intent(&mut self, engine: &mut Engine, card: Option<Card>) -> Rc<Intent> {
        let id = card.and_then(Card::definition).unwrap_or_default();
        if let Some(found) = self.intents.get(id) {
            return found.clone();
        }
        let mut found = Intent::default();
        // An unknown card is simply unknown.
        if let Ok(definition) = engine.call("getCardDefinition", json!([id])) {
            found.read(&definition, 0);
        }
        let found = Rc::new(found);
        self.intents.insert(id.to_owned(), found.clone());
        found
    }

    /// Ways to make this mana, or none.
    fn plans(&self, engine: &mut Engine, cost: &Value) -> Vec<Value> {
        match engine.call("previewAutoTap", json!([self.session, self.seat, cost])) {
            Ok(Value::Array(plans)) => plans,
            _ => Vec::new(),
        }
    }

    /// The most that X should be, so that a spell doesn't kill its own caster.
    fn sensible(&self, engine: &mut Engine, it: &Intent, card: Option<Card>, table: &Table) -> f64 {
        let mut most = MOST_X;
        if it.has("LOSE_LIFE")
            || (it.per_x.damage > 0.0 && card.is_some_and(|c| is_global(engine, c)))
        {
            most = most.min(table.life - 1.0);
        }
        if it.has("DRAW") {
            let me = list(&table.view["players"])
                .iter()
                .find(|p| p["playerId"] == table.me);
            let left = me.and_then(|p| p["libraryCount"].as_f64());
            most = most.min(left.unwrap_or(MOST_X) - 1.0);
        }
        most.max(0.0)
    }

    /// The mana part of the cost of an activated ability. Empty when its definition is unknown.
    fn ability_cost(engine: &mut Engine, card: Option<Card>, id: &str) -> String {
        let mut mana = String::new();
        let card = card.and_then(Card::definition).unwrap_or_default();
        if let Ok(definition) = engine.call("getCardDefinition", json!([card])) {
            find_cost(&definition, id, 0, &mut mana);
        }
        mana
    }

    /// The costs with as much X as the mana pays. Nothing without an X in the mana cost.
    fn costs(&mut self, engine: &mut Engine, q: &Value, table: &Table) -> Vec<Value> {
        let (range, plain) = (
            list(&q["payload"]["xRange"]),
            &q["defaultOnTimeout"]["configureCosts"],
        );
        let Some(playing) = &self.playing else {
            return Vec::new();
        };
        if range.len() != 2
            || !plain.is_object()
            || !plain["alternative"].is_null()
            || playing.source != q["reason"]["source"]
        {
            return Vec::new();
        }
        // The engine offers more than the mana may pay, and an X that costs no mana as well.
        let card = table.card(&playing.object);
        let cost = match &playing.ability {
            Some(id) => Self::ability_cost(engine, card, id),
            None => card.map_or("", Card::mana_cost).to_owned(),
        };
        if !cost.contains("{X}") {
            return Vec::new();
        }
        let it = self.intent(engine, card);
        let most = number(&range[1]).min(self.sensible(engine, &it, card, table));
        let mut x = affordable(&cost, number(&range[1]), most) as u64;
        // At 1 without a plan, the payment fails and the spell goes back to the hand.
        while x > 1 && self.plans(engine, &mana_for(&cost, x)).is_empty() {
            x -= 1;
        }
        let x = x
            .max(most.min(1.0) as u64)
            .max(range[0].as_u64().unwrap_or(0));
        if let Some(playing) = &mut self.playing {
            playing.x = x as f64;
        }
        let mut answer = plain.clone();
        answer["x"] = json!(x);
        vec![json!({ "configureCosts": answer })]
    }

    /// Proposals in order of preference. The engine validates each one.
    pub fn answers(
        &mut self,
        engine: &mut Engine,
        session: u64,
        q: &Value,
    ) -> Result<Vec<Value>, String> {
        let view = engine.call("getPlayerView", json!([session, self.seat]))?;
        self.session = session;
        let mut out = self.think(engine, q, &Table::new(&view, self.seat));
        out.push(q["defaultOnTimeout"].clone());
        out.retain(|a| !a.is_null());
        Ok(out)
    }

    fn think(&mut self, engine: &mut Engine, q: &Value, table: &Table) -> Vec<Value> {
        let p = &q["payload"];
        if let Some(playing) = &mut self.playing
            && playing.source.is_null()
            && q["choiceType"] != "PRIORITY_ACTION"
        {
            playing.source = q["reason"]["source"].clone();
        }
        match q["choiceType"].as_str().unwrap_or_default() {
            "MULLIGAN_DECISION" => vec![mulligan(p, table)],
            "PRIORITY_ACTION" => self.priority(engine, p, table),
            "CHOOSE_TARGETS" => {
                if list(&p["slots"]).iter().any(|s| s["previous"].is_string()) {
                    return vec![q["defaultOnTimeout"].clone()];
                }
                let slots = list(&p["slots"]).iter();
                let targets: Vec<_> = slots
                    .map(|slot| self.targets(engine, q, slot, table))
                    .collect();
                vec![json!({ "selectTargets": { "targets": targets } })]
            }
            "CHOOSE_COSTS_AND_X" => self.costs(engine, q, table),
            "PAY_MANA_AND_COSTS" => {
                let cancel = if p["cancellable"] == true {
                    json!("cancelAndRollback")
                } else {
                    Value::Null
                };
                let pay = |auto: bool, abilities: &Value| {
                    json!({ "payCosts": {
                        "auto_pay": auto, "methods": [], "mana_abilities": abilities,
                    } })
                };
                if p["autoPay"] == true {
                    vec![pay(true, &json!([]))]
                } else if !list(&p["manaAbilities"]).is_empty() {
                    // Only the mana that is needed, else everything there is.
                    let cost = mana_for(p["lockedTotal"].as_str().unwrap_or_default(), 0);
                    let plans = self.plans(engine, &cost);
                    let taps = plans.iter().map(|s| list(&s["activations"]));
                    let plan = taps.into_iter().find(|taps| !taps.is_empty()).map(|taps| {
                        let taps = taps.iter().map(|t| json!([t["source"], t["abilityId"]]));
                        pay(false, &taps.collect())
                    });
                    plan.into_iter()
                        .chain([pay(false, &p["manaAbilities"]), cancel])
                        .collect()
                } else if p["optional"] == true {
                    vec![json!("declineOptionalPayment"), cancel]
                } else {
                    vec![cancel]
                }
            }
            "DECLARE_ATTACKERS" => vec![self.attack(p, table)],
            "DECLARE_BLOCKERS" => vec![
                self.block(p, table),
                json!({ "submitBlockers": { "blocks": [] } }),
            ],
            "SELECT_OBJECTS_FROM_ZONE" => vec![select(q, table)],
            "CHOOSE_OPTIONAL_TRIGGER" => vec![json!("yes"), json!("no")],
            "CHOOSE_PLAYER" => {
                let players = list(&p["players"]);
                let foe = table.foe.map(|f| &f["playerId"]);
                let target = players
                    .iter()
                    .find(|p| foe.is_some_and(|f| *f == format!("PLAYER_{p}")))
                    .or(players.first());
                vec![json!({ "submitPlayer": { "player": target } })]
            }
            "CHOOSE_MODES" => {
                let n = count(&q["min"]).max(1);
                let len = list(&p["labels"]).len();
                let start = (self.random() * len as f64).floor() as usize;
                (0..len)
                    .map(|i| {
                        let mut modes: Vec<_> =
                            (0..len).map(|k| (start + i + k) % len).take(n).collect();
                        modes.sort_unstable();
                        json!({ "selectModes": { "modes": modes } })
                    })
                    .collect()
            }
            "SHORTCUT_RESPONSE" => vec![json!("accept")],
            _ => Vec::new(),
        }
    }

    fn priority(&mut self, engine: &mut Engine, p: &Value, table: &Table) -> Vec<Value> {
        let key = format!(
            "{},{},{},{}",
            table.view["turnInfo"]["turnNumber"],
            table.turn("phase").unwrap_or_default(),
            table.turn("step").unwrap_or_default(),
            table.stack().len()
        );
        if key != self.window {
            self.window = key;
            self.tried.clear();
        }
        let top = table.top();
        self.playing = None;
        // Mana of other permanents only makes X greater when it is announced.
        let lands = table.mine.iter().filter(|c| c.is("LAND") && !c.tapped());
        let ready = lands.count() as f64;
        let has_creature = table.mine.iter().any(|c| c.is("CREATURE"));
        let mut answers: Vec<(f64, &Value, String)> = Vec::new();
        for action in list(&p["actions"]) {
            let (score, tag) = if let Some(play) = action.get("playLand") {
                // Prefer the colour that the hand needs most and the table lacks.
                let card = table.card(&play["object"]).and_then(Card::definition);
                let same = table.mine.iter().filter(|m| m.definition() == card).count();
                (100.0 - same as f64, format!("land{}", play["object"]))
            } else if let Some(cast) = action.get("initiateCast") {
                let Some(card) = table.card(&cast["object"]) else {
                    continue;
                };
                let cost = card.mana_value();
                let mut it = self.intent(engine, Some(card));
                if self.slips(0.18) {
                    continue;
                }
                let tag = format!("cast{}", cast["object"]);
                if card.mana_cost().contains("{X}") && !self.tried.contains(&tag) {
                    // With an X of 0 it would be wasted.
                    let most = self.sensible(engine, &it, Some(card), table);
                    let x = affordable(card.mana_cost(), ready, most);
                    if x < 1.0 {
                        continue;
                    }
                    it = Rc::new(it.with_x(x));
                }
                let score = if card.is("INSTANT") || card.is("SORCERY") {
                    self.spell(engine, &it, card, table)
                } else if top.is_some() {
                    0.0
                } else if card.is("CREATURE") {
                    40.0 + cost * 3.0
                } else {
                    let aura = it.has("ATTACH") || card.face().to_string().contains("Aura");
                    if aura && !has_creature {
                        0.0
                    } else {
                        34.0 + cost
                    }
                };
                (score, tag)
            } else if let Some(activate) = action.get("activate") {
                let ability = &activate["ability_id"];
                let Some(card) = table.card(&activate["object"]) else {
                    continue;
                };
                // Mana is tapped while paying. Everything else is tried once per window in my main phase.
                let known = list(&card.face()["abilities"])
                    .iter()
                    .any(|a| a["abilityId"] == *ability);
                if card.is("LAND") || !known || !table.main_phase() {
                    continue;
                }
                let it = self.intent(engine, Some(card));
                if it.has("NATIVE_EFFECT") && it.ops.len() == 1 {
                    continue;
                }
                if it.has("ATTACH") && (!has_creature || card.0["attachedTo"].is_string()) {
                    continue;
                }
                let ability = ability.as_str().unwrap_or_default();
                let tag = format!("act{}{ability}", activate["object"]);
                let cost = Self::ability_cost(engine, Some(card), ability);
                if cost.contains("{X}")
                    && !self.tried.contains(&tag)
                    && affordable(&cost, ready, 1.0) < 1.0
                {
                    continue;
                }
                (12.0, tag)
            } else if let Some(special) = action.get("specialAction") {
                (4.0, format!("special{}", special["object"]))
            } else {
                continue;
            };
            if score > 0.0 && !self.tried.contains(&tag) {
                answers.push((score, action, tag));
            }
        }
        answers.sort_by(|a, b| descending(a.0, b.0));
        let pass = json!("passPriority");
        match answers.into_iter().next() {
            None => vec![pass],
            Some((_, action, tag)) => {
                self.tried.insert(tag);
                let played = action.get("activate").or(action.get("initiateCast"));
                self.playing = played.map(|play| Playing {
                    object: play["object"].clone(),
                    ability: play["ability_id"].as_str().map(str::to_owned),
                    source: Value::Null,
                    x: 0.0,
                });
                vec![action.clone(), pass]
            }
        }
    }

    fn spell(&self, engine: &mut Engine, it: &Intent, card: Card, table: &Table) -> f64 {
        let top = table.top();
        let main = table.main_phase();
        let instant = card.is("INSTANT");
        let step = table.turn("step");
        let when = |yes: bool, score: f64| if yes { score } else { 0.0 };
        if ["COUNTER_SPELL", "COUNTER", "COUNTER_SPELL_OR_ABILITY"]
            .iter()
            .any(|op| it.has(op))
        {
            let worth_it = top.is_some_and(|t| t.controller() != table.me && t.mana_value() >= 2.0);
            return when(worth_it, 80.0);
        }
        if top.is_some() {
            return 0.0;
        }
        let creatures = |cards: &[Card<'_>]| -> Vec<f64> {
            // Worth of those that would not survive a spell on everything.
            cards
                .iter()
                .filter(|c| c.is("CREATURE"))
                .filter(|c| {
                    if it.damage != 0.0 {
                        c.toughness() <= it.damage
                    } else {
                        !c.has("INDESTRUCTIBLE") || it.has("MOVE")
                    }
                })
                .map(|c| c.worth())
                .collect()
        };
        if it.has("DESTROY")
            || it.has("MOVE")
            || it.has("EXILE")
            || (it.has("DEAL_DAMAGE") && it.damage != 0.0)
            || it.toughness < 0.0
        {
            if is_global(engine, card) {
                let total = |cards| sum(creatures(cards).into_iter());
                let gain = total(&table.theirs) - total(&table.mine);
                let enough = if self.level == Difficulty::Apprentice {
                    2.0
                } else {
                    5.0
                };
                return when(main && gain > enough, 60.0);
            }
            let reach = if it.damage != 0.0 {
                it.damage
            } else if it.toughness < 0.0 {
                -it.toughness
            } else {
                99.0
            };
            let best = table
                .theirs
                .iter()
                .filter(|c| c.is("CREATURE") && !c.has("HEXPROOF") && !c.has("SHROUD"))
                .filter(|c| c.toughness() <= reach)
                .filter(|c| !c.has("INDESTRUCTIBLE") || it.has("MOVE") || it.toughness < 0.0)
                .map(|c| c.worth())
                .fold(0.0, f64::max);
            let face = table.foes().map(life).fold(f64::INFINITY, f64::min);
            if it.damage != 0.0 && face <= it.damage {
                return 95.0;
            }
            if best >= if instant { 3.6 } else { 4.2 } {
                let fight = list(&table.view["zones"]["battlefield"])
                    .iter()
                    .any(|c| Card(c).attacking().is_some());
                return when(
                    main || (instant && (fight || step == Some("END"))),
                    52.0 + best,
                );
            }
            return when(
                it.damage != 0.0 && face <= 8.0 && (main || step == Some("END")),
                20.0,
            );
        }
        if it.power > 0.0 && (it.has("MODIFY_PT") || it.has("CREATE_CONTINUOUS_EFFECT")) {
            // Combat tricks only when one of mine is in a fight and it matters.
            let involved = table.mine.iter().any(|c| c.is("CREATURE") && c.fighting());
            return when(step == Some("DECLARE_BLOCKERS") && involved, 55.0);
        }
        if it.has("DRAW") {
            return when(main && table.life > 4.0, 30.0);
        }
        when(main, if it.has("CREATE_TOKEN") { 38.0 } else { 18.0 })
    }

    fn targets(
        &mut self,
        engine: &mut Engine,
        q: &Value,
        slot: &Value,
        table: &Table,
    ) -> Vec<Value> {
        let source = &q["reason"]["source"];
        let playing = self.playing.as_ref().filter(|p| p.source == *source);
        let (object, x) = playing.map_or((source, 0.0), |p| (&p.object, p.x));
        let card = table.card(object);
        let it = self.intent(engine, card).with_x(x);
        let helps = (it.power > 0.0
            || it.toughness > 0.0
            || it.has("ATTACH")
            || it.has("PUT_COUNTERS")
            || it.has("ADD_KEYWORD"))
            && it.damage == 0.0
            && !it.has("DESTROY");
        let score = |t: &Value| -> f64 {
            if let Some(player) = t.get("player") {
                let player = format!("PLAYER_{player}");
                let mine = player == table.me;
                if helps || (it.has("DRAW") && it.damage == 0.0) {
                    return if mine { 20.0 } else { -20.0 };
                }
                if mine {
                    return -50.0;
                }
                return match table.foe {
                    Some(foe) if foe["playerId"] == player => {
                        if it.damage > 0.0 && life(foe) <= it.damage {
                            100.0
                        } else {
                            3.4
                        }
                    }
                    _ => 2.0,
                };
            }
            let Some(c) = table.card(&t["object"]) else {
                return 0.0;
            };
            let own = c.controller() == table.me;
            if helps {
                let fighting = if c.fighting() { 6.0 } else { 0.0 };
                return if own { c.worth() + fighting } else { -20.0 };
            }
            if own {
                return -30.0 - c.worth();
            }
            let kills = if it.damage != 0.0 {
                c.toughness() <= it.damage
            } else if it.toughness < 0.0 {
                c.toughness() <= -it.toughness
            } else {
                !c.has("INDESTRUCTIBLE") || it.has("MOVE")
            };
            if kills { c.worth() + 1.0 } else { 0.5 }
        };
        let mut ranked: Vec<_> = list(&slot["legal"]).iter().map(|t| (score(t), t)).collect();
        ranked.sort_by(|a, b| descending(a.0, b.0));
        let good = ranked.iter().filter(|(s, _)| *s > 0.0).count();
        let wanted = count(&slot["min"]).max(count(&slot["max"]).min(good));
        if self.slips(0.15) && ranked.len() > 1 {
            ranked.rotate_left(1);
        }
        if let Some(max) = slot["total"]["max"].as_i64() {
            let mut left = i128::from(max);
            let mut chosen = vec![];
            let weights = list(&slot["total"]["values"]);
            for (_, target) in &ranked {
                if chosen.len() == wanted {
                    break;
                }
                if let Some(n) = weights
                    .iter()
                    .find(|w| &w["target"] == *target)
                    .and_then(|w| w["value"].as_i64())
                    .map(i128::from)
                    && n <= left
                {
                    chosen.push((**target).clone());
                    left -= n;
                }
            }
            return if chosen.len() < count(&slot["min"]) {
                list(&slot["current"]).to_vec()
            } else {
                chosen
            };
        }
        let groups = list(&slot["groups"]);
        if !groups.is_empty() {
            let minimum = count(&slot["min"]);
            if slot["distinctGroups"] == true {
                let mut seen = std::collections::BTreeSet::new();
                let mut picks = Vec::new();
                for (score, target) in &ranked {
                    if picks.len() == count(&slot["max"]) {
                        break;
                    }
                    if (*score > 0.0 || picks.len() < minimum)
                        && let Some(group) = groups.iter().position(|g| list(g).contains(target))
                        && seen.insert(group)
                    {
                        picks.push((*target).clone());
                    }
                }
                return if picks.len() >= minimum {
                    picks
                } else {
                    list(&slot["current"]).to_vec()
                };
            }
            for (_, t) in &ranked {
                if let Some(group) = groups.iter().map(list).find(|g| g.contains(t)) {
                    let picks: Vec<_> = ranked
                        .iter()
                        .filter(|(_, o)| group.contains(o))
                        .take(wanted)
                        .map(|(_, o)| (*o).clone())
                        .collect();
                    if picks.len() >= minimum {
                        return picks;
                    }
                }
            }
            return list(&slot["current"]).to_vec();
        }
        ranked
            .into_iter()
            .take(wanted)
            .map(|(_, t)| t.clone())
            .collect()
    }

    fn attack(&mut self, p: &Value, table: &Table) -> Value {
        struct Attack<'a> {
            id: &'a Value,
            card: Card<'a>,
            target: &'a Value,
        }
        let life_of = |t: &Value| {
            let id = format!("PLAYER_{}", t["player"]);
            list(&table.view["players"])
                .iter()
                .find(|p| p["playerId"] == id)
                .map_or(99.0, life)
        };
        let mut options: Vec<_> = list(&p["attackers"])
            .iter()
            .filter_map(|entry| {
                let targets = list(&entry[1]);
                let mut players: Vec<_> = targets
                    .iter()
                    .filter(|t| t.get("player").is_some())
                    .collect();
                players.sort_by(|a, b| ascending(life_of(a), life_of(b)));
                Some(Attack {
                    id: &entry[0],
                    card: table.card(&entry[0])?,
                    target: players.first().copied().or(targets.first())?,
                })
            })
            .collect();
        let blockers_of = |t: &Value| -> Vec<Card> {
            let seat = t.get("player").map(|p| format!("PLAYER_{p}"));
            let ready = |c: &&Card| c.is("CREATURE") && !c.tapped();
            table
                .theirs
                .iter()
                .filter(ready)
                .filter(|c| seat.as_ref().is_none_or(|s| c.controller() == s))
                .copied()
                .collect()
        };
        let can_block = |b: Card, a: Card| !a.has("FLYING") || b.has("FLYING") || b.has("REACH");
        // How hard the other side hits back decides how many stay home.
        let creatures = table.theirs.iter().filter(|c| c.is("CREATURE"));
        let counter = sum(creatures.map(|c| c.power()));
        let foe_life = table.foes().map(life).fold(99.0, f64::min);
        let evasive = sum(options
            .iter()
            .filter(|o| {
                !blockers_of(o.target)
                    .into_iter()
                    .any(|b| can_block(b, o.card))
            })
            .map(|o| o.card.power()));
        let mut powers: Vec<_> = options.iter().map(|o| o.card.power()).collect();
        let swing = sum(powers.iter().copied());
        powers.sort_by(|a, b| ascending(*a, *b));
        let blockers = options.first().map_or(0, |o| blockers_of(o.target).len());
        let unblocked = powers.len().saturating_sub(blockers);
        let all_in = evasive >= foe_life
            || (unblocked > 0 && sum(powers.into_iter().take(unblocked)) >= foe_life);
        let ready = |c: &&Card| c.is("CREATURE") && !c.tapped();
        let mut home = table.mine.iter().filter(ready).count() as f64;
        let apprentice = self.level == Difficulty::Apprentice;
        let mut attacks = Vec::new();
        options.sort_by(|a, b| descending(a.card.power(), b.card.power()));
        for o in options {
            let a = o.card;
            if a.power() <= 0.0 {
                continue;
            }
            let mut foes = blockers_of(o.target);
            foes.retain(|b| can_block(*b, a));
            let strike = a.has("FIRST_STRIKE") || a.has("DOUBLE_STRIKE");
            let loses = foes.iter().any(|b| {
                !a.has("INDESTRUCTIBLE")
                    && (b.power() >= a.toughness() || b.has("DEATHTOUCH"))
                    && !(strike && a.power() >= b.toughness())
            });
            let trades = foes.iter().any(|b| {
                (a.power() >= b.toughness() || a.has("DEATHTOUCH")) && b.worth() >= a.worth() * 0.9
            });
            let safe = !loses || (trades && !apprentice);
            let needed =
                !a.has("VIGILANCE") && counter >= table.life && home <= (counter / 4.0).ceil();
            let go = all_in
                || (safe && !needed)
                || self.slips(0.35)
                || (swing >= foe_life * 1.6 && !needed);
            if go {
                attacks.push(json!([o.id, o.target]));
                if !a.has("VIGILANCE") {
                    home -= 1.0;
                }
            }
        }
        json!({ "submitAttackers": { "attacks": attacks } })
    }

    fn block(&mut self, p: &Value, table: &Table) -> Value {
        struct Attacker<'a> {
            id: &'a Value,
            card: Card<'a>,
            by: Vec<&'a Value>,
        }
        let blockers = list(&p["blockers"]);
        let mut attackers: Vec<Attacker> = Vec::new();
        for id in blockers.iter().flat_map(|b| list(&b[1])) {
            if let Some(card) = table.card(id)
                && attackers.iter().all(|a| a.id != id)
            {
                attackers.push(Attacker {
                    id,
                    card,
                    by: Vec::new(),
                });
            }
        }
        let mut free: Vec<_> = blockers.iter().map(|b| (&b[0], list(&b[1]))).collect();
        let wins = |b: Card, a: Card| b.power() >= a.toughness() || b.has("DEATHTOUCH");
        let dies = |b: Card, a: Card| {
            !b.has("INDESTRUCTIBLE")
                && (a.power() >= b.toughness() || a.has("DEATHTOUCH"))
                && !(b.has("FIRST_STRIKE") && wins(b, a))
        };
        let mut order: Vec<_> = (0..attackers.len()).collect();
        order.sort_by(|x, y| descending(attackers[*x].card.worth(), attackers[*y].card.worth()));
        for &i in &order {
            let Attacker { id, card: a, .. } = attackers[i];
            if a.has("MENACE") || self.slips(0.3) {
                continue;
            }
            let mut choices: Vec<_> = free
                .iter()
                .filter(|(_, ids)| ids.contains(id))
                .filter_map(|(blocker, _)| {
                    let b = table.card(blocker)?;
                    let kill = wins(b, a) && !a.has("INDESTRUCTIBLE");
                    let lost = dies(b, a);
                    let value = (if kill { a.worth() } else { 0.0 })
                        - (if lost { b.worth() } else { 0.0 })
                        + (if lost { 0.0 } else { 1.0 + a.power() * 0.4 });
                    Some((value, *blocker))
                })
                .collect();
            choices.sort_by(|x, y| descending(x.0, y.0));
            if let Some(&(value, blocker)) = choices.first()
                && value > 0.4
            {
                attackers[i].by.push(blocker);
                free.retain(|(id, _)| *id != blocker);
            }
        }
        // Chump only to survive.
        order.sort_by(|x, y| descending(attackers[*x].card.power(), attackers[*y].card.power()));
        for i in order {
            let blocked = |c: &Card| {
                let mut with = attackers.iter().filter(|a| !a.by.is_empty());
                with.any(|a| a.card.id() == c.id())
            };
            let coming = table
                .cards
                .values()
                .filter(|c| c.attacking() == Some(&table.me));
            if sum(coming.filter(|c| !blocked(c)).map(|c| c.power())) < table.life {
                break;
            }
            let a = &attackers[i];
            if !a.by.is_empty() || a.card.has("MENACE") {
                continue;
            }
            let mut cheap: Vec<_> = free
                .iter()
                .filter(|(_, ids)| ids.contains(a.id))
                .filter_map(|(blocker, _)| Some((table.card(blocker)?.worth(), *blocker)))
                .collect();
            cheap.sort_by(|x, y| ascending(x.0, y.0));
            if let Some(&(_, blocker)) = cheap.first() {
                attackers[i].by.push(blocker);
                free.retain(|(id, _)| *id != blocker);
            }
        }
        let blocks: Vec<_> = attackers
            .iter()
            .flat_map(|a| a.by.iter().map(|b| json!([b, [a.id]])))
            .collect();
        json!({ "submitBlockers": { "blocks": blocks } })
    }
}

fn mulligan(p: &Value, table: &Table) -> Value {
    let hand = list(&p["hand"]);
    let is_land = |id: &Value| table.card(id).is_some_and(|c| c.is("LAND"));
    let lands = hand.iter().filter(|id| is_land(id)).count();
    if count(&p["mulligansTaken"]) < 2 && !(2..=5).contains(&lands) && !hand.is_empty() {
        return json!("takeMulligan");
    }
    let mut ranked: Vec<_> = hand
        .iter()
        .map(|id| {
            let score = match table.card(id) {
                Some(c) if c.is("LAND") => {
                    if lands > 4 {
                        9.0
                    } else {
                        -1.0
                    }
                }
                card => card.map_or(0.0, Card::mana_value),
            };
            (score, id)
        })
        .collect();
    ranked.sort_by(|a, b| descending(a.0, b.0));
    let bottom: Vec<_> = ranked
        .into_iter()
        .take(count(&p["toBottom"]))
        .map(|(_, id)| id)
        .collect();
    json!({ "keepHand": { "bottom": bottom } })
}

fn select(q: &Value, table: &Table) -> Value {
    let candidates = list(&q["payload"]["candidates"]);
    let owned = candidates
        .iter()
        .all(|id| table.card(id).is_some_and(|c| c.controller() == table.me));
    let lands = table.mine.iter().filter(|c| c.is("LAND")).count();
    let keep = |id: &Value| match table.card(id) {
        None => 0.0,
        Some(c) if c.is("LAND") => {
            if lands >= 6 {
                0.0
            } else {
                5.0
            }
        }
        Some(c) => c.mana_value() + 1.0,
    };
    let mut ranked: Vec<_> = candidates.iter().collect();
    ranked.sort_by(|a, b| ascending(keep(a), keep(b)));
    // Giving something up starts with the worst, choosing from elsewhere with the best.
    let min = count(&q["min"]);
    if owned || min == ranked.len() {
        ranked.truncate(min);
    } else {
        ranked.reverse();
        ranked.truncate(count(&q["max"]));
    }
    json!({ "submitObjectSelection": { "objects": ranked } })
}

/// True when a spell has no targets and so touches the whole table.
fn is_global(engine: &mut Engine, card: Card) -> bool {
    engine
        .call(
            "getCardDefinition",
            json!([card.definition().unwrap_or_default()]),
        )
        .is_ok_and(|definition| !definition.to_string().contains("\"targets\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(definition: &Value) -> Intent {
        let mut out = Intent::default();
        out.read(definition, 0);
        out
    }

    #[test]
    fn an_x_counts_once_it_is_known() {
        let twice = json!({ "MATH": { "op": "MUL", "lhs": { "LITERAL": 2 }, "rhs": "X" } });
        let minus = json!({ "MATH": { "op": "MUL", "lhs": "X", "rhs": { "LITERAL": -1 } } });
        let it = intent(&json!([
            { "op": "DEAL_DAMAGE", "amount": twice },
            { "op": "MODIFY_PT", "power": "X", "toughness": minus },
        ]));
        assert_eq!((it.damage, it.power, it.toughness), (0.0, 0.0, 0.0));
        let it = it.with_x(3.0);
        assert_eq!((it.damage, it.power, it.toughness), (6.0, 3.0, -3.0));
    }

    #[test]
    fn plain_and_wrapped_numbers_are_read() {
        let it = intent(&json!([
            { "op": "MODIFY_PT", "power": 3, "toughness": { "LITERAL": -2 } },
            { "op": "DEAL_DAMAGE", "amount": { "LITERAL": 4 } },
        ]));
        assert_eq!((it.damage, it.power, it.toughness), (4.0, 3.0, -2.0));
    }

    #[test]
    fn x_takes_the_mana_that_the_rest_of_the_cost_leaves() {
        assert_eq!(affordable("{X}{U}{R}", 4.0, MOST_X), 2.0);
        assert_eq!(affordable("{X}{X}{2}{G}", 8.0, MOST_X), 2.0);
        assert_eq!(affordable("{X}{U}{R}", 1.0, MOST_X), 0.0);
        assert_eq!(affordable("{X}{R}", 9.0, 5.0), 5.0);
        let cost = json!({ "generic": 3, "blue": 1, "red": 1 });
        assert_eq!(mana_for("{X}{1}{U}{R}", 2), cost);
    }
}
