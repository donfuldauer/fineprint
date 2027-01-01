// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import all from "./portraits.json";

/** A face that a player can wear. It belongs to Lumen, whatever cards are loaded. Both versions read portraits.json. */
export interface PortraitInfo {
  /** Also the slug of the illustration that tools/portraits.mjs cuts it from. */
  id: string;
  name: string;
}
export const PORTRAITS: readonly PortraitInfo[] = all;
const known = (id: string) => PORTRAITS.some((p) => p.id === id);
/** Slug of its picture. */
export const faceArt = (id: string) => (known(id) ? "face_" + id : "");

/** The first of these faces that nobody at the table wears yet, else any free one. */
export function freePortrait(wishes: readonly (string | undefined)[], taken: ReadonlySet<string>): string {
  const free = (id: string | undefined): id is string => !!id && !taken.has(id) && known(id);
  return wishes.find(free) ?? PORTRAITS.find((p) => free(p.id))?.id ?? PORTRAITS[0].id;
}
