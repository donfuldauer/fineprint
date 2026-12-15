// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Build the synthetic client demonstration, optionally exercising complete seeded matches.
//! REQ-NFR-004, REQ-TEST-001. No imported or externally downloaded data are used.
use fineprint_bot::{DemoBot, RandomLegal};
use fineprint_core::{
    api::{CardDatabaseArtifact, GameOverReason, IRulesEngine, MatchConfig, RulesEngine},
    format::{DeckSubmission, RULES_BASELINE, preset},
};
use fineprint_dsl::{
    canonical::to_canonical_vec,
    card::{AbilityAST, Origin, SupportStatus},
};
use fineprint_ingest::{artifact, status::Build, tests::run_smoke};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "fuzz.rs"]
pub(crate) mod fuzz;
#[path = "../../tests/fixtures/cards/loader.rs"]
mod library;

#[path = "bench.rs"]
pub(crate) mod bench;

const DECKS: &str = include_str!("../../tests/demo-decks/decks.json");
const LABELS: &str = include_str!("../../tests/demo-decks/labels.json");
const USAGE: &str =
    "cargo xtask demo-db [--games <count>] [--seed <first>] [--policy demo|random] [--jobs <1-64>]";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deck {
    name: String,
    description: String,
    deck: DeckSubmission,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    name: String,
    description: String,
}

struct Demo {
    db: Vec<u8>,
    json: Vec<u8>,
    config: MatchConfig,
}

