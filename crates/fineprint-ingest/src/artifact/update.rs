// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Writes a card update (REQ-ING-017): the definitions of a new database that older ones don't have.
//! Name every database that players may still have, so that one file serves all of them.

use super::{target, write_atomic};
use crate::import::read_capped;
use fineprint_core::api::artifact::{CardUpdate, MAX_DATABASE_BYTES};
use std::{ffi::OsString, io::Write, path::Path};

const USAGE: &str = "update --new <file.fpdb> --old <file.fpdb>... --out <file.fpup>";

fn read(path: &OsString) -> Result<Vec<u8>, String> {
    read_capped(Path::new(path), MAX_DATABASE_BYTES as u64)
        .map_err(|_| "cannot read a database".into())
}

fn run(args: &[OsString]) -> Result<String, String> {
    let (mut new, mut out, mut old) = (None, None, Vec::new());
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err(USAGE.into());
        };
        let before = match key.to_str() {
            Some("--new") => new.replace(value),
            Some("--out") => out.replace(value),
            Some("--old") => {
                old.push(value);
                None
            }
            _ => return Err(USAGE.into()),
        };
        if before.is_some() {
            return Err(USAGE.into());
        }
    }
    let (Some(new), Some(out), false) = (new, out, old.is_empty()) else {
        return Err(USAGE.into());
    };
    let out = target(Path::new(out))?;
    for path in old.iter().chain([&new]) {
        if target(Path::new(path)).ok().as_ref() == Some(&out) {
            return Err("the update would replace a database".into());
        }
    }
    let old = old.into_iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let old: Vec<&[u8]> = old.iter().map(Vec::as_slice).collect();
    let Some(bytes) = CardUpdate::between(&read(new)?, &old)? else {
        return Err("the new database has no other definitions".into());
    };
    let cards = CardUpdate::read(&bytes)?.len();
    write_atomic(&out, &bytes).map_err(|_| "cannot write the update")?;
    Ok(format!(
        "update written: {cards} definitions, {} bytes",
        bytes.len()
    ))
}

/// Runs the command. Exit codes: 0 success, 2 usage or input error.
pub fn run_update(args: &[OsString], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    match run(args) {
        Ok(summary) if writeln!(stdout, "{summary}").is_ok() => 0,
        Ok(_) => 2,
        Err(why) => {
            let _ = writeln!(stderr, "update: {why}");
            2
        }
    }
}
