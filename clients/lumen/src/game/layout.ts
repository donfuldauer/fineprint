// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Quaternion, Vector3, type PerspectiveCamera } from "three";
import type { CardView, View } from "@fineprint/wasm";
import { flat, pose, type Pose } from "./motion";

/** Where everything lies on the table. Pure: same view in, same poses out. */
export interface Slot { pose: Pose; mode: "card" | "tile" }
export interface Seating {
  /** Seat at the near edge. */
  near: string;
  /** Others from left to right along the far edge. */
  far: string[];
  /** A window taller than wide gets a narrow, deep table, so cards stay large. */
  tall: boolean;
}
const WIDE = { half: 6.7, creatures: 1.36, others: 3.1, farCreatures: -1.12, farOthers: -3.02, stack: 4.1 };
const TALL = { half: 4.5, creatures: 1.55, others: 3.75, farCreatures: -1.35, farOthers: -3.6, stack: 3.1 };
export const isTall = (aspect: number) => aspect < 0.9;
const isType = (c: CardView, t: string) => !!c.evaluatedCharacteristics?.cardTypes.includes(t);

export function seating(view: View, viewer: string | null, tall: boolean): Seating {
  const ids = view.players.map((p) => p.playerId);
  const near = viewer && ids.includes(viewer) ? viewer : ids[0];
  const at = ids.indexOf(near);
  return { near, far: [...ids.slice(at + 1), ...ids.slice(0, at)], tall };
}

/** The strip of table that belongs to a seat. */
export function area(seat: string, s: Seating) {
  const HALF = (s.tall ? TALL : WIDE).half;
  if (seat === s.near) return { x: 0, half: HALF, near: true, scale: 1 };
  const n = Math.max(1, s.far.length), i = Math.max(0, s.far.indexOf(seat));
  const width = (HALF * 2) / n;
  return { x: -HALF + width * (i + 0.5), half: width / 2 - (n > 1 ? 0.15 : 0), near: false, scale: n > 1 ? Math.max(0.62, 1 - (n - 1) * 0.14) : 1 };
}
export function pile(seat: string, s: Seating, zone: "library" | "graveyard" | "exile" | "command"): Pose {
  const a = area(seat, s);
  const depth = { library: 0, graveyard: 1, exile: 2, command: 3 }[zone];
  // A tall table has no room at the sides, so piles lie in the corners behind the lands.
  if (s.tall && (a.near || s.far.length === 1)) return pose((a.near ? -3.75 : -4.1) + depth * 0.85, 0.08, a.near ? 5.55 : -5.5, 0.7, flat(a.near ? 0 : Math.PI));
  // One column between the rows and the raised edge of the table. A second one would lie under the edge.
  // The library stands tall and needs a wider gap, or it hides a part of the graveyard.
  if (a.near) return pose(7.75, 0.08, 3.42 - depth * 1.22 + (depth ? 0 : 0.13), 0.82);
  if (s.far.length === 1) return pose(-7.75, 0.08, -3.3 + depth * 1.22, 0.82, flat(Math.PI));
  return pose(a.x - a.half + 0.35 + depth * 0.62, 0.08, s.tall ? -5.2 : -4.55, 0.42, flat(Math.PI));
}
/** Where a seat's hand is held, for cards that come and go unseen. */
export function handPoint(seat: string, s: Seating): Vector3 {
  const a = area(seat, s);
  return a.near ? new Vector3(0, 4.2, 6.6) : new Vector3(a.x, 1.6, -7);
}

function row(count: number, x: number, half: number, size: number, gap: number) {
  const step = count > 1 ? Math.min(size + gap, (half * 2 - size) / (count - 1)) : 0;
  return Array.from({ length: count }, (_, i) => x + (i - (count - 1) / 2) * step);
}

