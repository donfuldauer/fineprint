// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Gives the engine a fingerprint of its own sources. A receipt for a checked card database counts
//! only for the code that made it (`src/api/artifact/import.rs`), and nobody has to remember to
//! change a number.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let crates = Path::new("..");
    let mut all = Vec::new();
    for name in ["fineprint-base", "fineprint-dsl", "fineprint-core"] {
        for part in ["src", "data"] {
            let sources = crates.join(name).join(part);
            if sources.is_dir() {
                println!("cargo::rerun-if-changed={}", sources.display());
                files(&sources, &mut all)?;
            }
        }
    }
    all.sort();
    // FNV-1a, 128 bits: it has to tell versions apart, not to resist an attacker.
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut add = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u128::from(b)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
        }
    };
    for path in all {
        let text = fs::read(&path)?;
        add(path.to_string_lossy().replace('\\', "/").as_bytes());
        add(&[0]);
        // The line endings of a checkout make no other engine.
        add(&text.into_iter().filter(|&b| b != b'\r').collect::<Vec<_>>());
        add(&[0]);
    }
    add(env::var("CARGO_PKG_VERSION").unwrap_or_default().as_bytes());
    println!("cargo::rustc-env=FINEPRINT_ENGINE_FINGERPRINT={hash:032x}");
    Ok(())
}
