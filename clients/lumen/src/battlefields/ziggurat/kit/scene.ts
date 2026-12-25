// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  AdditiveBlending, BackSide, BufferAttribute, BufferGeometry, Color, DoubleSide, InstancedMesh, Matrix4, Mesh,
  MeshStandardMaterial, PlaneGeometry, Quaternion, ShaderMaterial, SphereGeometry, Vector3, Vector4,
  type IUniform, type Texture, type WebGLProgramParametersWithUniforms,
} from "three";
import { GLSL_NOISE, GLSL_UNPACK, SKY_VERTEX } from "./bake";
import type { WorldUniforms } from "./material";
import type { foliage } from "./material";
import type { World } from "./world";

/** Painted sky dome. */
export function dome(world: World, sky: string, uniforms: Record<string, IUniform> = {}) {
  const m = world.keep(new ShaderMaterial({
    side: BackSide, depthWrite: false, fog: false, uniforms: { uTime: world.uniforms.uTime, ...uniforms }, vertexShader: SKY_VERTEX,
    fragmentShader: `varying vec3 vDir; uniform float uTime;\n${GLSL_NOISE}${sky}
      void main() { gl_FragColor = vec4(sky(normalize(vDir)), 1.0);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  }));
  const mesh = world.mesh(new SphereGeometry(260, 48, 32), m, { cast: false, receive: false });
  mesh.renderOrder = -10;
  mesh.frustumCulled = false;
  return mesh;
}

export interface Spot { at: [number, number, number]; scale: number; yaw?: number; tint?: Color; tilt?: number }

/** Instanced foliage from one leaf geometry. */
export function scatter(world: World, geometry: BufferGeometry, leaf: ReturnType<typeof foliage>, spots: Spot[], cast = true): InstancedMesh {
  const mesh = new InstancedMesh(geometry, leaf.material, spots.length), m = new Matrix4(), q = new Quaternion(), e = new Quaternion();
  const up = new Vector3(0, 1, 0), right = new Vector3(1, 0, 0), white = new Color(1, 1, 1);
  spots.forEach((s, i) => {
    q.setFromAxisAngle(up, s.yaw ?? 0);
    if (s.tilt) q.multiply(e.setFromAxisAngle(right, s.tilt));
    mesh.setMatrixAt(i, m.compose(new Vector3(...s.at), q, new Vector3(s.scale, s.scale, s.scale)));
    mesh.setColorAt(i, s.tint ?? white);
  });
  mesh.customDepthMaterial = leaf.depth;
  mesh.castShadow = cast;
  mesh.receiveShadow = true;
  mesh.computeBoundingSphere();
  world.keep(geometry);
  world.keep(mesh);
  world.group.add(mesh);
  return mesh;
}

/** Flowing water with ripples, foam at the banks and sky reflections. */
export class Water {
  readonly material: MeshStandardMaterial;
  private ripples = Array.from({ length: 4 }, () => new Vector4(0, 0, -100, 0));
  private next = 0;
  constructor(private world: WorldUniforms, env: Texture, o: { deep: Color; shallow: Color; speed?: number }) {
    const m = new MeshStandardMaterial({ color: 0xffffff, roughness: 0.1, metalness: 0, envMap: env, envMapIntensity: 1.1 });
    m.onBeforeCompile = (s: WebGLProgramParametersWithUniforms) => {
      Object.assign(s.uniforms, world, { uRipple: { value: this.ripples }, uDeep: { value: o.deep }, uShallow: { value: o.shallow }, uSpeed: { value: o.speed ?? 0.12 } });
      s.vertexShader = s.vertexShader.replace("#include <common>", "#include <common>\nattribute vec4 flow; varying vec4 vFlow; varying vec3 vW;")
        .replace("#include <project_vertex>", "#include <project_vertex>\nvFlow = flow; vW = (modelMatrix * vec4(transformed, 1.0)).xyz;");
      s.fragmentShader = s.fragmentShader.replace("#include <common>", `#include <common>
          varying vec4 vFlow; varying vec3 vW; uniform sampler2D uDetail; uniform float uTime, uSpeed; uniform vec3 uDeep, uShallow, uSun; uniform vec4 uRipple[4]; uniform mat3 normalMatrix;
          ${GLSL_UNPACK} vec2 wSlope;`)
        .replace("#include <color_fragment>", /* glsl */ `
          {
            vec2 dir = vFlow.xy, q = vW.xz * 0.36;
            float a = fract(uTime * uSpeed), b = fract(uTime * uSpeed + 0.5), k = abs(a * 2.0 - 1.0);
            vec4 s0 = texture2D(uDetail, q - dir * a * 0.7), s1 = texture2D(uDetail, q - dir * b * 0.7 + 0.41);
            vec4 s2 = texture2D(uDetail, q * 2.7 - dir * uTime * uSpeed * 2.0);
            vec4 w = mix(s0, s1, k);
            wSlope = (unpackSlope(w.xy) * 0.35 + unpackSlope(s2.xy) * 0.10);
            float crest = 0.0;
            for (int i = 0; i < 4; i++) {
              vec2 d = vW.xz - uRipple[i].xy; float r = length(d), t = uTime - uRipple[i].z;
              if (t < 0.0 || t > 4.0) continue;
              float off = (r - t * 1.5) * 2.4, e = exp(-t * 1.3 - off * off) * uRipple[i].w * smoothstep(0.0, 0.25, r);
              float p = sin((r - t * 1.5) * 17.0);
              wSlope += d / max(r, 0.05) * p * e * 1.3; crest += p * e;
            }
            float bank = smoothstep(0.30, 0.02, vFlow.z), foam = smoothstep(0.74, 0.98, w.z * 0.55 + s2.z * 0.35 + bank * 0.26 + vFlow.w * 0.35 + crest * 0.25);
            vec3 c = mix(uDeep, uShallow, smoothstep(0.3, 0.75, w.w * 0.6 + bank * 0.5 + crest * 0.3));
            // Caustic net on the bed.
            float net = pow(clamp(1.0 - abs(s2.z - 0.52) * 2.0, 0.0, 1.0), 14.0);
            c += uShallow * net * 0.5;
            diffuseColor.rgb = mix(c, vec3(0.42, 0.50, 0.42), foam * 0.7);
          }`)
        .replace("#include <roughnessmap_fragment>", "float roughnessFactor = 0.09;")
        .replace("#include <normal_fragment_maps>", "normal = normalize(normalMatrix * normalize(vec3(-wSlope.x, 1.0, -wSlope.y)));");
    };
    m.customProgramCacheKey = () => "water";
    this.material = m;
  }
  ripple(x: number, z: number, strength = 1) {
    this.ripples[this.next].set(x, z, this.world.uTime.value, strength);
    this.next = (this.next + 1) % 4;
  }
  dispose() { this.material.dispose(); }
}

/** A strip of water: rectangle in xz. flow = direction, distance to bank, turbulence. */
export function channel(x0: number, x1: number, z0: number, z1: number, y: number, dir: [number, number], banks: { x0?: boolean; x1?: boolean; z0?: boolean; z1?: boolean }): BufferGeometry {
  const nx = Math.ceil((x1 - x0) * 2), nz = Math.ceil((z1 - z0) * 2);
  const g = new PlaneGeometry(x1 - x0, z1 - z0, nx, nz).rotateX(-Math.PI / 2).translate((x0 + x1) / 2, y, (z0 + z1) / 2);
  const pos = g.attributes.position, flow = new Float32Array(pos.count * 4);
  for (let i = 0; i < pos.count; i++) {
    const x = pos.getX(i), z = pos.getZ(i);
    let d = 1;
    if (banks.x0) d = Math.min(d, x - x0);
    if (banks.x1) d = Math.min(d, x1 - x);
    if (banks.z0) d = Math.min(d, z - z0);
    if (banks.z1) d = Math.min(d, z1 - z);
    flow.set([dir[0], dir[1], d, 0], i * 4);
  }
  g.setAttribute("flow", new BufferAttribute(flow, 4));
  return g;
}

/** Soft shafts of light through haze. Each is a quad along the light direction. */
export function shafts(world: World, dir: Vector3, list: { at: [number, number, number]; width: number; length: number; strength: number }[], color: Color) {
  const p: number[] = [], uv: number[] = [], k: number[] = [], index: number[] = [];
  const side = new Vector3().crossVectors(dir, new Vector3(0, 0.45, 1)).normalize(), v = new Vector3();
  list.forEach((s, i) => {
    for (const [a, b] of [[-1, 0], [1, 0], [1, 1], [-1, 1]]) {
      // Wider toward the ground.
      v.set(...s.at).addScaledVector(side, a * s.width * (1.2 - 0.45 * b)).addScaledVector(dir, b * s.length);
      p.push(v.x, v.y, v.z);
      uv.push(a, b);
      k.push(s.strength, i * 1.7);
    }
    index.push(i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3);
  });
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(p), 3));
  g.setAttribute("uv", new BufferAttribute(new Float32Array(uv), 2));
  g.setAttribute("k", new BufferAttribute(new Float32Array(k), 2));
  g.setIndex(index);
  const amount = { value: 1 };
  const m = world.keep(new ShaderMaterial({
    transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending, fog: false,
    uniforms: { uTime: world.uniforms.uTime, uSun: world.uniforms.uSun, uColor: { value: color }, uAmount: amount },
    vertexShader: "attribute vec2 k; varying vec2 vUv, vK; void main() { vUv = uv; vK = k; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: /* glsl */ `varying vec2 vUv, vK; uniform float uTime, uAmount; uniform vec3 uColor, uSun;
      ${GLSL_NOISE}
      void main() {
        float soft = pow(max(0.0, 1.0 - vUv.x * vUv.x), 2.0) * smoothstep(0.0, 0.45, vUv.y) * smoothstep(1.0, 0.7, vUv.y);
        float streak = 0.45 + 0.55 * vnoise(vec2(vUv.x * 4.0 + vK.y * 9.0, uTime * 0.12 + vK.y), 4096.0);
        float dust = 0.75 + 0.5 * vnoise(vec2(vUv.x * 6.0 + 20.0, vUv.y * 5.0 + uTime * 0.09) + 40.0, 4096.0);
        gl_FragColor = vec4(uColor * uSun * soft * streak * dust * vK.x * uAmount, 1.0);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  }));
  const mesh = world.mesh(g, m, { cast: false, receive: false });
  mesh.renderOrder = 4;
  mesh.frustumCulled = false;
  return { mesh, amount };
}

/** Falling water as a curtain. uv.y runs down. */
export function cascade(world: World, geometry: BufferGeometry, tint: Color): Mesh {
  const m = world.keep(new ShaderMaterial({
    transparent: true, depthWrite: false, side: DoubleSide, fog: false,
    uniforms: { uTime: world.uniforms.uTime, uTint: { value: tint }, uSun: world.uniforms.uSun },
    vertexShader: "varying vec2 vUv; void main() { vUv = uv; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: /* glsl */ `varying vec2 vUv; uniform float uTime; uniform vec3 uTint, uSun;
      ${GLSL_NOISE}
      void main() {
        float y = 1.0 - vUv.y, fall = y - uTime * 0.42;
        float n = vnoise(vec2(vUv.x * 16.0, fall * 5.0) + 90.0, 4096.0) * 0.5 + vnoise(vec2(vUv.x * 44.0, fall * 9.0 - uTime * 0.2) + 200.0, 4096.0) * 0.32
          + vnoise(vec2(vUv.x * 5.0, fall * 2.2) + 300.0, 4096.0) * 0.3;
        float edge = smoothstep(0.0, 0.14 + 0.05 * n, vUv.x) * smoothstep(1.0, 0.86 - 0.05 * n, vUv.x);
        float a = edge * smoothstep(0.30, 0.72, n + y * 0.12) * 0.85 + edge * 0.30;
        vec3 c = uTint * mix(0.55, 1.35, smoothstep(0.35, 0.85, n)) * uSun;
        a *= smoothstep(1.0, 0.86, y);
        gl_FragColor = vec4(c, a);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  }));
  const mesh = world.mesh(geometry, m, { cast: false, receive: false });
  mesh.renderOrder = 2;
  return mesh;
}
