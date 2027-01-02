// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Build the synthetic showcase collection of the Lumen client from `clients/lumen/cards`.
//! REQ-NFR-004, REQ-TEST-001. No imported or externally downloaded data are used.
use fineprint_bot::DemoBot;
use fineprint_core::{
    api::artifact::CardUpdate,
    api::{CardDatabaseArtifact, GameOverReason, IRulesEngine, MatchConfig, RulesEngine},
    choice::ChoiceResponse,
    format::{DeckSubmission, RULES_BASELINE, preset},
};
use fineprint_dsl::{
    canonical::to_canonical_vec,
    card::{AbilityAST, CardDefinitionDSL, LayoutBehavior, Origin, SupportStatus},
    mana::ManaCostDSL,
};
use fineprint_ingest::{artifact, status::Build, tests::run_smoke};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, path::PathBuf};

const USAGE: &str = "cargo xtask lumen-db [--games <count per pairing> [<format>]]";
/// Fits every rules format of the pack: 24 of 60 and 39 of 100 cards are basic lands.
const SPELLS_OF_60: usize = 36;
const SPELLS_OF_100: usize = 61;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    name: String,
    description: String,
    #[serde(default)]
    flavor: String,
    rarity: String,
    art: String,
    signature: Option<String>,
    sweep: Option<String>,
    set: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Deck {
    id: String,
    name: String,
    description: String,
    colors: Vec<String>,
    hero: String,
    /// The playset that makes room for one spell of a special format.
    swap: String,
    luminary: String,
    signature_spell: String,
    deck: DeckSubmission,
}

/// A plain body for the singleton formats, at most one keyword.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recruit {
    id: String,
    name: String,
    color: String,
    cost: String,
    power: i64,
    toughness: i64,
    keyword: Option<String>,
    art: String,
    set: String,
}

struct Pack {
    db: Vec<u8>,
    json: Vec<u8>,
    /// For the tests of both clients: the database with an older definition of one card, and the card
    /// update that brings it up to date.
    earlier: Vec<u8>,
    update: Vec<u8>,
}

fn text(e: impl ToString) -> String {
    e.to_string()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../clients/lumen/cards")
}

fn read<T: serde::de::DeserializeOwned>(dir: &Path, file: &str) -> Result<T, String> {
    let path = dir.join(file);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{file}: {e}"))
}

#[derive(Default)]
struct Collection {
    build: Build,
    cards: BTreeMap<String, Value>,
    /// The hand-written cards, without recruits and format auxiliaries.
    showcase: Vec<String>,
    recruits: Vec<Recruit>,
}

impl Collection {
    /// Seal, smoke-test and describe one definition.
    fn add(&mut self, mut def: CardDefinitionDSL, label: &Label) -> Result<(), String> {
        def.source.rules_baseline = RULES_BASELINE.into();
        def.source.origin = Origin::Parser;
        def.source.verified_by = None;
        def.support_status = SupportStatus::AutoParsed;
        let def = def.seal().map_err(text)?;
        let id = def.card_def_id.clone();
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        self.cards.insert(id.clone(), describe(&def, label)?);
        if self.build.definitions.insert(id.clone(), def).is_some() {
            return Err(format!("duplicate card {id}"));
        }
        Ok(())
    }
}

/// The presentation entry of a card. The numbers and types come from the definition.
fn describe(def: &CardDefinitionDSL, label: &Label) -> Result<Value, String> {
    let face = def.faces.first().ok_or("missing face")?;
    let data = serde_json::to_value(face).map_err(text)?;
    let token = def.layout == LayoutBehavior::Token;
    let mut line = Vec::new();
    if token {
        line.push("Token");
    }
    line.extend(face.supertypes.iter().map(String::as_str));
    line.extend(face.card_types.iter().map(String::as_str));
    let mut line = line.join(" ");
    if !face.subtypes.is_empty() {
        line = format!("{line} — {}", face.subtypes.join(" "));
    }
    let keywords: Vec<_> = face
        .abilities
        .iter()
        .filter_map(|a| match a {
            AbilityAST::Keyword(k) => Some(&k.keyword),
            _ => None,
        })
        .collect();
    let cost = data["manaCost"].as_str().unwrap_or_default();
    let indicator = data["colorIndicator"].as_u64().unwrap_or_default();
    let colors: Vec<_> = ["W", "U", "B", "R", "G"]
        .into_iter()
        .enumerate()
        .filter(|(bit, c)| cost.contains(c) || indicator >> bit & 1 == 1)
        .map(|(_, c)| c)
        .collect();
    let land = [
        ("Plains", "W"),
        ("Island", "U"),
        ("Swamp", "B"),
        ("Mountain", "R"),
        ("Forest", "G"),
    ]
    .into_iter()
    .find(|(subtype, _)| face.subtypes.iter().any(|s| s == subtype))
    .map(|(_, color)| color);
    Ok(json!({
        "name":label.name, "description":label.description, "flavor":label.flavor, "cost":cost,
        "types":face.card_types, "typeLine":line, "power":data["power"]["LITERAL"],
        "toughness":data["toughness"]["LITERAL"], "loyalty":face.loyalty, "keywords":keywords,
        "colors":colors, "rarity":label.rarity, "art":label.art, "signature":label.signature,
        "sweep":label.sweep, "token":token, "land":land, "set":label.set
    }))
}

