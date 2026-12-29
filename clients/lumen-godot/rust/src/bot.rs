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

/// What the definition of a card says it does.
#[derive(Default)]
struct Intent {
    ops: BTreeSet<String>,
    damage: f64,
    toughness: f64,
    power: f64,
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
                let literal = |key: &str| number(&v[key]["LITERAL"]);
                if let Some(op) = v["op"].as_str() {
                    self.ops.insert(op.to_owned());
                    if op == "DEAL_DAMAGE" {
                        self.damage = self.damage.max(literal("amount"));
                    } else if op == "MODIFY_PT" {
                        self.power += literal("power");
                        self.toughness += literal("toughness");
                    }
                }
                map.values().for_each(|x| self.read(x, depth + 1));
            }
            _ => {}
        }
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

    /// Proposals in order of preference. The engine validates each one.
    pub fn answers(
        &mut self,
        engine: &mut Engine,
        session: u64,
        q: &Value,
    ) -> Result<Vec<Value>, String> {
        let view = engine.call("getPlayerView", json!([session, self.seat]))?;
        let mut out = self.think(engine, q, &Table::new(&view, self.seat));
        out.push(q["defaultOnTimeout"].clone());
        out.retain(|a| !a.is_null());
        Ok(out)
    }

    fn think(&mut self, engine: &mut Engine, q: &Value, table: &Table) -> Vec<Value> {
        let p = &q["payload"];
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
                    vec![pay(false, &p["manaAbilities"]), cancel]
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
                let it = self.intent(engine, Some(card));
                if self.slips(0.18) {
                    continue;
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
                (score, format!("cast{}", cast["object"]))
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
                (12.0, format!("act{}{ability}", activate["object"]))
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
        let it = self.intent(engine, table.card(&q["reason"]["source"]));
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
