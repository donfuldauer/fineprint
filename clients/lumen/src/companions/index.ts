// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CompanionInfo } from "../contracts";
import { info as ember } from "./ember";
import { info as pip } from "./pip";
import { info as tock } from "./tock";
import { info as umbra } from "./umbra";

export const COMPANIONS: CompanionInfo[] = [ember, tock, pip, umbra];