fn recruit(template: &CardDefinitionDSL, r: &Recruit) -> Result<CardDefinitionDSL, String> {
    let mut def = template.clone();
    def.card_def_id = format!("lumen.{}", r.id);
    let face = &mut def.faces[0];
    face.name = def.card_def_id.clone();
    let cost = ManaCostDSL::parse(&r.cost).map_err(text)?;
    def.color_identity =
        serde_json::from_value(json!(color_bits(std::slice::from_ref(&r.color)))).map_err(text)?;
    face.mana_cost = Some(cost);
    face.power = Some(serde_json::from_value(json!({"LITERAL":r.power})).map_err(text)?);
    face.toughness = Some(serde_json::from_value(json!({"LITERAL":r.toughness})).map_err(text)?);
    if let Some(keyword) = &r.keyword {
        face.abilities = vec![
            serde_json::from_value(json!({"kind":"KEYWORD","keyword":keyword,"abilityId":"a0"}))
                .map_err(text)?,
        ];
    }
    Ok(def)
}

fn color_bits(colors: &[String]) -> u64 {
    ["W", "U", "B", "R", "G"]
        .into_iter()
        .enumerate()
        .filter(|(_, c)| colors.iter().any(|x| x == c))
        .map(|(bit, _)| 1 << bit)
        .sum()
}

fn load_cards(dir: &Path) -> Result<Collection, String> {
    let mut all = Collection::default();
    let labels: BTreeMap<String, Label> = read(dir, "labels.json")?;
    for (id, label) in &labels {
        let slug = id
            .strip_prefix("lumen.")
            .ok_or_else(|| format!("unexpected id {id}"))?;
        let path = dir.join(format!("{slug}.json"));
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let def = CardDefinitionDSL::from_json(&bytes).map_err(|e| format!("{id}: {e}"))?;
        if def.card_def_id != *id || def.faces.iter().any(|f| f.name != *id) {
            return Err(format!("{id}: file holds {}", def.card_def_id));
        }
        all.add(def, label)?;
    }
    all.showcase = labels.into_keys().collect();
    let recruits: Vec<Recruit> = read(dir, "recruits.json")?;
    let mut template = all
        .build
        .definitions
        .get("lumen.bramblehide_cub")
        .ok_or("missing recruit template")?
        .clone();
    template.faces[0].subtypes.clear();
    for r in &recruits {
        let description = r.keyword.as_deref().map_or_else(String::new, |k| {
            let lower = k.replace('_', " ").to_lowercase();
            format!("{}{}.", lower[..1].to_uppercase(), &lower[1..])
        });
        let label = Label {
            name: r.name.clone(),
            description,
            flavor: String::new(),
            rarity: "common".into(),
            art: r.art.clone(),
            signature: None,
            sweep: None,
            set: r.set.clone(),
        };
        all.add(recruit(&template, r)?, &label)?;
    }
    all.recruits = recruits;
    Ok(all)
}

/// Take over the special cards of the demo pack (venues, planes, schemes...) under new names.
fn borrow_auxiliary(dir: &Path, all: &mut Collection) -> Result<Value, String> {
    let (demo, pack) = crate::demo_db::golden_pack()?;
    let labels: BTreeMap<String, Label> = read(dir, "auxiliary.json")?;
    // Every showcase deck can pay for these.
    let generic = BTreeMap::from([("lumen.midway_25", "{3}"), ("lumen.survey_horizon", "{1}")]);
    for (id, label) in &labels {
        let origin = id.replacen("lumen.", "test.", 1);
        let mut def = demo
            .definitions
            .get(&origin)
            .ok_or_else(|| format!("missing demo card {origin}"))?
            .clone();
        def.card_def_id.clone_from(id);
        def.faces[0].name.clone_from(id);
        if let Some(cost) = generic.get(id.as_str()) {
            def.faces[0].mana_cost = Some(ManaCostDSL::parse(cost).map_err(text)?);
            def.color_identity = fineprint_dsl::card::ColorBitmask::NONE;
        }
        all.add(def, label)?;
    }
    // The command zones and sideboards of the demo pack name the same cards.
    let renamed = serde_json::to_string(&pack["byFormat"])
        .map_err(text)?
        .replace("\"test.", "\"lumen.");
    serde_json::from_str(&renamed).map_err(text)
}

fn entry(deck: &Deck) -> Value {
    json!({"id":deck.id, "name":deck.name, "description":deck.description, "colors":deck.colors,
        "hero":deck.hero, "deck":deck.deck})
}

/// One of each card the leader's colors allow, then recruits of both colors, then basic lands.
fn singleton(
    all: &Collection,
    deck: &Deck,
    command: &[String],
    (size, spells): (usize, usize),
) -> Result<Value, String> {
    let allowed = color_bits(&deck.colors);
    let mut pool: Vec<String> = command.to_vec();
    for id in &all.showcase {
        let def = &all.build.definitions[id];
        let identity = serde_json::to_value(def.color_identity)
            .map_err(text)?
            .as_u64()
            .ok_or("invalid color identity")?;
        let kinds = &def.faces[0].card_types;
        if def.layout == LayoutBehavior::Normal
            && identity & !allowed == 0
            && !kinds.iter().any(|k| k == "Land" || k == "Luminary")
            && !pool.contains(id)
        {
            pool.push(id.clone());
        }
    }
    let of = |color: &str| {
        let recruits = all.recruits.iter().filter(|r| r.color == color);
        recruits
            .map(|r| format!("lumen.{}", r.id))
            .collect::<Vec<_>>()
    };
    let [first, second] = deck.colors.as_slice() else {
        return Err(format!("{} needs two colors", deck.id));
    };
    for (a, b) in of(first).into_iter().zip(of(second)) {
        pool.extend([a, b]);
    }
    if pool.len() < spells {
        return Err(format!("{} has only {} singletons", deck.id, pool.len()));
    }
    pool.truncate(spells);
    let lands = size - spells;
    let mut main: Vec<Value> = deck
        .deck
        .main
        .iter()
        .take(2)
        .zip([lands.div_ceil(2), lands / 2])
        .map(|(land, count)| json!({"cardDefId":land.card_def_id,"count":count}))
        .collect();
    main.extend(pool.iter().map(|id| json!({"cardDefId":id,"count":1})));
    let mut out = entry(deck);
    let led: Vec<_> = command
        .iter()
        .filter_map(|id| all.cards[id]["name"].as_str())
        .collect();
    out["description"] = json!(format!(
        "{size} cards, no two alike, led by {}.",
        led.join(" with ")
    ));
    out["deck"] = json!({"main":main, "sideboard":[], "commandZone":command});
    Ok(out)
}

