// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { Pack } from "./pack";

export async function parseDeckList(text: string, pack: Pack): Promise<{ name: string; deck: Deck; warnings: string[] }> {
  const { default: init, parseDeckListJson } = await import("@fineprint/wasm");
  await init();
  try {
    return JSON.parse(parseDeckListJson(text, JSON.stringify(pack.cards ?? {})));
  } catch (error) {
    throw new Error(String(error));
  }
}
