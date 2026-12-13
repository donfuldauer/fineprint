// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { defineConfig } from "@playwright/test";
const baseURL = "http://127.0.0.1:38713";
export default defineConfig({
  testDir: "tests",
  testMatch: "browser.spec.mjs",
  timeout: 180000,
  use: { baseURL },
  workers: 1,
  forbidOnly: true,
  outputDir: "target/results",
  reporter: "list",
  webServer: { command: "node tests/serve.mjs", url: baseURL },
  projects: ["chromium", "firefox", "webkit"].map((browserName) => ({
    name: browserName,
    use: { browserName },
  })),
});