// REQ-OBJ-002, REQ-SBA-001. Hand out one supplemental pack per seat.
fn unset_decks(
    build: &mut Build,
    cards: &mut BTreeMap<String, serde_json::Value>,
    duel: &[Deck; 2],
) -> Result<serde_json::Value, String> {
    let template = build
        .definitions
        .get("test.vanilla_red_3_1")
        .ok_or("missing creature template")?
        .clone();
    let mut command = Vec::new();
    for n in 0..26 {
        let mut def = template.clone();
        let id = format!("test.midway_{n:02}");
        let f = &mut def.faces[0];
        f.name = id.clone();
        let mut kinds = Vec::new();
        let description = if n < 25 {
            let ride = n < 10;
            let subtype = if ride { "Attraction" } else { "Contraption" };
            f.card_types = vec!["Artifact".into()];
            f.subtypes = vec![subtype.into()];
            f.power = None;
            f.toughness = None;
            f.mana_cost = None;
            if ride {
                def.layout = fineprint_dsl::card::LayoutBehavior::Attraction;
            }
            let kind = if ride {
                "ROLLED_DIE"
            } else {
                "DESIGNATION_GAINED"
            };
            let variants = if ride {
                vec![format!("VISIT_{}", 2 + n % 4), "VISIT_6".into()]
            } else {
                vec!["CRANK".to_owned()]
            };
            for variant in &variants {
                kinds.push(json!({"kind":"TRIGGERED","abilityId":variant,"trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"},"filters":{"variant":variant}}},"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}));
            }
            command.push(id.clone());
            format!("{} · Gain 1 life.", variants.join(" or "))
        } else {
            kinds.push(json!({"kind":"KEYWORD","keyword":"SPACE_SCULPTOR","abilityId":"sectors","params":{}}));
            kinds.push(json!({"kind":"TRIGGERED","abilityId":"enter","trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},"effect":[{"op":"NATIVE_EFFECT","id":"native.action.open_an_attraction","version":1,"params":{}},{"op":"NATIVE_EFFECT","id":"native.action.assemble_a_contraption","version":1,"params":{}}]}));
            "Space sculptor. On entry, open an Attraction and assemble a Contraption.".to_string()
        };
        f.abilities = serde_json::from_value(json!(kinds)).map_err(|e| e.to_string())?;
        let data = serde_json::to_value(&*f).map_err(|e| e.to_string())?;
        cards.insert(id.clone(),json!({"name":format!("Midway {n}"),"description":description,"cost":data["manaCost"].as_str().unwrap_or_default(),"types":f.card_types,"power":data["power"]["LITERAL"],"toughness":data["toughness"]["LITERAL"],"keywords":[]}));
        def.card_def_id = id.clone();
        let def = def.seal().map_err(|e| e.to_string())?;
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        build.definitions.insert(id, def);
    }
    let mut seat = serde_json::to_value(&duel[0]).map_err(|e| e.to_string())?;
    seat["name"] = json!("Midway");
    seat["description"] = json!("Open Attractions, crank Contraptions and assign sectors.");
    seat["deck"]["commandZone"] = json!(command);
    seat["deck"]["main"][2]["cardDefId"] = json!("test.midway_25");
    Ok(json!(vec![seat; 4]))
}

// REQ-NFR-003. Derive a singleton roster from the same synthetic fixtures.
// Each printed recruit is independently sealed, registered and smoke-tested.
fn mode_decks(
    build: &mut Build,
    cards: &mut BTreeMap<String, serde_json::Value>,
    duel: &[Deck; 2],
) -> Result<serde_json::Value, String> {
    let template = build
        .definitions
        .get("test.vanilla_red_3_1")
        .ok_or("missing recruit template")?
        .clone();
    let mut recruits = Vec::new();
    for n in 0..50 {
        let mut def = template.clone();
        let id = format!("test.expedition_{n:02}");
        let face = &mut def.faces[0];
        let label = match n {
            0 => "Expedition captain".to_owned(),
            1 => "Expedition navigator".to_owned(),
            _ => format!("Expedition scout {n:02}"),
        };
        def.card_def_id = id.clone();
        face.name = id.clone();
        if n < 2 {
            face.supertypes = vec!["Legendary".to_string()];
        }
        if n == 1 {
            face.card_types = vec!["Planeswalker".into()];
            face.power = None;
            face.toughness = None;
            face.loyalty = Some(4);
        } else if n >= 2 {
            recruits.push(id.clone());
        }
        let data = serde_json::to_value(&*face).map_err(|e| e.to_string())?;
        cards.insert(id.clone(),json!({"name":label,"description":if n==1 {"Starts with four loyalty."}else{"A red 3/1 creature."},"cost":data["manaCost"],"types":face.card_types,"power":data["power"]["LITERAL"],"toughness":data["toughness"]["LITERAL"],"keywords":[]}));
        let def = def.seal().map_err(|e| e.to_string())?;
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        build.definitions.insert(id, def);
    }
    let singleton = |size: usize, oath: bool| {
        let command = if oath {
            vec!["test.expedition_01", "test.burn_3_any_target"]
        } else {
            vec!["test.expedition_00"]
        };
        let mut pool = command.clone();
        if !oath {
            pool.push("test.burn_3_any_target");
        }
        pool.extend(["test.haste_2_1", "test.first_strike_2_1"]);
        pool.extend(recruits.iter().take(size / 2 - 4).map(String::as_str));
        let mut main = vec![json!({"cardDefId":"test.basic_mountain","count":size-pool.len()})];
        main.extend(pool.into_iter().map(|id| json!({"cardDefId":id,"count":1})));
        json!({"name":if oath{"Navigator's watch"}else{"Captain's expedition"},"description":format!("{size} cards · {}",if oath{"Navigator and Heat Arc in command"}else{"Captain in command"}),"deck":{"main":main,"sideboard":[],"commandZone":command}})
    };
    let mut nested = template.clone();
    let spell_id = "test.inner_journey";
    nested.card_def_id = spell_id.into();
    let face = &mut nested.faces[0];
    face.name = spell_id.into();
    face.card_types = vec!["Sorcery".into()];
    face.power = None;
    face.toughness = None;
    face.mana_cost =
        Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").map_err(|e| e.to_string())?);
    face.abilities =
        vec![serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"journey",
        "effect":[{"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}},
        {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
    })).map_err(|e|e.to_string())?];
    let nested = nested.seal().map_err(|e| e.to_string())?;
    run_smoke(&nested)?;
    build.definitions.insert(spell_id.into(), nested);
    cards.insert(spell_id.into(),json!({"name":"Inner Journey","description":"Start a subgame with the remaining libraries. When it ends, return and gain one life.","cost":"{1}","types":["Sorcery"],"keywords":[]}));
    let mut journeys = serde_json::to_value(duel).map_err(|e| e.to_string())?;
    for seat in 0..2 {
        journeys[seat]["deck"]["main"][2] = json!({"cardDefId":spell_id,"count":4});
    }
    let group = [&duel[0], &duel[1], &duel[0], &duel[1]];
    let unset = unset_decks(build, cards, duel)?;
    let mut planar = Vec::new();
    let mut schemes = Vec::new();
    for n in 0..20 {
        let mut def = template.clone();
        let planar_card = n < 10;
        let id = format!("test.frontier_{n:02}");
        let (ty, kind, variant) = match n {
            0..=7 => ("Plane", "ROLLED_DIE", "CHAOS_ENSUES"),
            8..=9 => ("Phenomenon", "DESIGNATION_GAINED", "PHENOMENON_ENCOUNTERED"),
            _ => ("Scheme", "DESIGNATION_GAINED", "SCHEME_SET"),
        };
        let amount = 1 + n % 3;
        let f = &mut def.faces[0];
        f.name = id.clone();
        f.card_types = vec![ty.into()];
        f.power = None;
        f.toughness = None;
        f.subtypes.clear();
        f.mana_cost = None;
        f.abilities=vec![serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"restore","functionsIn":["COMMAND"],
         "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"},"filters":{"variant":variant}}},
         "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":amount}}]})).map_err(|e|e.to_string())?];
        def.layout = if planar_card {
            planar.push(id.clone());
            fineprint_dsl::card::LayoutBehavior::Planar
        } else {
            schemes.extend([id.clone(), id.clone()]);
            fineprint_dsl::card::LayoutBehavior::Scheme
        };
        def.card_def_id = id.clone();
        let def = def.seal().map_err(|e| e.to_string())?;
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        build.definitions.insert(id.clone(), def);
        cards.insert(id,json!({"name":format!("Frontier {ty} {n}"),"description":format!("{variant} · Gain {amount} life."),"cost":"","types":[ty],"keywords":[]}));
    }
    let mut plane_tables = serde_json::to_value(group).map_err(|e| e.to_string())?;
    let mut scheme_tables = plane_tables.clone();
    for seat in 0..group.len() {
        plane_tables[seat]["deck"]["commandZone"] = json!(planar);
    }
    scheme_tables[0]["deck"]["commandZone"] = json!(schemes);
    Ok(
        json!({"subgame":journeys,"unset":unset,"planechase":plane_tables,"archenemy":scheme_tables,"multiplayer":group,"two-headed-giant":group,
 "commander":vec![singleton(100,false);4],"brawl":vec![singleton(60,false);4],"oathbreaker":vec![singleton(60,true);4]}),
    )
}

