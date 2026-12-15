// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TEST-001. Run the full FP-103 sweep in the required release acceptance job.
#[path = "../tests/support/seed.rs"]
mod seed;

fn main() {
    let mut completed = 0;
    for seed in 0..10_000 {
        seed::play(seed);
        completed += 1;
    }
    assert_eq!(completed, 10_000);
    println!("{completed} seeded games completed");
}
