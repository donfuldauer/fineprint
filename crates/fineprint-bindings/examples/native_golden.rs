// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native reference replay for the three browser engines and Node (REQ-NFR-003).
use fineprint_core::replay::{ReplayLog, record_scripted_game};
use serde_json::{Value, json};

fn main() {
    let input = [
        include_bytes!("../../../tests/fixtures/cards/lands/mana_land_green.json").as_slice(),
        include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json").as_slice(),
    ];
    let cards = input
        .iter()
        .map(|bytes| serde_json::from_slice::<Value>(bytes).unwrap())
        .collect::<Vec<_>>();
    let bytes = record_scripted_game(&input, u64::MAX).expect("record native match");
    let replay = ReplayLog::decode(&bytes).expect("decode native match");
    println!(
        "{}",
        json!({"cards":cards,"bytes":bytes,"hashes":replay.state_hashes})
    );
}
