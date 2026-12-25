// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { existsSync } from "node:fs";
import { defineConfig } from "@playwright/test";

const baseURL = "http://127.0.0.1:38302";
// A prepared container may hold one Chromium that does not match the pinned Playwright.
const local = "/opt/pw-browsers/chromium";
// Machines without a graphics card render in software.
const launch = {
  chromium: {
    executablePath: existsSync(local) ? local : undefined,
    args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
  },
  firefox: { firefoxUserPrefs: { "webgl.force-enabled": true } },
  webkit: {},
};
export default defineConfig({
  testDir: "tests",
  timeout: 300_000,
  expect: { timeout: 60_000 },
  workers: 1,
  forbidOnly: true,
  use: { baseURL, viewport: { width: 1280, height: 720 }, screenshot: "only-on-failure" },
  reporter: "list",
  outputDir: "test-results",
  webServer: {
    command: "npm run preview -- --host 127.0.0.1 --port 38302 --strictPort",
    url: baseURL,
    reuseExistingServer: true,
  },
  projects: ["chromium", "firefox", "webkit"].map((browserName) => ({
    name: browserName,
    use: {
      browserName,
      // Firefox has no WebGL 2 without a display, so it opens a window where there is one.
      headless: !(browserName === "firefox" && process.env.DISPLAY),
      launchOptions: launch[browserName],
    },
  })),
});
