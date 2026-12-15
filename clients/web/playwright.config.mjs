// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { defineConfig } from "@playwright/test";
const baseURL = "http://127.0.0.1:38301";
export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.mjs",
  timeout: 300_000,
  expect: { timeout: 45_000 },
  workers: 1,
  forbidOnly: true,
  use: { baseURL },
  reporter: "list",
  outputDir: "target/results",
  webServer: {
    command: "npm run preview -- --host 127.0.0.1 --port 38301 --strictPort",
    url: baseURL,
  },
  projects: ["chromium", "firefox", "webkit"].map((browserName) => ({
    name: browserName,
    use: { browserName },
  })),
});
