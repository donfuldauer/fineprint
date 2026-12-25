// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Same parameters as neon.lab.ts, for example m=meridian&cam=menu or m=meridian&poke=3@0.3
import { info } from "../battlefields/meridian";
import type { Lab } from "./main";
import { show } from "./neon.lab";

export const run = (lab: Lab) => show(info, lab);