// REQ-FMT-004. Both seats can cast a genuine seek spell in the opt-in pack.
fn digital_pack(
    build: &mut Build,
    cards: &mut BTreeMap<String, serde_json::Value>,
    decks: &[Deck; 2],
) -> Result<serde_json::Value, String> {
    let original = "test.burn_3_any_target";
    let id = "test.survey_horizon";
    let mut spell = build
        .definitions
        .get(original)
        .ok_or("missing red spell")?
        .clone();
    spell.card_def_id = id.into();
    spell.digital_only = true;
    spell.faces[0].name = id.into();
    // Keep the synthetic text span from the template. Seek has no target.
    let [AbilityAST::Spell(ability)] = spell.faces[0].abilities.as_mut_slice() else {
        return Err("expected one spell ability in the digital template".into());
    };
    ability.targets = None;
    ability.effect = vec![
        serde_json::from_value(json!({
            "op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{"kind":"SEEK"}
        }))
        .map_err(|e| e.to_string())?,
    ];
    let spell = spell.seal().map_err(|e| e.to_string())?;
    run_smoke(&spell).map_err(|e| e.to_string())?;
    build.definitions.insert(id.into(), spell);
    let mut label = cards[original].clone();
    label["name"] = json!("Survey the horizon");
    label["description"] = json!("Seek a card from your library without revealing it.");
    cards.insert(id.into(), label);
    let mut pack = json!([decks[0], decks[0]]);
    for deck in pack.as_array_mut().ok_or("invalid pack")? {
        deck["name"] = json!("Horizon scouting");
        for entry in deck["deck"]["main"]
            .as_array_mut()
            .ok_or("invalid roster")?
        {
            if entry["cardDefId"] == original {
                entry["cardDefId"] = json!(id);
            }
        }
    }
    Ok(pack)
}