export function arrange(view: View, s: Seating): Map<string, Slot> {
  const slots = new Map<string, Slot>(), ROW = s.tall ? TALL : WIDE;
  const board = view.zones.battlefield;
  const byId = new Map(board.map((c) => [c.objectId, c]));
  const attached = (c: CardView) => typeof c.attachedTo === "string" && byId.has(c.attachedTo);
  const tap = (c: CardView) => flat(c.status.tapped ? -0.24 : 0);
  for (const p of view.players) {
    const a = area(p.playerId, s);
    const own = board.filter((c) => c.controllerId === p.playerId && !attached(c));
    const creatures = own.filter((c) => isType(c, "CREATURE"));
    const lands = own.filter((c) => isType(c, "LAND") && !isType(c, "CREATURE"));
    const rest = own.filter((c) => !creatures.includes(c) && !lands.includes(c));
    // A young board gets larger cards.
    const big = (a.half > 4 ? Math.max(1.3, 1.62 - Math.max(0, creatures.length - 3) * 0.07) : 1.3) * a.scale;
    const size = Math.min(big, (a.half * 2) / Math.max(1, creatures.length) * 0.94);
    row(creatures.length, a.x, a.half, size, 0.2 * a.scale).forEach((x, i) => {
      const c = creatures[i];
      const push = (c.combatState as { attacking: string | null } | undefined)?.attacking ? (a.near ? -0.42 : 0.42) : 0;
      slots.set(c.objectId, { mode: "tile", pose: pose(x, push ? 0.42 : 0.16, (a.near ? ROW.creatures : ROW.farCreatures) + push, size, tap(c)) });
    });
    // Equal lands overlap in stacks so a long game still fits.
    const groups = new Map<string, CardView[]>();
    for (const c of lands) {
      const key = c.cardDefId ?? c.objectId;
      groups.set(key, [...(groups.get(key) ?? []), c]);
    }
    const small = (a.half > 4 ? Math.max(0.92, 1.14 - own.length * 0.012) : 0.92) * a.scale;
    const lap = Math.max(0.16, 0.44 - lands.length * 0.02) * a.scale;
    const cells: { width: number; cards: CardView[]; size: number; lap: number }[] =
      [...groups.values()].map((cards) => ({ cards, size: small, lap, width: small + lap * (cards.length - 1) }));
    for (const c of rest) cells.push({ cards: [c], size: small * 1.12, lap: 0, width: small * 1.12 });
    const gap = 0.24 * a.scale;
    const total = cells.reduce((n, c) => n + c.width + gap, -gap);
    const squeeze = Math.min(1, (a.half * 2) / Math.max(total, 0.01));
    let x = a.x - (total * squeeze) / 2;
    for (const cell of cells) {
      cell.cards.forEach((c, i) => {
        slots.set(c.objectId, { mode: "tile", pose: pose(x + (cell.size / 2 + i * cell.lap) * squeeze, 0.07 + i * 0.012, a.near ? ROW.others : ROW.farOthers, cell.size * Math.max(0.7, squeeze), tap(c)) });
      });
      x += (cell.width + gap) * squeeze;
    }
  }
  // Attachments fan out behind their host.
  const place = (c: CardView, depth: number): Slot | undefined => {
    const known = slots.get(c.objectId);
    if (known) return known;
    const host = byId.get(c.attachedTo as string);
    const base = host && depth < 8 ? place(host, depth + 1) : undefined;
    if (!base || !host) return undefined;
    const i = (host.attachments as string[] | undefined)?.indexOf(c.objectId) ?? 0;
    const p = base.pose.position, near = host.controllerId === s.near ? 1 : -1;
    const slot: Slot = { mode: "tile", pose: pose(p.x + 0.3 * base.pose.scale, Math.max(0.07, p.y - 0.05 - i * 0.015), p.z + near * (0.42 + i * 0.26) * base.pose.scale, base.pose.scale * 0.82, tap(c)) };
    slots.set(c.objectId, slot);
    return slot;
  };
  for (const c of board) if (attached(c)) place(c, 0) ?? slots.set(c.objectId, { mode: "tile", pose: pose(0, 0.1, 0.3) });
  // The stack stands to the right, facing the players, newest in front.
  view.zones.stack.forEach((c, i) => {
    const n = view.zones.stack.length - 1 - i;
    slots.set(c.objectId, { mode: "card", pose: pose(ROW.stack - i * 0.12, 3.1 + n * 0.12 - i * 0.34, 0.35 - i * 0.62, 1.72 - i * 0.12, tilt(0.1)) });
  });
  return slots;
}
/** Stands up toward the camera. */
export const tilt = (yaw = 0) => new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), -0.93).multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), -yaw));

