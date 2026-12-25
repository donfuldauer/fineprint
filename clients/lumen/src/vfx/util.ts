// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, Vector3 } from "three";
import type { ManaColor } from "../contracts";

/* ---------------------------------------------------------------- math -- */

export const clamp01 = (x: number) => (x < 0 ? 0 : x > 1 ? 1 : x);
export const lerp = (a: number, b: number, k: number) => a + (b - a) * k;
/** 0..1 progress of x between a and b. */
export const part = (x: number, a: number, b: number) => clamp01((x - a) / (b - a));
export const smooth = (k: number) => k * k * (3 - 2 * k);
export const outCubic = (k: number) => 1 - (1 - k) ** 3;
export const outQuint = (k: number) => 1 - (1 - k) ** 5;
export const outExpo = (k: number) => (k >= 1 ? 1 : 1 - 2 ** (-10 * k));
export const inCubic = (k: number) => k ** 3;
export const inQuart = (k: number) => k ** 4;
export const inOut = (k: number) => (k < 0.5 ? 4 * k ** 3 : 1 - (-2 * k + 2) ** 3 / 2);
export const outBack = (k: number, s = 1.7) => 1 + (s + 1) * (k - 1) ** 3 + s * (k - 1) ** 2;
/** Rises to 1 at `peak`, falls back to 0 at 1. */
export const bump = (k: number, peak = 0.3) =>
  k < peak ? smooth(clamp01(k / peak)) : 1 - smooth(clamp01((k - peak) / (1 - peak)));

/** Small deterministic generator (mulberry32). Pictures of a moment are repeatable. */
export class Rand {
  constructor(private s = 0x1f2e3d4c) {}
  next = () => {
    this.s = (this.s + 0x6d2b79f5) | 0;
    let t = Math.imul(this.s ^ (this.s >>> 15), 1 | this.s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  range = (a: number, b: number) => a + (b - a) * this.next();
  sign = () => (this.next() < 0.5 ? -1 : 1);
  pick = <T>(list: readonly T[]): T => list[Math.floor(this.next() * list.length)];
  /** Uniform direction on the unit sphere. */
  unit(out: Vector3) {
    const y = this.range(-1, 1), a = this.next() * Math.PI * 2, r = Math.sqrt(1 - y * y);
    return out.set(Math.cos(a) * r, y, Math.sin(a) * r);
  }
}

/* -------------------------------------------------------------- colors -- */

/** An HDR color: a hex value pushed by an exposure factor. */
export const hdr = (hex: number, k = 1) => new Color(hex).multiplyScalar(k);

export interface Hue {
  /** Nearly white, very bright. */
  core: Color;
  /** The identity of the color, above the bloom threshold. */
  main: Color;
  /** Falling edge of a gradient. */
  deep: Color;
  /** A second accent that keeps the effect from being monochrome. */
  alt: Color;
  /** Unlit body color for solid matter (petals, leaves, smoke). */
  body: Color;
}
export type HueKey = ManaColor | "C" | "M";
export const HUES: Record<HueKey, Hue> = {
  W: { core: hdr(0xfff3cf, 3), main: hdr(0xffc95e, 2.3), deep: hdr(0xc66a1c, 1), alt: hdr(0xffb0a0, 1.6), body: hdr(0xfbe9cf) },
  U: { core: hdr(0xc4f1ff, 3), main: hdr(0x2f93ff, 2.8), deep: hdr(0x1436c8, 1.1), alt: hdr(0x45ffe6, 1.8), body: hdr(0x9fd4ff) },
  B: { core: hdr(0xe9c4ff, 2.6), main: hdr(0x8d3cf0, 2.6), deep: hdr(0x35106e, 1), alt: hdr(0xff3f86, 1.7), body: hdr(0x2a1840) },
  R: { core: hdr(0xffe6a8, 3.4), main: hdr(0xff5a1c, 3), deep: hdr(0xb5140a, 1), alt: hdr(0xffb02e, 2.4), body: hdr(0x5a2a20) },
  G: { core: hdr(0xeaffb0, 2.8), main: hdr(0x4fd84a, 2.2), deep: hdr(0x0c6a34, 0.9), alt: hdr(0xd8f05a, 1.8), body: hdr(0x5fa53c) },
  C: { core: hdr(0xf4f8ff, 2.6), main: hdr(0xa9bdd6, 1.9), deep: hdr(0x4a5a78, 0.9), alt: hdr(0xd9c9ff, 1.6), body: hdr(0xb9c4d0) },
  M: { core: hdr(0xfff0c0, 3), main: hdr(0xf0a92e, 2.5), deep: hdr(0x9c4a10, 1), alt: hdr(0xff7fb0, 1.6), body: hdr(0xe2b65b) },
};
export const hueOf = (colors: readonly ManaColor[] | undefined): Hue =>
  HUES[!colors?.length ? "C" : colors.length > 1 ? "M" : colors[0]] ?? HUES.C;

export const V = (x = 0, y = 0, z = 0) => new Vector3(x, y, z);

/* ---------------------------------------------------------------- glsl -- */

/** Prefix of every effect shader. Raw GLSL ES 3.00, so light changes never recompile it. */
export const GLSL = /* glsl */ `
precision highp float;
precision highp int;
precision highp sampler2D;
uniform mat4 modelMatrix, viewMatrix, projectionMatrix;
uniform vec3 cameraPosition;
uniform float uTime;
uniform sampler2D uNoise;
const float TAU = 6.2831853;
float hash1(float n) { return fract(sin(n * 127.1) * 43758.5453); }
float hash2(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
float sat(float x) { return clamp(x, 0.0, 1.0); }
vec4 nz(vec2 p) { return textureLod(uNoise, p, 0.0); }
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, s, -s, c); }
`;