fn formats(all: &Collection, decks: &[Deck], demo: &Value) -> Result<Value, String> {
    let table: Vec<Value> = decks.iter().map(entry).collect();
    let mut out = json!({"multiplayer":table, "paired-teams":table, "ante":table});
    let singletons = |size, spells, commands: &dyn Fn(&Deck) -> Vec<String>| {
        decks
            .iter()
            .map(|d| singleton(all, d, &commands(d), (size, spells)))
            .collect::<Result<Vec<_>, _>>()
    };
    let hero = |d: &Deck| vec![format!("lumen.{}", d.hero)];
    out["leader"] = json!(singletons(100, SPELLS_OF_100, &hero)?);
    out["short-leader"] = json!(singletons(60, SPELLS_OF_60, &hero)?);
    let pair = |d: &Deck| vec![d.luminary.clone(), d.signature_spell.clone()];
    out["spell-leader"] = json!(singletons(60, SPELLS_OF_60, &pair)?);
    // Command zones and sideboards that belong to the format, on top of the showcase decks.
    for (mode, part) in [
        ("carnival", "commandZone"),
        ("world-tour", "commandZone"),
        ("raid-boss", "commandZone"),
        ("persona", "sideboard"),
        ("intrigue", "sideboard"),
    ] {
        let mut seats = table.clone();
        for (seat, donor) in seats.iter_mut().enumerate() {
            let extra = &demo[mode][seat]["deck"][part];
            if !extra.is_null() {
                donor["deck"][part] = extra.clone();
            }
        }
        out[mode] = json!(seats);
    }
    for (mode, spell) in [
        ("carnival", "lumen.midway_25"),
        ("subgame", "lumen.inner_journey"),
        ("digital", "lumen.survey_horizon"),
    ] {
        let mut seats = out.get(mode).cloned().unwrap_or_else(|| json!(table));
        for (seat, deck) in seats
            .as_array_mut()
            .ok_or("invalid pack")?
            .iter_mut()
            .zip(decks)
        {
            let main = seat["deck"]["main"]
                .as_array_mut()
                .ok_or("invalid roster")?;
            for item in main.iter_mut() {
                if item["cardDefId"] == json!(deck.swap) {
                    item["cardDefId"] = json!(spell);
                }
            }
            // A second pair of subgames would only make the evening longer.
            if mode == "subgame" {
                for item in main.iter_mut().filter(|e| e["cardDefId"] == json!(spell)) {
                    item["count"] = json!(2);
                }
                main.push(json!({"cardDefId":deck.swap, "count":2}));
            }
        }
        out[mode] = seats;
    }
    Ok(out)
}

fn earlier(build: &Build, db: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut old = build.clone();
    let card = old.definitions.values_mut().next().ok_or("no cards")?;
    card.faces[0].name.push_str(" of Old");
    *card = card.clone().seal().map_err(text)?;
    let old = artifact::encode(&old, &BTreeMap::new())?;
    let update = CardUpdate::between(db, &[&old])?.ok_or("nothing to update")?;
    Ok((old, update))
}

fn build(dir: &Path) -> Result<Pack, String> {
    let decks: Vec<Deck> = read(dir, "decks.json")?;
    let mut all = load_cards(dir)?;
    let demo = borrow_auxiliary(dir, &mut all)?;
    let by_format = formats(&all, &decks, &demo)?;
    for deck in &decks {
        for id in [&deck.swap, &deck.luminary, &deck.signature_spell] {
            if !all.cards.contains_key(id) {
                return Err(format!("{}: unknown card {id}", deck.id));
            }
        }
    }
    let db = artifact::encode(&all.build, &BTreeMap::new())?;
    let decks: Vec<_> = decks.iter().map(entry).collect();
    let json = to_canonical_vec(
        &json!({"formatId":"core-duel","decks":decks,"byFormat":by_format,"cards":all.cards}),
    )
    .map_err(text)?;
    let (earlier, update) = earlier(&all.build, &db)?;
    let pack = Pack {
        db,
        json,
        earlier,
        update,
    };
    pack.check()?;
    Ok(pack)
}

fn load(db: &[u8]) -> Result<RulesEngine, String> {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::from_bytes(db)?);
    if !report.rejected.is_empty() || report.coverage.unsupported != 0 {
        return Err(format!("lumen registration failed: {report:?}"));
    }
    Ok(engine)
}

fn config(mode: &str, seats: &[&Value]) -> Result<MatchConfig, String> {
    let mut format = preset(mode).ok_or_else(|| format!("unknown format {mode}"))?;
    // External ban lists do not apply to the synthetic library.
    format.banlist_ref = None;
    Ok(MatchConfig {
        format,
        decks: seats
            .iter()
            .map(|v| serde_json::from_value(v["deck"].clone()).map_err(text))
            .collect::<Result<_, _>>()?,
        starting_player: None,
    })
}

impl Pack {
    fn data(&self) -> Result<Value, String> {
        serde_json::from_slice(&self.json).map_err(text)
    }

    /// Every list of every format is legal and starts a match.
    fn check(&self) -> Result<(), String> {
        let mut engine = load(&self.db)?;
        for (mode, seats) in self.tables()? {
            let config = config(&mode, &seats.iter().collect::<Vec<_>>())?;
            engine
                .create_match(config, 42)
                .map_err(|e| format!("{mode}: {e:?}"))?;
        }
        Ok(())
    }

