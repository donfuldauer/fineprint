// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Offline play after the first visit. Hashed bundles never change, so they come from the
// cache. Everything else asks the network first and falls back to the last copy.
const CACHE = "lumen-v1";
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (e) => {
  const { request } = e;
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== location.origin) return;
  const hashed = url.pathname.includes("/assets/");
  const network = async () => {
    const response = await fetch(request);
    if (response.ok) {
      const copy = response.clone();
      e.waitUntil(caches.open(CACHE).then((c) => c.put(request, copy)));
    }
    return response;
  };
  e.respondWith((async () => {
    const saved = await caches.match(request, { ignoreSearch: request.mode === "navigate" });
    if (saved && hashed) return saved;
    try {
      return await network();
    } catch (error) {
      if (saved) return saved;
      throw error;
    }
  })());
});
