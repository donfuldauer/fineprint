// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Companion } from "@lumen/contracts";
import type { Recipe } from "../page";
import { bake, names, settle, slim } from "./pets1";

export default {
  prepare(made) {
    // The works turn all the time, faster with the channel "special".
    bake(made as Companion, ["spin", "wind_down", "preen"], ["gearA", "gearB", "gearC", "key"]);
    settle(made as Companion);
    slim(made.group);
  },
  name: names(["Ground", "ground"], ["Eyes", "eyes"], ["Body", "brass"]),
  alpha: { aSurf: 2 },
  order: ["aSurf", "aMask"],
  models: [{ file: "models/tock", nodes: ["root", "Body"] }],
  // The same little studio as Ember's.
  pictures: () => [],
} satisfies Recipe;