    /// Seats to try: each pair for duels, each full table for the others.
    fn tables(&self) -> Result<Vec<(String, Vec<Value>)>, String> {
        let data = self.data()?;
        let mut out = Vec::new();
        let mut modes = vec![("core-duel".to_owned(), data["decks"].clone())];
        for (mode, seats) in data["byFormat"].as_object().ok_or("missing formats")? {
            modes.push((mode.clone(), seats.clone()));
        }
        for (mode, seats) in modes {
            let seats = seats.as_array().ok_or("missing seats")?.clone();
            if preset(&mode).is_some_and(|f| f.players.max == 2) {
                for a in 0..seats.len() {
                    for b in a + 1..seats.len() {
                        out.push((mode.clone(), vec![seats[a].clone(), seats[b].clone()]));
                    }
                }
            } else {
                out.push((mode, seats));
            }
        }
        Ok(out)
    }

    fn write(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir)
            .and_then(|()| fs::write(dir.join("lumen.fpdb"), &self.db))
            .and_then(|()| fs::write(dir.join("lumen.json"), &self.json))
            .and_then(|()| fs::write(dir.join("earlier.fpdb"), &self.earlier))
            .and_then(|()| fs::write(dir.join("lumen.fpup"), &self.update))
            .map_err(|e| format!("{}: {e}", dir.display()))
    }
}

/// Play one whole match and return the number of spells cast.
fn play(db: &[u8], config: MatchConfig, seed: u64) -> Result<u64, String> {
    let mut engine = load(db)?;
    let session = engine
        .create_match(config, seed)
        .map_err(|e| format!("{e:?}"))?;
    let mut bot = DemoBot::new(!seed);
    let mut casts = 0;
    let end = engine
        .simulate_match(session, 65536, |request| {
            let response = bot.answer(request);
            casts += u64::from(matches!(
                response,
                Some(ChoiceResponse::InitiateCast { .. })
            ));
            response
        })
        .map_err(|e| format!("seed {seed}: {e:?}"))?;
    match end.reason {
        GameOverReason::StateBasedAction | GameOverReason::Draw => Ok(casts),
        _ => Err(format!("seed {seed}: unexpected result {end:?}")),
    }
}