const offset = new Vector3();
/** Hand fan in front of the camera. `focus` is the raised card, or -1. */
export function hand(camera: PerspectiveCamera, count: number, focus: number, options: { compact: boolean; tucked: boolean }): Pose[] {
  const distance = 9;
  const halfH = distance * Math.tan((camera.fov * Math.PI) / 360);
  const halfW = halfH * camera.aspect;
  const portrait = isTall(camera.aspect);
  const scale = (portrait ? 1.4 : options.compact ? 1.32 : 1.18);
  const room = Math.min(halfW * (portrait ? 1.42 : 0.86), 6.8);
  const step = count > 1 ? Math.min(scale * 0.86, room / (count - 1)) : 0;
  return Array.from({ length: count }, (_, i) => {
    const k = i - (count - 1) / 2;
    const spread = count > 1 ? k / ((count - 1) / 2) : 0;
    let x = k * step;
    if (focus >= 0 && i !== focus) x += Math.sign(i - focus) * step * 0.34 * Math.max(0, 1.6 - Math.abs(i - focus) * 0.5);
    const raised = i === focus;
    const y = -halfH + (options.tucked ? 0.05 : portrait ? 0.6 : 0.44) * scale - spread * spread * 0.16 * Math.min(1, count / 5);
    const size = raised ? scale * 1.5 : scale;
    offset.set(x, raised ? -halfH + size * 0.74 : y, -(raised ? distance - 1.1 : distance) + i * 0.05);
    // Moving toward the camera must not push the raised card off to the side.
    if (raised) offset.setX(x * ((distance - 1.1) / distance));
    const spin = raised ? 0 : -spread * 0.09 * Math.min(1, count / 4);
    const rotation = camera.quaternion.clone().multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), spin));
    return { position: offset.clone().applyMatrix4(camera.matrixWorld), rotation, scale: size };
  });
}
/** Index of the hand card under a pointer in normalized device coordinates. */
export function handHit(camera: PerspectiveCamera, count: number, focus: number, x: number, y: number, options: { compact: boolean; tucked: boolean }): number {
  if (!count) return -1;
  const poses = hand(camera, count, focus, options);
  const top = (p: Pose, edge: number) => new Vector3(0, edge * p.scale, 0).applyQuaternion(p.rotation).add(p.position).project(camera);
  if (focus >= 0 && focus < count) {
    const p = poses[focus], c = p.position.clone().project(camera);
    const w = Math.abs(new Vector3(0.5 * p.scale, 0, 0).applyQuaternion(p.rotation).add(p.position).project(camera).x - c.x);
    if (Math.abs(x - c.x) < w * 0.82 && y < top(p, 0.7).y) return focus;
  }
  const rest = hand(camera, count, -1, options);
  let best = -1, distance = Infinity;
  rest.forEach((p, i) => {
    const c = p.position.clone().project(camera);
    const w = Math.abs(new Vector3(0.5 * p.scale, 0, 0).applyQuaternion(p.rotation).add(p.position).project(camera).x - c.x);
    const d = Math.abs(x - c.x);
    if (d < w * 1.02 && y < top(p, 0.7).y && d < distance) {
      distance = d;
      best = i;
    }
  });
  return best;
}
