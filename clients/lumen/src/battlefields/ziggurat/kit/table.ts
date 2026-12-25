// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Texture, WebGLRenderer } from "three";
import type { QualityTier } from "../../../contracts";
import { bake } from "./bake";
import type { TableMaps } from "./material";

const WIDTH: Record<QualityTier, number> = { low: 1536, medium: 2048, high: 2560, ultra: 3584 };

/**
 * Bakes a carved table in two steps. `carve` is GLSL that defines
 * `vec4 carve(vec2 p)`: height in units and three masks at world (x, z). `paint` defines
 * `void paint(vec2 p, vec4 m, float cavity, float edge, float ao, out vec3 albedo, out float metal, out float rough, out vec3 glow)`.
 */
export function bakeTable(renderer: WebGLRenderer, tier: QualityTier, size: [number, number], carve: string, paint: string) {
  const width = Math.min(WIDTH[tier], renderer.capabilities.maxTextureSize), height = Math.round((width * size[1]) / size[0]);
  const place = `const vec2 SIZE = vec2(${size[0].toFixed(3)}, ${size[1].toFixed(3)});\n`;
  const high = bake(renderer, {
    width, height, half: true,
    fragment: place + carve + "void main() { gl_FragColor = carve((vUv - 0.5) * SIZE); }",
  });
  const second = (out: string, srgb: boolean, scale = 1) => bake(renderer, {
    width: Math.round(width * scale), height: Math.round(height * scale), srgb, anisotropy: 8, uniforms: { tHigh: { value: high.texture } },
    fragment: place + carve + paint + /* glsl */ `
      uniform sampler2D tHigh;
      float H(vec2 uv) { return texture2D(tHigh, uv).r; }
      void main() {
        vec2 px = 1.0 / vec2(${width.toFixed(1)}, ${height.toFixed(1)}), wx = px * SIZE;
        vec4 m = texture2D(tHigh, vUv);
        vec2 s = vec2(H(vUv + vec2(px.x, 0.0)) - H(vUv - vec2(px.x, 0.0)), H(vUv + vec2(0.0, px.y)) - H(vUv - vec2(0.0, px.y))) / (2.0 * wx);
        float near = 0.0, far = 0.0, occ = 0.0;
        for (int i = 0; i < 16; i++) {
          float a = float(i) * 2.39996, r = sqrt((float(i) + 0.5) / 16.0);
          vec2 d = vec2(cos(a), sin(a)) * r;
          near += H(vUv + d * 0.045 / SIZE);
          float h = H(vUv + d * 0.16 / SIZE);
          far += h; occ += clamp((h - m.r) / (0.02 + 0.12 * r), 0.0, 1.0);
        }
        near /= 16.0; far /= 16.0;
        float edge = sat((m.r - near) * 60.0), cavity = sat((far - m.r) * 26.0), ao = 1.0 - 0.75 * sat(occ / 9.0);
        vec3 albedo, glow; float metal, rough;
        paint((vUv - 0.5) * SIZE, m, cavity, edge, ao, albedo, metal, rough, glow);
        ${out}
      }`,
  });
  const albedo = second("gl_FragColor = vec4(albedo, metal);", true);
  const relief = second("gl_FragColor = vec4(packSlope(s), rough, ao);", false);
  const glow = second("gl_FragColor = vec4(glow, 1.0);", false, 0.5);
  high.dispose();
  const maps: TableMaps = { albedo: albedo.texture as Texture, relief: relief.texture as Texture, glow: glow.texture as Texture, size };
  return { maps, dispose() { albedo.dispose(); relief.dispose(); glow.dispose(); } };
}
