// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-NFR-003/004, REQ-TEST-001. A separate synthetic collection for full
//! nondefault autoplay. Standard and all human controls use the normal demo.
use fineprint_core::{
    api::{CardDatabaseArtifact, IRulesEngine, MatchConfig, RulesEngine},
    format::{ALL_PRESET_IDS, PRESET_IDS, preset},
};
use fineprint_dsl::{canonical::to_canonical_vec, mana::ManaCostDSL};
use fineprint_ingest::{artifact, tests::run_smoke};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn build() -> Result<(Vec<u8>, Vec<u8>), String> {
    let (mut build, mut pack) = crate::demo_db::golden_pack()?;
    let labels = pack["cards"].as_object_mut().ok_or("missing card labels")?;
    if labels.len() != build.definitions.len() {
        return Err("inconsistent card labels".into());
    }
    let haste = build
        .definitions
        .get("test.haste_2_1")
        .and_then(|d| d.faces.first())
        .ok_or("missing haste template")?
        .clone();
    for (id, def) in &mut build.definitions {
        if id != &def.card_def_id {
            return Err(format!("inconsistent id {id}"));
        }
        let label = labels
            .get_mut(id)
            .ok_or_else(|| format!("missing label for {id}"))?;
        let face = def
            .faces
            .first_mut()
            .ok_or_else(|| format!("missing face for {id}"))?;
        if !face.abilities.is_empty() || face.power.is_none() {
            continue;
        }
        // Keep the commander's colored cost and each singleton's unique name.
        if id != "test.expedition_00" {
            face.mana_cost = Some(ManaCostDSL::parse("{0}").map_err(|e| format!("{e:?}"))?);
        }
        face.abilities.clone_from(&haste.abilities);
        face.text.clone_from(&haste.text);
        face.power =
            Some(serde_json::from_value(json!({"LITERAL":50})).map_err(|e| e.to_string())?);
        let data = serde_json::to_value(&*face).map_err(|e| e.to_string())?;
        label["cost"] = data["manaCost"].clone();
        label["types"] = data["cardTypes"].clone();
        label["power"] = data["power"]["LITERAL"].clone();
        label["toughness"] = data["toughness"]["LITERAL"].clone();
        label["keywords"] = json!([data["abilities"][0]["keyword"]]);
        label["description"] = json!(format!("Haste · {}/{}", label["power"], label["toughness"]));
        *def = def.clone().seal().map_err(|e| e.to_string())?;
        run_smoke(def).map_err(|e| format!("{id}: {e}"))?;
    }
    let db = artifact::encode(&build, &Default::default())?;
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::from_bytes(&db)?);
    if !report.rejected.is_empty()
        || report.accepted.len() != build.definitions.len()
        || report
            .accepted
            .iter()
            .any(|id| !build.definitions.contains_key(id))
    {
        return Err(format!("matrix registration mismatch: {report:?}"));
    }
    validate_tables(&mut engine, &pack)?;
    Ok((db, to_canonical_vec(&pack).map_err(|e| e.to_string())?))
}

fn validate_tables(engine: &mut RulesEngine, pack: &Value) -> Result<(), String> {
    for &mode in ALL_PRESET_IDS {
        let mut format = preset(mode)
            .filter(|f| f.format_id == mode)
            .ok_or_else(|| format!("missing format {mode}"))?;
        format.banlist_ref = None;
        let entries = if PRESET_IDS.contains(&mode) {
            &pack["decks"]
        } else {
            &pack["byFormat"][mode]
        };
        let decks = entries
            .as_array()
            .ok_or_else(|| format!("missing decks for {mode}"))?
            .iter()
            .map(|v| serde_json::from_value(v["deck"].clone()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        engine
            .create_match(
                MatchConfig {
                    format,
                    decks,
                    starting_player: None,
                },
                42,
            )
            .map_err(|e| format!("matrix {mode}: {e:?}"))?;
    }
    Ok(())
}

fn write(dir: &Path) -> Result<(), String> {
    let (db, pack) = build()?;
    fs::create_dir_all(dir)
        .and_then(|()| fs::write(dir.join("matrix.fpdb"), db))
        .and_then(|()| fs::write(dir.join("decks.json"), pack))
        .map_err(|e| e.to_string())
}

pub(crate) fn run() -> u8 {
    match write(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/client-matrix")) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("client-matrix: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// REQ-CORE-006, REQ-NFR-003. Stable sealed faces, metadata and command costs.
    #[test]
    fn req_test_001_client_collection() {
        let (db, json) = build().unwrap();
        let pack: Value = serde_json::from_slice(&json).unwrap();
        let scout = &pack["cards"]["test.expedition_02"];
        assert_eq!(scout["power"], 50);
        assert_eq!(scout["keywords"], json!(["HASTE"]));
        assert_eq!(scout["cost"], "{0}");
        assert_eq!(pack["cards"]["test.expedition_00"]["cost"], "{2}{R}");
        assert_eq!(build().unwrap(), (db, json));
    }
}