// REQ-OBJ-002, REQ-ZONE-001. Plain sideboard submissions keep these modes
// playable over the same client protocol as an ordinary duel.
fn casual_packs(
    build: &mut Build,
    cards: &mut BTreeMap<String, serde_json::Value>,
    duel: &[Deck; 2],
    modes: &mut serde_json::Value,
) -> Result<(), String> {
    use fineprint_dsl::card::{ColorBitmask, LayoutBehavior};
    let group = json!([duel[0], duel[1], duel[0], duel[1]]);
    modes["ante"] = group.clone();
    for (mode, layout, kind, label, description) in [
        (
            "vanguard",
            LayoutBehavior::Vanguard,
            "Vanguard",
            "Trail guide",
            "Start with 3 extra life and one extra card. Your maximum hand size increases by one.",
        ),
        (
            "conspiracy",
            LayoutBehavior::Conspiracy,
            "Conspiracy",
            "Reserve supplies",
            "Pay one mana to gain one life. Activate only once.",
        ),
    ] {
        let id = format!("test.{mode}_guide");
        let mut def = build
            .definitions
            .get("test.vanilla_red_3_1")
            .ok_or("missing guide template")?
            .clone();
        def.card_def_id = id.clone();
        def.layout = layout;
        def.color_identity = ColorBitmask::NONE;
        let face = &mut def.faces[0];
        face.name = id.clone();
        face.card_types = vec![kind.into()];
        face.power = None;
        face.toughness = None;
        face.mana_cost = None;
        if mode == "vanguard" {
            face.life_modifier = Some(3);
            face.hand_modifier = Some(1);
        } else {
            face.abilities = vec![serde_json::from_value(json!({
                "abilityId":"reserve","kind":"ACTIVATED","functionsIn":["COMMAND"],
                "cost":[{"cost":"PAY_MANA","mana":"{1}"}],"limits":[{"perGame":1}],
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
            })).map_err(|e| e.to_string())?];
        }
        cards.insert(
            id.clone(),
            json!({"name":label,"description":description,"types":[kind],"keywords":[]}),
        );
        let def = def.seal().map_err(|e| e.to_string())?;
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        build.definitions.insert(id.clone(), def);
        modes[mode] = group.clone();
        for i in 0..4 {
            modes[mode][i]["deck"]["sideboard"] = json!([{"cardDefId":id,"count":1}]);
        }
    }
    Ok(())
}

fn build(decks: &str, labels: &str) -> Result<Demo, String> {
    prepare(decks, labels).map(|(demo, _)| demo)
}

/// Use exactly the same sealed synthetic inputs and format packs as the clients.
pub(crate) fn golden_pack() -> Result<(Build, serde_json::Value), String> {
    let (demo, cards) = prepare(DECKS, LABELS)?;
    Ok((
        cards,
        serde_json::from_slice(&demo.json).map_err(|e| e.to_string())?,
    ))
}

