// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  DepthTexture, HalfFloatType, NearestFilter, ShaderMaterial, UnsignedIntType, Vector2, WebGLRenderTarget,
  Matrix4, type PerspectiveCamera, type Scene, type WebGLRenderer,
} from "three";
import { FullScreenQuad, Pass } from "three/addons/postprocessing/Pass.js";

/** Renders the scene, then grounds it with ambient occlusion computed from depth alone. */
export class OccludedRenderPass extends Pass {
  private target: WebGLRenderTarget;
  private quad: FullScreenQuad;
  private material: ShaderMaterial;

  constructor(private scene: Scene, private camera: PerspectiveCamera, samples: number, amount = 0.85) {
    super();
    const depth = new DepthTexture(1, 1, UnsignedIntType);
    depth.minFilter = depth.magFilter = NearestFilter;
    this.target = new WebGLRenderTarget(1, 1, { type: HalfFloatType, samples, depthTexture: depth });
    this.material = new ShaderMaterial({
      depthTest: false, depthWrite: false,
      uniforms: {
        tColor: { value: this.target.texture }, tDepth: { value: depth },
        inverse: { value: new Matrix4() }, project: { value: new Matrix4() },
        texel: { value: new Vector2() }, amount: { value: amount },
      },
      vertexShader: "varying vec2 vUv; void main(){ vUv = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
      fragmentShader: /* glsl */ `
        uniform sampler2D tColor, tDepth;
        uniform mat4 inverse, project;
        uniform vec2 texel;
        uniform float amount;
        varying vec2 vUv;
        vec3 place(vec2 uv) {
          vec4 p = inverse * vec4(vec3(uv, texture2D(tDepth, uv).x) * 2.0 - 1.0, 1.0);
          return p.xyz / p.w;
        }
        float noise(vec2 p) { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }
        void main() {
          vec4 color = texture2D(tColor, vUv);
          float d = texture2D(tDepth, vUv).x;
          if (d >= 1.0) { gl_FragColor = color; return; }
          vec3 p = place(vUv);
          vec3 r = place(vUv + vec2(texel.x, 0.0)) - p, l = p - place(vUv - vec2(texel.x, 0.0));
          vec3 u = place(vUv + vec2(0.0, texel.y)) - p, b = p - place(vUv - vec2(0.0, texel.y));
          vec3 n = normalize(cross(abs(r.z) < abs(l.z) ? r : l, abs(u.z) < abs(b.z) ? u : b));
          float reach = 0.42;
          float radius = clamp(reach * project[1][1] * 0.5 / -p.z, 0.002, 0.08);
          float turn = noise(gl_FragCoord.xy) * 6.2831853, sum = 0.0;
          for (int i = 0; i < 14; i++) {
            float k = (float(i) + 0.5) / 14.0, a = turn + float(i) * 2.3999632;
            vec2 o = vec2(cos(a) * texel.x / texel.y, sin(a)) * sqrt(k) * radius;
            vec3 v = place(vUv + o) - p;
            float len = length(v);
            sum += max(dot(n, v / max(len, 1e-4)) - 0.12, 0.0) * smoothstep(reach * 1.6, reach * 0.2, len);
          }
          float ao = 1.0 - clamp(sum / 14.0 * 2.2, 0.0, 1.0) * amount;
          // Light sources and glowing particles stay clean.
          float glow = smoothstep(0.7, 1.4, max(color.r, max(color.g, color.b)));
          gl_FragColor = vec4(color.rgb * mix(ao, 1.0, glow), color.a);
        }`,
    });
    this.quad = new FullScreenQuad(this.material);
    this.needsSwap = false;
  }

  override setSize(width: number, height: number) {
    this.target.setSize(width, height);
    this.material.uniforms.texel.value.set(1 / width, 1 / height);
  }

  override render(renderer: WebGLRenderer, _write: WebGLRenderTarget, read: WebGLRenderTarget) {
    renderer.setRenderTarget(this.target);
    renderer.clear();
    renderer.render(this.scene, this.camera);
    this.material.uniforms.inverse.value.copy(this.camera.projectionMatrixInverse);
    this.material.uniforms.project.value.copy(this.camera.projectionMatrix);
    renderer.setRenderTarget(this.renderToScreen ? null : read);
    this.quad.render(renderer);
  }

  override dispose() {
    this.target.dispose();
    this.material.dispose();
    this.quad.dispose();
  }
}
