// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { defineConfig } from "vite";
import { resolve } from "node:path";

// Relative URLs let the same build run from any static host, from a sub-path and
// inside the desktop shell.
export default defineConfig(({ command }) => ({
  base: "./",
  worker: { format: "es" },
  build: {
    target: "es2022",
    chunkSizeWarningLimit: 1500,
    // The desktop shell only allows fonts from its own files.
    assetsInlineLimit: (file) => (/\.woff2?$/.test(file) ? false : undefined),
    rollupOptions: { input: { index: resolve(import.meta.dirname, "index.html") } },
  },
  // The lab page is a development tool and is never part of the build.
  server: command === "serve" ? { fs: { allow: ["../.."] } } : undefined,
}));