fn prepare(decks: &str, labels: &str) -> Result<(Demo, Build), String> {
    let decks: [Deck; 2] = serde_json::from_str(decks).map_err(|e| e.to_string())?;
    let labels: BTreeMap<String, Label> =
        serde_json::from_str(labels).map_err(|e| e.to_string())?;
    let mut ids = BTreeSet::new();
    for list in &decks {
        if list
            .deck
            .main
            .iter()
            .map(|e| u64::from(e.count))
            .sum::<u64>()
            != 60
            || !list.deck.sideboard.is_empty()
        {
            return Err(format!(
                "{} requires exactly 60 main cards and no sideboard",
                list.name
            ));
        }
        ids.extend(list.deck.main.iter().map(|e| e.card_def_id.clone()));
    }
    let mut build = Build::default();
    let mut cards = BTreeMap::new();
    for card in library::load_all() {
        let mut def = card.def;
        let id = def.card_def_id.clone();
        if !ids.contains(&id) && !labels.contains_key(&id) {
            continue;
        }
        let label = labels
            .get(&id)
            .ok_or_else(|| format!("missing label for {id}"))?;
        def.source.rules_baseline = RULES_BASELINE.into();
        def.source.origin = Origin::Parser;
        def.source.verified_by = None;
        def.support_status = SupportStatus::AutoParsed;
        let def = def.seal().map_err(|e| e.to_string())?;
        run_smoke(&def).map_err(|e| format!("{id}: {e}"))?;
        let face = &def.faces[0];
        let data = serde_json::to_value(face).map_err(|e| e.to_string())?;
        let keywords: Vec<_> = face
            .abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Keyword(k) => Some(&k.keyword),
                _ => None,
            })
            .collect();
        cards.insert(
            id.clone(),
            json!({
                "name":label.name, "description":label.description,
                "cost":data["manaCost"].as_str().unwrap_or_default(), "types":face.card_types,
                "power":data["power"]["LITERAL"], "toughness":data["toughness"]["LITERAL"],
                "keywords":keywords
            }),
        );
        build.definitions.insert(id, def);
    }
    if let Some(unknown) = ids
        .iter()
        .chain(labels.keys())
        .find(|id| !cards.contains_key(*id))
    {
        return Err(format!("unknown synthetic card {unknown}"));
    }
    let mut by_format = mode_decks(&mut build, &mut cards, &decks)?;
    by_format["digital"] = digital_pack(&mut build, &mut cards, &decks)?;
    casual_packs(&mut build, &mut cards, &decks, &mut by_format)?;
    let db = artifact::encode(&build, &BTreeMap::new())?;
    let json = to_canonical_vec(
        &json!({"formatId":"standard","decks":decks,"byFormat":by_format,"cards":cards}),
    )
    .map_err(|e| e.to_string())?;
    let mut format = preset("standard").ok_or("missing constructed preset")?;
    // External ban lists do not apply to the synthetic library.
    format.banlist_ref = None;
    let config = MatchConfig {
        format,
        decks: decks.into_iter().map(|d| d.deck).collect(),
        starting_player: None,
    };
    Ok((Demo { db, json, config }, build))
}

fn load(db: &[u8]) -> Result<RulesEngine, String> {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::from_bytes(db)?);
    if !report.rejected.is_empty() {
        return Err(format!("demo registration failed: {:?}", report.rejected));
    }
    Ok(engine)
}

#[derive(Clone, Copy, Debug)]
enum Policy {
    Demo,
    Random,
}

