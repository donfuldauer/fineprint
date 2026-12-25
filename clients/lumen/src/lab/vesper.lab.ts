// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { info } from "../battlefields/vesper";
import type { Lab } from "./main";
import { runWorld } from "./ziggurat.lab";

/** Same query as the ziggurat lab: cam, poke, react, cards, parts, log. */
export const run = (lab: Lab) => runWorld(info, lab);
