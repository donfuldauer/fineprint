// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { BattlefieldInfo } from "../contracts";
import { info as meridian } from "./meridian";
import { info as neon } from "./neon";
import { info as vesper } from "./vesper";
import { info as ziggurat } from "./ziggurat";

export const BATTLEFIELDS: BattlefieldInfo[] = [ziggurat, vesper, neon, meridian];