impl Demo {
    fn exercise(&self, first: u64, games: u64, policy: Policy, jobs: usize) -> Result<(), String> {
        let last = first
            .checked_add(games.saturating_sub(1))
            .ok_or("seed range overflows")?;
        if games == 0 {
            return load(&self.db)?
                .create_match(self.config.clone(), first)
                .map(|_| ())
                .map_err(|e| format!("seed {first}: {e:?}"));
        }
        let jobs = jobs.min(usize::try_from(games).unwrap_or(usize::MAX));
        eprintln!(
            "Playing {games} {policy:?} games with seeds {first} through {last} on {jobs} workers"
        );
        let completed = AtomicU64::new(0);
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for worker in 0..jobs {
                let count = &completed;
                workers.push(scope.spawn(move || {
                    let seeds = (first..=last).skip(worker).step_by(jobs);
                    self.play(seeds, policy, games, count)
                }));
            }
            for worker in workers {
                worker.join().map_err(|_| "demo worker panicked")??;
            }
            Ok(())
        })
    }
    fn play(
        &self,
        seeds: impl Iterator<Item = u64>,
        policy: Policy,
        games: u64,
        count: &AtomicU64,
    ) -> Result<(), String> {
        // Drop completed matches in bounded batches instead of retaining the whole sweep.
        let mut engine = load(&self.db)?;
        for (index, seed) in seeds.enumerate() {
            if index != 0 && index.is_multiple_of(16) {
                engine = load(&self.db)?;
            }
            let session = engine
                .create_match(self.config.clone(), seed)
                .map_err(|e| format!("seed {seed}: {e:?}"))?;
            let mut random = RandomLegal::new(!seed);
            let mut demo = DemoBot::new(!seed);
            let result = engine
                .simulate_match(session, 16384, |request| match policy {
                    Policy::Demo => demo.answer(request),
                    Policy::Random => random.answer(request),
                })
                .map_err(|e| format!("seed {seed}: {e:?}"))?;
            if !matches!(
                result.reason,
                GameOverReason::StateBasedAction | GameOverReason::Draw
            ) {
                return Err(format!("seed {seed}: unexpected result {result:?}"));
            }
            let completed = count.fetch_add(1, Ordering::Relaxed) + 1;
            if completed == 1 || completed == games || completed.is_multiple_of(10) {
                eprintln!("{completed} / {games} completed");
            }
        }
        Ok(())
    }
    fn write(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir)
            .and_then(|()| fs::write(dir.join("demo.fpdb"), &self.db))
            .and_then(|()| fs::write(dir.join("decks.json"), &self.json))
            .map_err(|e| format!("{}: {e}", dir.display()))
    }
}

fn execute(args: &[String]) -> Result<(), String> {
    let mut games = None;
    let mut seed = None;
    let mut policy = None;
    let mut jobs = None;
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err(USAGE.into());
        };
        let slot = match key.as_str() {
            "--policy" if policy.is_none() => {
                policy = Some(match value.as_str() {
                    "demo" => Policy::Demo,
                    "random" => Policy::Random,
                    _ => return Err(USAGE.into()),
                });
                continue;
            }
            "--jobs" if jobs.is_none() => {
                jobs = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|n| (1..=64).contains(n))
                        .ok_or(USAGE)?,
                );
                continue;
            }
            "--games" if games.is_none() => &mut games,
            "--seed" if seed.is_none() => &mut seed,
            _ => return Err(USAGE.into()),
        };
        *slot = Some(value.parse::<u64>().map_err(|_| USAGE)?);
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/demo");
    let demo = build(DECKS, LABELS)?;
    demo.exercise(
        seed.unwrap_or_default(),
        games.unwrap_or_default(),
        policy.unwrap_or(Policy::Demo),
        jobs.unwrap_or(1),
    )?;
    demo.write(&dir)?;
    println!("Wrote demo.fpdb and decks.json in {}", dir.display());
    Ok(())
}

pub(crate) fn run(args: &[String]) -> u8 {
    match execute(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("demo-db: {e}");
            1
        }
    }
}

fn check_parity(demo: &Demo, seed: u64) {
    use fineprint_core::api::{ApiError, PlayerAction, UNSUPPORTED};
    use fineprint_core::choice::ChoiceResponse;
    let mut simulated = load(&demo.db).unwrap();
    let mut interactive = load(&demo.db).unwrap();
    let session = simulated.create_match(demo.config.clone(), seed).unwrap();
    let live = interactive.create_match(demo.config.clone(), seed).unwrap();
    let mut first = DemoBot::new(!seed);
    let mut second = DemoBot::new(!seed);
    let mut cast = false;
    let mut attacked = false;
    let result = simulated.simulate_match(session,16384,|q| {
        let pending = interactive.get_pending_choice(live).unwrap().unwrap();
        assert_eq!(*q,pending,"seed {seed}");
        let answer = first.answer(q).unwrap();
        assert_eq!(Some(answer.clone()),second.answer(&pending));
        let outcome = interactive.submit_action(live,pending.chooser,PlayerAction::Respond {
            request_id:pending.request_id,
            response:answer.clone(),
        });
        if let Err(e) = outcome {
            assert!(matches!(&e, ApiError::IllegalResponse(reason) if !reason.starts_with(UNSUPPORTED)), "seed {seed}: {e:?}");
        } else {
            cast |= matches!(answer,ChoiceResponse::InitiateCast {..});
            attacked |= matches!(&answer, ChoiceResponse::SubmitAttackers {attacks} if !attacks.is_empty());
        }
        Some(answer)
    }).unwrap();
    assert_eq!(interactive.game_over(live).unwrap(), Some(result));
    assert!(
        cast && attacked,
        "seed {seed} must exercise spells and combat"
    );
}

