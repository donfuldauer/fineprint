// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, Vector2 } from "three";

/** Lift, gain, saturation, vignette, impact fringe and a trace of grain. Runs in linear HDR. */
export const GradeShader = {
  name: "LumenGrade",
  uniforms: {
    tDiffuse: { value: null },
    lift: { value: new Color(0, 0, 0) },
    gain: { value: new Color(1, 1, 1) },
    saturation: { value: 1 },
    vignette: { value: 0.35 },
    flash: { value: 0 },
    flashColor: { value: new Color(1, 1, 1) },
    time: { value: 0 },
    resolution: { value: new Vector2(1, 1) },
  },
  vertexShader: /* glsl */ `
    varying vec2 vUv;
    void main() { vUv = uv; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`,
  fragmentShader: /* glsl */ `
    uniform sampler2D tDiffuse;
    uniform vec3 lift, gain, flashColor;
    uniform float saturation, vignette, flash, time;
    uniform vec2 resolution;
    varying vec2 vUv;
    float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
    void main() {
      vec2 c = vUv - 0.5;
      float r = dot(c, c);
      vec3 col;
      if (flash > 0.002) {
        vec2 o = c * flash * 0.02 * (0.3 + r * 3.0);
        col = vec3(texture2D(tDiffuse, vUv - o).r, texture2D(tDiffuse, vUv).g, texture2D(tDiffuse, vUv + o).b);
      } else col = texture2D(tDiffuse, vUv).rgb;
      float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
      col = mix(vec3(luma), col, saturation);
      col = col * gain + lift * (1.0 - clamp(luma, 0.0, 1.0));
      col *= 1.0 - vignette * smoothstep(0.12, 0.62, r * 1.25);
      col += flashColor * flash * 0.22 * (1.0 - r);
      col += (hash(floor(vUv * resolution) + fract(time) * 61.0) - 0.5) * 0.006 * (0.4 + luma);
      gl_FragColor = vec4(max(col, 0.0), 1.0);
    }`,
};
