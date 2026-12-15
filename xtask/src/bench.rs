// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-NFR-009: phase comparison on the same synthetic load, using independent game runs.
use super::{DECKS, LABELS, build, load};
use fineprint_bot::DemoBot;
use fineprint_core::{
    api::{GameOverReason, IRulesEngine},
    choice::ChoiceType,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, time::Instant};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metrics {
    duel_ms: f64,
    reference_ms: f64,
    priority_per_second: f64,
    games_per_second: f64,
}

fn median(mut samples: [f64; 5]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[2]
}

fn recompute(dir: &Path, group: &str) -> Result<f64, String> {
    let path = dir.join(group).join("new/estimates.json");
    let file = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&file).map_err(|e| e.to_string())?;
    let ns = value["median"]["point_estimate"]
        .as_f64()
        .ok_or("missing Criterion median")?;
    Ok(ns / 1_000_000.)
}

fn measure(dir: &Path) -> Result<Metrics, String> {
    let duel_ms = recompute(dir, "duel_recompute_200")?;
    let reference_ms = recompute(dir, "full_recompute_200")?;
    let demo = build(DECKS, LABELS)?;
    let mut priority = [0.; 5];
    let mut games = [0.; 5];
    for (rate, throughput) in priority.iter_mut().zip(&mut games) {
        let mut engine = load(&demo.db)?;
        let mut bot = DemoBot::new(!1_u64);
        let mut count = 0_u32;
        let mut previous = None;
        let start = Instant::now();
        let id = engine
            .create_match(demo.config.clone(), 1)
            .map_err(|e| format!("{e:?}"))?;
        let result = engine
            .simulate_match(id, 16384, |q| {
                if previous.replace(q.request_id) != Some(q.request_id)
                    && q.choice_type == ChoiceType::PriorityAction
                {
                    count += 1;
                }
                bot.answer(q)
            })
            .map_err(|e| format!("{e:?}"))?;
        let seconds = start.elapsed().as_secs_f64();
        if !matches!(
            result.reason,
            GameOverReason::StateBasedAction | GameOverReason::Draw
        ) {
            return Err(format!("unexpected result: {result:?}"));
        }
        *rate = f64::from(count) / seconds;
        *throughput = 1. / seconds;
    }
    Ok(Metrics {
        duel_ms,
        reference_ms,
        priority_per_second: median(priority),
        games_per_second: median(games),
    })
}

impl Metrics {
    fn values(&self) -> [f64; 4] {
        [
            self.duel_ms,
            self.reference_ms,
            self.priority_per_second,
            self.games_per_second,
        ]
    }

    fn report(&self, baseline: Option<&Self>) -> Result<bool, String> {
        let current = self.values();
        let old = baseline.map(Self::values);
        let mut failed = false;
        println!("| Measure | Current | Phase baseline | Regression |");
        println!("|---|---:|---:|---:|");
        for (i, label) in [
            "Duel 200 (ms)",
            "Four players 200 (ms)",
            "Heartbeat (priority decisions/s)",
            "Bot games/s",
        ]
        .iter()
        .enumerate()
        {
            let x = current[i];
            let base = old.map_or(x, |b| b[i]);
            if ![x, base].iter().all(|v| v.is_finite() && *v > 0.) {
                return Err(format!("invalid value for {label}"));
            }
            if old.is_some() {
                let delta = if i < 2 { x - base } else { base - x };
                let regression = delta * 10. > base;
                failed |= regression;
                let flag = if regression { " ⚠" } else { "" };
                println!(
                    "| {label} | {x:.5} | {base:.5} | {:+.2}%{flag} |",
                    delta / base * 100.
                );
            } else {
                println!("| {label} | {x:.5} | — | initial |");
            }
        }
        Ok(failed)
    }
}

fn execute(args: &[String]) -> Result<bool, String> {
    let [root, out, rest @ ..] = args else {
        return Err("expected Criterion directory and output JSON".into());
    };
    let gate = matches!(rest,[_,flag] if flag=="--gate");
    if rest.len() > 1 && !gate {
        return Err("invalid bench arguments".into());
    }
    let old: Option<Metrics> = rest
        .first()
        .map(|path| {
            serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())
        })
        .transpose()?;
    let metrics = measure(Path::new(root))?;
    let regression = metrics.report(old.as_ref())?;
    fs::write(
        out,
        serde_json::to_vec_pretty(&metrics).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(gate && regression)
}

pub(crate) fn run(args: &[String]) -> u8 {
    match execute(args) {
        Ok(false) => 0,
        Ok(true) => {
            eprintln!("phase benchmark regression exceeded 10%");
            1
        }
        Err(e) => {
            eprintln!("bench: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_nfr_009_req_layer_005_medians_and_directions() {
        assert_eq!(median([9., 4., 8., 1., 3.]), 4.);
        let prior = Metrics {
            duel_ms: 10.,
            reference_ms: 20.,
            priority_per_second: 100.,
            games_per_second: 10.,
        };
        let mut now = Metrics {
            duel_ms: 11.,
            reference_ms: 22.,
            priority_per_second: 90.,
            games_per_second: 9.,
        };
        assert!(!now.report(None).unwrap());
        assert!(!now.report(Some(&prior)).unwrap());
        now.duel_ms = 11.01;
        assert!(now.report(Some(&prior)).unwrap());
        now.duel_ms = 5.;
        now.games_per_second = 8.99;
        assert!(now.report(Some(&prior)).unwrap());
        now.games_per_second = 0.;
        assert!(now.report(Some(&prior)).is_err());
        assert_eq!(run(&[]), 2);
    }
}