/// REQ-TEST-001. Compare both complete demo matches with the public interactive API.
pub(crate) fn full_demo_matches_interactive_engine() {
    let demo = build(DECKS, LABELS).unwrap();
    for seed in [0, 1] {
        check_parity(&demo, seed);
        eprintln!("seed {seed} matched the interactive game");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// REQ-NFR-004, REQ-TEST-001. Rebuild independently and use the client-facing bytes.
    #[test]
    fn reproducible_and_loadable() {
        let demo = build(DECKS, LABELS).unwrap();
        let again = build(DECKS, LABELS).unwrap();
        assert_eq!(demo.db, again.db);
        assert_eq!(demo.json, again.json);
        demo.exercise(u64::MAX, 0, Policy::Demo, 1).unwrap();
        assert!(demo.exercise(u64::MAX, 2, Policy::Random, 1).is_err());
        let data: serde_json::Value = serde_json::from_slice(&demo.json).unwrap();
        assert_ne!(data["decks"][0]["deck"], data["decks"][1]["deck"]);
        for d in &demo.config.decks {
            for item in &d.main {
                assert!(data["cards"][&item.card_def_id]["name"].is_string());
            }
        }
        let dir = std::env::temp_dir().join(format!("fp-demo-test-{}", std::process::id()));
        demo.write(&dir).unwrap();
        for (file, expected) in [("demo.fpdb", &demo.db), ("decks.json", &demo.json)] {
            let path = dir.join(file);
            assert_eq!(fs::read(&path).unwrap(), *expected);
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
    /// REQ-TEST-001. Do not write malformed decks or begin an invalid seed sweep.
    #[test]
    fn malformed_inputs() {
        assert!(build(&DECKS.replacen("12", "11", 1), LABELS).is_err());
        assert!(build(DECKS, "{}").is_err());
        assert!(load(&[]).is_err());
        assert_eq!(run(&["--jobs".into(), "0".into()]), 1);
        assert_eq!(run(&["--jobs".into(), "65".into()]), 1);
        assert_eq!(run(&["--policy".into(), "unknown".into()]), 1);
        assert_eq!(run(&["--seed".into()]), 1);
        assert_eq!(run(&["--games".into(), "x".into()]), 1);
        assert_eq!(
            run(&["--games".into(), "1".into(), "--games".into(), "2".into()]),
            1
        );
    }
    #[test]
    fn short_demo_matches_interactive_engine() {
        let mut demo = build(DECKS, LABELS).unwrap();
        demo.config.format.deck.min_main = 8;
        demo.config.format.starting_hand_size = 6;
        demo.config.format.starting_life = 2;
        for deck in &mut demo.config.decks {
            deck.main.retain(|entry| {
                matches!(
                    entry.card_def_id.as_str(),
                    "test.basic_mountain"
                        | "test.haste_2_1"
                        | "test.basic_forest_control"
                        | "test.vanilla_green_2_2"
                )
            });
            for entry in &mut deck.main {
                entry.count = 4;
            }
        }
        for seed in [0, 1] {
            check_parity(&demo, seed);
        }
        demo.exercise(0, 2, Policy::Demo, 2).unwrap();
    }
}
