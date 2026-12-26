// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const target = "wasm32-unknown-unknown";
const options = { stdio: "inherit" };
const develop = process.argv.includes("--dev");
const profile = develop ? "debug" : "release";
const root = resolve(process.env.CARGO_TARGET_DIR ?? "../../target");
const file = resolve(root, target, profile, "fineprint_wasm.wasm");
mkdirSync("dist", { recursive: true });
execFileSync(
  "cargo",
  [
    "build",
    "--locked",
    "--target",
    target,
    "-p",
    "fineprint-wasm",
    ...(develop ? [] : ["--release"]),
  ],
  options,
);
execFileSync(
  "wasm-bindgen",
  [file, "--out-dir", "dist", "--out-name", "fineprint", "--target", "web"],
  options,
);
renameSync("dist/fineprint_bg.wasm", "dist/fineprint.wasm");
const glue = "dist/fineprint.js";
writeFileSync(
  glue,
  readFileSync(glue, "utf8").replaceAll("fineprint_bg.wasm", "fineprint.wasm"),
);
// Through node, because npm's `tsc` is a .cmd file on Windows, which execFile cannot start.
const tsc = fileURLToPath(new URL("node_modules/typescript/bin/tsc", import.meta.url));
execFileSync(process.execPath, [tsc, "-p", "tsconfig.json"], options);