fn execute(args: &[String]) -> Result<(), String> {
    let count = |n: &String| n.parse::<u64>().map_err(|_| USAGE);
    let (games, only) = match args {
        [] => (0, None),
        [key, n] if key == "--games" => (count(n)?, None),
        [key, n, format] if key == "--games" => (count(n)?, Some(format)),
        _ => return Err(USAGE.into()),
    };
    let pack = build(&source())?;
    for (mode, seats) in pack.tables()? {
        if only.is_some_and(|format| *format != mode) {
            continue;
        }
        let seats: Vec<_> = seats.iter().collect();
        for seed in 0..games {
            let casts =
                play(&pack.db, config(&mode, &seats)?, seed).map_err(|e| format!("{mode}: {e}"))?;
            eprintln!("{mode} seed {seed}: complete with {casts} spells");
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/lumen");
    pack.write(&dir)?;
    println!(
        "Wrote the card database and its test files in {}",
        dir.display()
    );
    Ok(())
}

pub(crate) fn run(args: &[String]) -> u8 {
    match execute(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("lumen-db: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fineprint_core::api::{MatchSessionId, PlayerAction};
    use fineprint_core::choice::{ChoicePayload, ChoiceTarget, PendingChoiceRequest};
    use fineprint_core::sandbox::SandboxRequest;
    use std::sync::LazyLock;

    static PACK: LazyLock<Pack> = LazyLock::new(|| build(&source()).unwrap());

    /// Drives a real duel through the interactive API. The sandbox only deals cards and mana.
    struct Table {
        engine: RulesEngine,
        session: MatchSessionId,
        /// The legal targets offered last, as `PLAYER_n` or `OBJ_n`.
        offered: Vec<String>,
    }

    fn label(target: &ChoiceTarget) -> String {
        match target {
            ChoiceTarget::Player(p) => format!("PLAYER_{}", p.get()),
            ChoiceTarget::Object(o) => format!("OBJ_{}", o.get()),
        }
    }

    impl Table {
        /// Player 1 may act in the first main phase of the match.
        fn new() -> Table {
            let data = PACK.data().unwrap();
            let mut config = config("core-duel", &[&data["decks"][0], &data["decks"][1]]).unwrap();
            // Small libraries keep the unoptimized engine quick. The sandbox deals the rest.
            config.format.deck.min_main = 20;
            config.format.starting_hand_size = 2;
            for deck in &mut config.decks {
                deck.main.truncate(1);
                deck.main[0].count = 20;
            }
            let mut engine = load(&PACK.db).unwrap();
            let probe = engine.create_match(config.clone(), 7).unwrap();
            config.starting_player = Some(engine.players(probe).unwrap()[0]);
            let session = engine.create_match(config, 7).unwrap();
            let mut table = Table {
                engine,
                session,
                offered: vec![],
            };
            table.main_phase(1);
            table
        }

        fn view(&self) -> Value {
            serde_json::to_value(self.engine.get_omniscient_state(self.session).unwrap()).unwrap()
        }

        fn request(&self) -> PendingChoiceRequest {
            let pending = self.engine.get_pending_choice(self.session).unwrap();
            pending.expect("the match is running")
        }

        fn respond(&mut self, response: ChoiceResponse) {
            let request = self.request();
            let action = PlayerAction::Respond {
                request_id: request.request_id,
                response,
            };
            self.engine
                .submit_action(self.session, request.chooser, action)
                .unwrap_or_else(|e| panic!("{e:?}: {request:?}"));
        }

        /// Answer everything but priority. Creatures neither attack nor block.
        fn settle(&mut self, target: Option<&str>) {
            loop {
                let request = self.request();
                let response = match &request.payload {
                    ChoicePayload::PriorityAction { .. } => return,
                    ChoicePayload::ChooseTargets { slots, .. } => {
                        self.offered = slots[0].legal.iter().map(label).collect();
                        let wanted = target.unwrap_or_else(|| panic!("needs a target"));
                        let chosen = slots[0].legal.iter().find(|t| label(t) == wanted);
                        ChoiceResponse::SelectTargets {
                            targets: vec![vec![*chosen.expect("legal target")]],
                        }
                    }
                    ChoicePayload::PayManaAndCosts { .. } => ChoiceResponse::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    },
                    ChoicePayload::DeclareAttackers { .. } => {
                        ChoiceResponse::SubmitAttackers { attacks: vec![] }
                    }
                    ChoicePayload::DeclareBlockers { .. } => {
                        ChoiceResponse::SubmitBlockers { blocks: vec![] }
                    }
                    _ => request.default_on_timeout.clone(),
                };
                self.respond(response);
            }
        }

        fn main_phase(&mut self, turn: u64) {
            loop {
                self.settle(None);
                let info = &self.view()["turnInfo"];
                if info["turnNumber"] == json!(turn)
                    && info["phase"] == "PRECOMBAT_MAIN"
                    && info["priorityPlayerId"] == info["activePlayerId"]
                {
                    return;
                }
                self.respond(ChoiceResponse::PassPriority);
            }
        }

        /// Pass until the stack is empty and the active player has priority.
        fn resolve(&mut self, target: Option<&str>) {
            loop {
                self.settle(target);
                let view = self.view();
                let info = &view["turnInfo"];
                if view["zones"]["stack"].as_array().unwrap().is_empty()
                    && info["priorityPlayerId"] == info["activePlayerId"]
                {
                    return;
                }
                self.respond(ChoiceResponse::PassPriority);
            }
        }

        fn sandbox(&mut self, command: Value) {
            let request = json!({"command":command, "runSbaAndTriggersAfter":true});
            let request: SandboxRequest = serde_json::from_value(request).unwrap();
            self.engine
                .execute_sandbox_command(self.session, &request)
                .unwrap_or_else(|e| panic!("{e:?}: {request:?}"));
        }

        fn ids(&self, zone: &str, card: &str) -> Vec<String> {
            fn walk(v: &Value, card: &str, out: &mut Vec<String>) {
                if v["cardDefId"] == json!(format!("lumen.{card}")) {
                    out.push(v["objectId"].as_str().unwrap().into());
                    return;
                }
                match v {
                    Value::Array(items) => items.iter().for_each(|v| walk(v, card, out)),
                    Value::Object(map) => map.values().for_each(|v| walk(v, card, out)),
                    _ => {}
                }
            }
            let mut out = vec![];
            walk(&self.view()["zones"][zone], card, &mut out);
            out
        }

        /// Deal a new card and return its object id.
        fn deal(&mut self, card: &str, zone: Value, name: &str, player: u64) -> String {
            let before = self.ids(name, card);
            self.sandbox(
                json!({"SpawnCard":{"cardDefId":format!("lumen.{card}"), "zone":zone,
                "position":"Top", "owner":player, "controller":player, "faceDown":false}}),
            );
            let mut after = self.ids(name, card);
            after.retain(|id| !before.contains(id));
            after.pop().expect("dealt card")
        }

        fn field(&mut self, card: &str, player: u64) -> String {
            self.deal(card, json!("Battlefield"), "battlefield", player)
        }

        /// Cast a new card of the player with priority and pay for it.
        fn cast(&mut self, card: &str, player: u64, target: Option<&str>) {
            let id = self.deal(card, json!({"Hand":player}), "hands", player);
            let pool: Vec<_> = ["White", "Blue", "Black", "Red", "Green", "Colorless"]
                .iter()
                .flat_map(|kind| {
                    vec![
                        json!({"manaType":kind, "source":1, "sourceIsSnow":false,
                            "restrictions":[], "riders":[]});
                        7
                    ]
                })
                .collect();
            self.sandbox(
                json!({"MutatePlayer":{"player":player, "mutations":[{"SetManaPool":pool}]}}),
            );
            let request = self.request();
            let ChoicePayload::PriorityAction { actions, .. } = &request.payload else {
                panic!("no priority: {request:?}");
            };
            let cast = actions.iter().find(|a| {
                matches!(a, ChoiceResponse::InitiateCast { object, .. }
                    if format!("OBJ_{}", object.get()) == id)
            });
            let cast = cast.unwrap_or_else(|| panic!("cannot cast {card}: {actions:?}"));
            self.respond(cast.clone());
            self.settle(target);
        }

        fn play(&mut self, card: &str, target: Option<&str>) {
            self.cast(card, 1, target);
            self.resolve(target);
        }

        fn stats(&self, id: &str) -> Option<(i64, i64)> {
            let view = self.view();
            let field = view["zones"]["battlefield"].as_array().unwrap().clone();
            let object = field.iter().find(|o| o["objectId"] == id)?;
            let traits = &object["evaluatedCharacteristics"];
            Some((traits["power"].as_i64()?, traits["toughness"].as_i64()?))
        }

        fn life(&self) -> (i64, i64) {
            let life = |i: usize| self.view()["players"][i]["life"].as_i64().unwrap();
            (life(0), life(1))
        }

        fn hand(&self) -> usize {
            let view = self.view();
            view["zones"]["hands"]["PLAYER_1"].as_array().unwrap().len()
        }

        /// Attack player 2 with one creature. `block` names the only blocker.
        fn attack(&mut self, attacker: &str, block: Option<&str>) {
            loop {
                let request = self.request();
                let is = |o, id: &str| label(&ChoiceTarget::Object(o)) == id;
                match &request.payload {
                    ChoicePayload::DeclareAttackers { attackers, .. } => {
                        let (id, targets) =
                            attackers.iter().find(|(id, _)| is(*id, attacker)).unwrap();
                        let attacks = vec![(*id, targets[0])];
                        self.respond(ChoiceResponse::SubmitAttackers { attacks });
                    }
                    ChoicePayload::DeclareBlockers { blockers } => {
                        let blocks = block.map_or_else(Vec::new, |b| {
                            let (id, legal, _) =
                                blockers.iter().find(|(id, ..)| is(*id, b)).unwrap();
                            vec![(*id, legal.clone())]
                        });
                        self.respond(ChoiceResponse::SubmitBlockers { blocks });
                    }
                    // Three on the blocker, the rest tramples over.
                    ChoicePayload::DivideValue { total, recipients } => {
                        let share = |t: &_| match t {
                            ChoiceTarget::Object(_) => 3,
                            ChoiceTarget::Player(_) => total - 3,
                        };
                        let assignments = recipients.iter().map(|(t, _)| (*t, share(t)));
                        let assignments = assignments.collect();
                        self.respond(ChoiceResponse::SubmitDivision { assignments });
                    }
                    ChoicePayload::PriorityAction { .. } => {
                        if self.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN" {
                            return;
                        }
                        self.respond(ChoiceResponse::PassPriority);
                    }
                    _ => self.respond(request.default_on_timeout.clone()),
                }
            }
        }

        /// Activate one ability and let it resolve.
        fn activate(&mut self, id: &str, ability: &str, target: Option<&str>) {
            let request = self.request();
            let ChoicePayload::PriorityAction { actions, .. } = &request.payload else {
                panic!("no priority: {request:?}");
            };
            let action = actions.iter().find(|a| {
                matches!(a, ChoiceResponse::Activate { object, ability_id }
                    if format!("OBJ_{}", object.get()) == id && ability_id == ability)
            });
            let action = action.unwrap_or_else(|| panic!("no {ability}: {actions:?}"));
            self.respond(action.clone());
            self.resolve(target);
        }
    }

    /// REQ-NFR-004, REQ-TEST-001. Two builds are equal and the pack fits the client contract.
    #[test]
    fn reproducible_and_complete() {
        let again = build(&source()).unwrap();
        assert_eq!(PACK.db, again.db);
        assert_eq!(PACK.json, again.json);
        let data = PACK.data().unwrap();
        assert_eq!(data["decks"].as_array().unwrap().len(), 4);
        for deck in data["decks"].as_array().unwrap() {
            let main = deck["deck"]["main"].as_array().unwrap();
            let total: u64 = main.iter().map(|e| e["count"].as_u64().unwrap()).sum();
            assert_eq!(total, 60, "{}", deck["id"]);
            let hero = format!("lumen.{}", deck["hero"].as_str().unwrap());
            assert!(data["cards"][&hero]["signature"].is_string());
        }
        for (mode, seats) in data["byFormat"].as_object().unwrap() {
            assert_eq!(seats.as_array().unwrap().len(), 4, "{mode}");
        }
        for mode in fineprint_core::format::ALL_PRESET_IDS {
            let duel = fineprint_core::format::PRESET_IDS.contains(mode);
            assert!(duel || data["byFormat"][mode].is_array(), "{mode}");
        }
        let ixaru = &data["cards"]["lumen.ixaru"];
        assert_eq!(ixaru["power"], 7);
        assert_eq!(ixaru["colors"], json!(["W", "G"]));
        assert_eq!(ixaru["typeLine"], "Legendary Creature — Giant Avatar");
        assert_eq!(
            ixaru["keywords"],
            json!(["VIGILANCE", "TRAMPLE", "INDESTRUCTIBLE"])
        );
        assert_eq!(data["cards"]["lumen.sunfield"]["land"], "W");
        assert_eq!(data["cards"]["lumen.bat"]["token"], true);
        assert_eq!(data["cards"]["lumen.bat"]["colors"], json!(["B"]));
        // Each showcase card file has a label, and the names on the table are unique.
        let mut names = std::collections::BTreeSet::new();
        for (id, card) in data["cards"].as_object().unwrap() {
            assert!(
                names.insert(card["name"].as_str().unwrap().to_owned()),
                "{id}"
            );
        }
        for file in fs::read_dir(source()).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            let slug = name.strip_suffix(".json").unwrap();
            assert!(
                ["labels", "decks", "recruits", "auxiliary"].contains(&slug)
                    || data["cards"][format!("lumen.{slug}")].is_object(),
                "{name}"
            );
        }
        let dir = std::env::temp_dir().join(format!("fp-lumen-test-{}", std::process::id()));
        PACK.write(&dir).unwrap();
        assert_eq!(fs::read(dir.join("lumen.fpdb")).unwrap(), PACK.db);
        assert_eq!(fs::read(dir.join("lumen.json")).unwrap(), PACK.json);
        fs::remove_dir_all(dir).unwrap();
    }

    /// REQ-TEST-001. Bad arguments and incomplete sources never write a pack.
    #[test]
    fn malformed_inputs() {
        assert_eq!(run(&["--games".into()]), 1);
        assert_eq!(run(&["--games".into(), "x".into()]), 1);
        assert_eq!(run(&["--seed".into(), "1".into()]), 1);
        assert!(build(Path::new("/nonexistent/lumen")).is_err());
        assert!(load(&[]).is_err());
        assert!(config("unknown", &[]).is_err());
    }

    /// REQ-TEST-001. Every pair of showcase decks plays to the end without an engine error.
    #[test]
    fn deck_pairs_play_complete_games() {
        let duels: Vec<_> = PACK.tables().unwrap();
        let duels: Vec<_> = duels.iter().filter(|(m, _)| m == "core-duel").collect();
        assert_eq!(duels.len(), 6);
        std::thread::scope(|scope| {
            for (n, (mode, seats)) in duels.iter().enumerate() {
                scope.spawn(move || {
                    let mut config = config(mode, &seats.iter().collect::<Vec<_>>()).unwrap();
                    // The release sweep `lumen-db --games` plays from 20 life.
                    config.format.starting_life = 6;
                    let casts = play(&PACK.db, config, n as u64).unwrap();
                    assert!(casts > 0, "pair {n}");
                });
            }
        });
    }

    /// REQ-DSL-010. Entering creatures make tokens with the right body and draw or drain.
    #[test]
    fn entry_triggers() {
        let mut t = Table::new();
        for (card, token, color) in [
            ("mossveil_caller", "sprout", json!(["G"])),
            ("belfry_keeper", "bat", json!(["B"])),
            ("drone_wrangler", "drone", json!([])),
        ] {
            t.play(card, None);
            let tokens = t.ids("battlefield", token);
            assert_eq!(tokens.len(), 1, "{token}");
            assert_eq!(t.stats(&tokens[0]), Some((1, 1)));
            let view = t.view();
            let field = view["zones"]["battlefield"].as_array().unwrap();
            let object = field.iter().find(|o| o["objectId"] == tokens[0]).unwrap();
            assert_eq!(object["evaluatedCharacteristics"]["colors"], color);
        }
        for card in ["signal_thief", "meridian_oracle"] {
            let hand = t.hand();
            t.play(card, None);
            assert_eq!(t.hand(), hand + 1, "{card}");
        }
        t.play("umbral_refractor", None);
        assert_eq!(t.life(), (22, 18));
        t.play("kaida_nine", Some("PLAYER_2"));
        assert_eq!(t.life(), (22, 15));
    }

    /// REQ-DSL-010. Sprouts arrive together, and the Sanctum raises only its owner's creatures.
    #[test]
    fn sprouts_and_anthem() {
        let mut t = Table::new();
        let other = t.field("facet_golem", 2);
        t.play("chorus_of_sprouts", None);
        let sprouts = t.ids("battlefield", "sprout");
        assert_eq!((sprouts.len(), t.life()), (2, (22, 20)));
        t.play("sunken_sanctum", None);
        assert_eq!(t.stats(&sprouts[1]), Some((2, 2)));
        assert_eq!(t.stats(&other), Some((3, 3)));
    }

    /// REQ-DSL-010. Pump and shrink end with the turn, a lethal shrink does not.
    #[test]
    fn changes_until_end_of_turn() {
        let mut t = Table::new();
        let big = t.field("vinebound_colossus", 1);
        let small = t.field("shardling", 2);
        t.play("verdant_surge", Some(&big));
        assert_eq!(t.stats(&big), Some((7, 7)));
        t.play("entropy_lance", Some(&big));
        assert_eq!(t.stats(&big), Some((4, 4)));
        t.play("entropy_lance", Some(&big));
        assert_eq!(t.stats(&big), Some((1, 1)));
        t.play("entropy_lance", Some(&small));
        assert_eq!(t.stats(&small), None);
        t.main_phase(2);
        assert_eq!(t.stats(&big), Some((4, 4)));
    }

    /// REQ-DSL-010. Cards, bounce, removal, burn and a counterspell do what they say.
    #[test]
    fn spells() {
        let mut t = Table::new();
        let hand = t.hand();
        t.play("midnight_download", None);
        t.play("vigil_for_the_fallen", None);
        assert_eq!((t.hand(), t.life()), (hand + 4, (18, 20)));
        let golem = t.field("facet_golem", 2);
        let held = t.ids("hands", "facet_golem").len();
        t.play("refract", Some(&golem));
        assert_eq!(t.stats(&golem), None);
        assert_eq!(t.ids("hands", "facet_golem").len(), held + 1);
        let golem = t.field("facet_golem", 2);
        t.play("rite_of_ashen_roses", Some(&golem));
        assert_eq!(t.ids("graveyards", "facet_golem").len(), 1);
        t.play("overvolt", Some("PLAYER_2"));
        assert_eq!(t.life(), (18, 17));
        let golem = t.field("facet_golem", 2);
        t.play("overvolt", Some(&golem));
        assert_eq!(t.stats(&golem), None);
        // Player 2 answers a creature spell.
        t.cast("hollow_leviathan", 1, None);
        t.respond(ChoiceResponse::PassPriority);
        t.settle(None);
        let spell = t.ids("stack", "hollow_leviathan").remove(0);
        t.cast("null_route", 2, Some(&spell));
        t.resolve(None);
        assert!(t.ids("battlefield", "hollow_leviathan").is_empty());
        assert_eq!(t.ids("graveyards", "hollow_leviathan").len(), 1);
    }

    /// REQ-DSL-010. Only spells can be countered: a trigger on the stack is no target.
    #[test]
    fn counterspell_sees_only_spells() {
        let mut t = Table::new();
        t.cast("signal_thief", 1, None);
        for _ in 0..2 {
            t.respond(ChoiceResponse::PassPriority);
            t.settle(None);
        }
        assert_eq!(t.view()["zones"]["stack"].as_array().unwrap().len(), 1);
        let fodder = t.deal("null_route", json!({"Hand":1}), "hands", 1);
        let request = t.request();
        let ChoicePayload::PriorityAction { actions, .. } = &request.payload else {
            panic!("no priority");
        };
        assert!(!actions.iter().any(|a| {
            matches!(a, ChoiceResponse::InitiateCast { object, .. }
                if format!("OBJ_{}", object.get()) == fodder)
        }));
    }

    /// REQ-DSL-010. The sweepers reach every creature, and indestructible survives destruction.
    #[test]
    fn sweepers() {
        let mut t = Table::new();
        let ixaru = t.field("ixaru", 1);
        let mine = t.field("chrome_ronin", 1);
        let tough = t.field("ziggurat_warden", 2);
        let theirs = t.field("shardling", 2);
        t.play("chain_blackout", None);
        for (id, alive) in [
            (&ixaru, true),
            (&mine, false),
            (&tough, true),
            (&theirs, false),
        ] {
            assert_eq!(t.stats(id).is_some(), alive);
        }
        assert_eq!(t.life(), (20, 20));
        let stone = t.field("cathedral_gargoyle", 2);
        t.play("last_bell", None);
        assert_eq!(t.stats(&tough), None);
        assert_eq!(t.stats(&ixaru), Some((7, 7)));
        assert_eq!(t.stats(&stone), Some((2, 4)));
        t.play("meridian_collapse", None);
        assert_eq!((t.stats(&ixaru), t.stats(&stone)), (None, None));
        assert_eq!(t.ids("exile", "ixaru").len(), 1);
        assert_eq!(t.ids("exile", "cathedral_gargoyle").len(), 1);
    }

    /// REQ-DSL-010. An opponent cannot aim at a hexproof creature.
    #[test]
    fn hexproof() {
        let mut t = Table::new();
        let star = t.field("nyxaltis", 2);
        let whale = t.field("hollow_leviathan", 2);
        let own = t.field("nyxaltis", 1);
        let plain = t.field("facet_golem", 2);
        t.play("overvolt", Some(&plain));
        assert!(!t.offered.contains(&star) && !t.offered.contains(&whale));
        assert!(t.offered.contains(&own) && t.offered.contains(&"PLAYER_1".into()));
    }

    /// REQ-DSL-010. Combat keywords work on the printed cards.
    #[test]
    fn combat_keywords() {
        // Lifelink and flying.
        let mut t = Table::new();
        let countess = t.field("countess_orsolya", 1);
        t.main_phase(3);
        t.attack(&countess, None);
        assert_eq!(t.life(), (24, 16));
        // Haste, on the turn it arrives.
        let mut t = Table::new();
        t.play("gutterspark_runner", None);
        let runner = t.ids("battlefield", "gutterspark_runner").remove(0);
        t.attack(&runner, None);
        assert_eq!(t.life(), (20, 19));
        // Trample over a small blocker, and vigilance.
        let mut t = Table::new();
        let ixaru = t.field("ixaru", 1);
        let wall = t.field("candlelit_sentry", 2);
        t.main_phase(3);
        t.attack(&ixaru, Some(&wall));
        assert_eq!((t.life(), t.stats(&wall)), ((20, 16), None));
        let field = t.view()["zones"]["battlefield"].clone();
        let sun = field
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["objectId"] == ixaru);
        assert_eq!(sun.unwrap()["status"]["tapped"], false);
        // Deathtouch kills a larger blocker. First strike kills before it is hit.
        let mut t = Table::new();
        let stalker = t.field("voidglass_stalker", 1);
        let golem = t.field("vinebound_colossus", 2);
        t.main_phase(3);
        t.attack(&stalker, Some(&golem));
        assert_eq!((t.stats(&stalker), t.stats(&golem)), (None, None));
        let mut t = Table::new();
        let duelist = t.field("vesper_duelist", 1);
        let cub = t.field("bramblehide_cub", 2);
        t.main_phase(3);
        t.attack(&duelist, Some(&cub));
        assert_eq!((t.stats(&duelist), t.stats(&cub)), (Some((2, 1)), None));
    }

    /// REQ-DSL-010. Lands and the reservoir make mana, luminaries use their loyalty abilities.
    #[test]
    fn mana_and_loyalty() {
        let mut t = Table::new();
        let pool = t.field("lucid_reservoir", 1);
        t.activate(&pool, "a0", None);
        let mana = &t.view()["players"][0]["manaPool"];
        assert_eq!(mana.as_array().unwrap().len(), 1, "{mana}");
        for (card, target, life) in [
            ("ixaru_unbound", None, (22, 20)),
            ("orsolya_eternal", None, (23, 19)),
            ("kaida_unchained", Some("PLAYER_2"), (23, 18)),
            ("nyxaltis_radiant", None, (23, 17)),
        ] {
            t.play(card, None);
            let id = t.ids("battlefield", card).remove(0);
            t.activate(&id, "a0", target);
            assert_eq!(t.life(), life, "{card}");
        }
        t.main_phase(3);
        let hand = t.hand();
        for (card, token) in [
            ("ixaru_unbound", Some("sprout")),
            ("orsolya_eternal", Some("bat")),
            ("kaida_unchained", Some("drone")),
            ("nyxaltis_radiant", None),
        ] {
            let id = t.ids("battlefield", card).remove(0);
            t.activate(&id, "a1", None);
            if let Some(token) = token {
                assert_eq!(t.ids("battlefield", token).len(), 1);
            }
        }
        assert_eq!(t.hand(), hand + 1);
    }

    /// REQ-FMT-001. Singleton tables, duplicates only among basic lands, led by each legend.
    #[test]
    fn leader_lists() {
        let data = PACK.data().unwrap();
        for (mode, size) in [("leader", 100), ("short-leader", 60), ("spell-leader", 60)] {
            for seat in data["byFormat"][mode].as_array().unwrap() {
                let main = seat["deck"]["main"].as_array().unwrap();
                let total: u64 = main.iter().map(|e| e["count"].as_u64().unwrap()).sum();
                assert_eq!(total, size, "{mode}");
                assert!(main[2..].iter().all(|e| e["count"] == 1));
                assert!(!seat["deck"]["commandZone"].as_array().unwrap().is_empty());
            }
        }
    }
}
