// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { MusicId, SfxName } from "../contracts";
import { hash, impulse, rng } from "./dsp";
import { renderNote, type InstrumentId } from "./instruments";
import { renderBed, renderSfx, renderSpeck, type Speck } from "./sfx";

/** One thing to synthesise. The same task always gives the same samples. */
export type Task =
  | { kind: "note"; inst: InstrumentId; midi: number }
  | { kind: "sfx"; name: SfxName; take: number; scene: MusicId }
  | { kind: "speck"; name: Speck; take: number; scene: MusicId }
  | { kind: "bed"; scene: MusicId }
  | { kind: "space"; name: "room" | "hall" };
export interface Rendered { channels: Float32Array[]; root: number; loop: boolean }

export const taskKey = (t: Task): string =>
  t.kind === "note" ? `note/${t.inst}/${t.midi}`
    : t.kind === "bed" ? `bed/${t.scene}`
      : t.kind === "space" ? `space/${t.name}`
        : `${t.kind}/${t.name}/${t.take}/${t.scene}`;

export function render(t: Task): Rendered {
  const r = rng(hash(taskKey(t)));
  if (t.kind === "note") {
    const { x, root, loop } = renderNote(t.inst, t.midi, r);
    return { channels: [x], root, loop };
  }
  const channels = t.kind === "sfx" ? renderSfx(t.name, t.scene, r)
    : t.kind === "speck" ? renderSpeck(t.name, t.take, t.scene, r)
      : t.kind === "bed" ? renderBed(t.scene, r)
        : impulse(t.name);
  return { channels, root: 1, loop: t.kind === "bed" };
}
