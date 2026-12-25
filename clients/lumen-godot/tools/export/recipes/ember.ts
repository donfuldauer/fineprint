// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Companion } from "@lumen/contracts";
import type { Recipe } from "../page";
import { bake, names, settle, slim } from "./pets1";

export default {
  prepare(made) {
    bake(made as Companion, ["tail", "sneeze", "listen"]);
    settle(made as Companion);
    slim(made.group);
  },
  name: names(["Ground", "ground"], ["Eyes", "eyes"], ["Body", "fur"], ["Fire", "fire"]),
  alpha: { aSurf: 2 },
  order: ["aSurf", "aMask", "aFlame", "aRoot"],
  models: [{ file: "models/ember", nodes: ["root", "Body", "Fire"] }],
  pictures: (found) => [{ file: "textures/studio", texture: found.get("environment")! }],
} satisfies Recipe;
