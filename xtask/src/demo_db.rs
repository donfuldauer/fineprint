// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Build the synthetic client demonstration, optionally exercising complete seeded matches.
//! REQ-NFR-004, REQ-TEST-001. No imported or externally downloaded data are used.
use fineprint_bot::RandomLegal;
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
};

#[path = "../../tests/fixtures/cards/loader.rs"]
mod library;

const DECKS: &str = include_str!("../../tests/demo-decks/decks.json");
const LABELS: &str = include_str!("../../tests/demo-decks/labels.json");
const USAGE: &str = "cargo xtask demo-db [--games <count>] [--seed <first>]";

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

fn build(decks: &str, labels: &str) -> Result<Demo, String> {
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
    let db = artifact::encode(&build, &BTreeMap::new())?;
    let json = to_canonical_vec(&json!({"formatId":"standard","decks":decks,"cards":cards}))
        .map_err(|e| e.to_string())?;
    let mut format = preset("standard").ok_or("missing constructed preset")?;
    // External ban lists do not apply to the synthetic library.
    format.banlist_ref = None;
    let config = MatchConfig {
        format,
        decks: decks.into_iter().map(|d| d.deck).collect(),
        starting_player: None,
    };
    Ok(Demo { db, json, config })
}

fn load(db: &[u8]) -> Result<RulesEngine, String> {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::from_bytes(db)?);
    if !report.rejected.is_empty() {
        return Err(format!("demo registration failed: {:?}", report.rejected));
    }
    Ok(engine)
}

impl Demo {
    fn exercise(&self, first: u64, games: u64) -> Result<(), String> {
        // Drop completed matches in bounded batches instead of retaining the whole sweep.
        let mut engine = load(&self.db)?;
        let last = first
            .checked_add(games.saturating_sub(1))
            .ok_or("seed range overflows")?;
        if games > 0 {
            eprintln!("Playing {games} demo games with seeds {first} through {last}");
        }
        for seed in first..=last {
            if seed != first && (seed - first).is_multiple_of(16) {
                engine = load(&self.db)?;
            }
            let session = engine
                .create_match(self.config.clone(), seed)
                .map_err(|e| format!("seed {seed}: {e:?}"))?;
            if games == 0 {
                break;
            }
            let result = RandomLegal::new(!seed)
                .play(&mut engine, session, 16384)
                .map_err(|e| format!("seed {seed}: {e:?}"))?;
            if !matches!(
                result.reason,
                GameOverReason::StateBasedAction | GameOverReason::Draw
            ) {
                return Err(format!("seed {seed}: unexpected result {result:?}"));
            }
            let completed = seed - first + 1;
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
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err(USAGE.into());
        };
        let slot = match key.as_str() {
            "--games" if games.is_none() => &mut games,
            "--seed" if seed.is_none() => &mut seed,
            _ => return Err(USAGE.into()),
        };
        *slot = Some(value.parse::<u64>().map_err(|_| USAGE)?);
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/demo");
    let demo = build(DECKS, LABELS)?;
    demo.exercise(seed.unwrap_or_default(), games.unwrap_or_default())?;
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
        demo.exercise(u64::MAX, 0).unwrap();
        assert!(demo.exercise(u64::MAX, 2).is_err());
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
        assert_eq!(run(&["--seed".into()]), 1);
        assert_eq!(run(&["--games".into(), "x".into()]), 1);
        assert_eq!(
            run(&["--games".into(), "1".into(), "--games".into(), "2".into()]),
            1
        );
    }
}
