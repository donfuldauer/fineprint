// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  Color, DoubleSide, MeshDepthMaterial, MeshStandardMaterial, Vector2, Vector3, Vector4,
  type IUniform, type Texture, type WebGLProgramParametersWithUniforms,
} from "three";
import { GLSL_UNPACK } from "./bake";

/** Uniforms shared by every material of one world. */
export interface WorldUniforms {
  uTime: IUniform<number>;
  /** Strength of the breeze, 1 calm. */
  uWind: IUniform<number>;
  /** Accumulated wind travel, so gusts never make leaves jump. */
  uDrift: IUniform<number>;
  /** Multiplies direct light. */
  uSun: IUniform<Color>;
  uKeyDir: IUniform<Vector3>;
  /** Cheap extra lights for scenery materials: position and radius, color. */
  uLampPos: IUniform<Vector4[]>;
  uLampCol: IUniform<Color[]>;
  uDetail: IUniform<Texture | null>;
  uGobo: IUniform<Texture | null>;
  uGoboAmount: IUniform<number>;
  /** 0 a leaf canopy, 1 moonlight through tall windows. */
  uGoboKind: IUniform<number>;
}

export const LAMPS = 8;
export const worldUniforms = (): WorldUniforms => ({
  uTime: { value: 0 }, uWind: { value: 1 }, uDrift: { value: 0 }, uSun: { value: new Color(1, 1, 1) },
  uKeyDir: { value: new Vector3(0, 1, 0) },
  uLampPos: { value: Array.from({ length: LAMPS }, () => new Vector4(0, -100, 0, 1)) },
  uLampCol: { value: Array.from({ length: LAMPS }, () => new Color(0, 0, 0)) },
  uDetail: { value: null }, uGobo: { value: null }, uGoboAmount: { value: 0 }, uGoboKind: { value: 0 },
});

const LIGHT_PARS = /* glsl */ `
  uniform float uTime, uDrift, uGoboAmount, uGoboKind;
  uniform vec3 uSun, uKeyDir;
  uniform vec4 uLampPos[${LAMPS}];
  uniform vec3 uLampCol[${LAMPS}];
  uniform sampler2D uGobo;
  float dapple(vec3 p) {
    if (uGoboAmount <= 0.0) return 1.0;
    vec2 q = p.xz - uKeyDir.xz / max(uKeyDir.y, 0.2) * p.y;
    vec2 sway = vec2(sin(uDrift * 0.7 + q.y * 0.15), cos(uDrift * 0.53 + q.x * 0.12));
    if (uGoboKind > 0.5) {
      // Clouds pass the moon behind the tracery.
      float pane = texture2D(uGobo, q / vec2(26.0, 20.0) + 0.5, 1.0).r;
      float cloud = 0.88 + 0.12 * sin(uTime * 0.21 + q.x * 0.08) * sin(uTime * 0.13 + 1.0 + q.y * 0.05);
      return mix(1.0, (0.30 + 1.05 * pane) * cloud, uGoboAmount);
    }
    // Two leaf layers at different heights around a clearing that lets a broad pool of light in.
    float a = texture2D(uGobo, q * 0.034 + sway * 0.012, 1.5).r;
    float b = texture2D(uGobo, q.yx * 0.019 + 0.37 - sway.yx * 0.007, 3.0).r;
    vec2 pool = (q - vec2(-1.5, -0.8)) * vec2(0.115, 0.15);
    float open = smoothstep(0.0, 0.62, a) * smoothstep(-0.05, 0.42, b + 0.42 * exp(-dot(pool, pool)));
    return mix(1.0, 0.16 + 1.25 * open, uGoboAmount);
  }`;

// Runs right after the engine's own lights.
const LIGHT_APPLY = /* glsl */ `
  {
    vec3 sun = uSun * dapple(vWorldP);
    reflectedLight.directDiffuse *= sun;
    reflectedLight.directSpecular *= sun;
    for (int i = 0; i < ${LAMPS}; i++) {
      vec3 to = (viewMatrix * vec4(uLampPos[i].xyz, 1.0)).xyz - geometryPosition;
      float d2 = dot(to, to), r2 = uLampPos[i].w * uLampPos[i].w;
      if (d2 < r2) {
        float fade = 1.0 - d2 / r2;
        IncidentLight lamp;
        lamp.color = uLampCol[i] * fade * fade / (0.35 + d2);
        lamp.direction = normalize(to);
        lamp.visible = true;
        RE_Direct(lamp, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight);
      }
    }
  }`;

export interface TableMaps {
  /** sRGB color, alpha = metal. */
  albedo: Texture;
  /** Slope xy, roughness, occlusion. */
  relief: Texture;
  /** Glow mask, glow phase, wetness, spare. */
  glow: Texture;
  /** World units covered in x and z. */
  size: [number, number];
}

export interface SurfaceOptions {
  /** Repeats of the stone tile per unit. */
  scale?: number;
  relief?: number;
  roughness?: number;
  moss?: Color;
  /** 0..1: rain-wet upward faces. */
  wet?: number;
  env: Texture;
  envIntensity?: number;
  table?: TableMaps;
  uniforms?: Record<string, IUniform>;
  /** GLSL that returns the emission of the table for (glow maps, world position, color). */
  glow?: string;
}

/**
 * Stone, wood and metal in one material. Triplanar relief for everything that `Sculpt` builds,
 * plus the baked carving where `tuv.z` is set.
 */
export function surface(world: WorldUniforms, o: SurfaceOptions): MeshStandardMaterial {
  const m = new MeshStandardMaterial({
    vertexColors: true, roughness: o.roughness ?? 0.85, metalness: 0, envMap: o.env, envMapIntensity: o.envIntensity ?? 0.6,
  });
  const extra: Record<string, IUniform> = {
    ...world, ...o.uniforms, uScale: { value: o.scale ?? 0.5 }, uRelief: { value: o.relief ?? 1 },
    uMoss: { value: o.moss ?? new Color(0.1, 0.16, 0.04) }, uWet: { value: o.wet ?? 0 },
  };
  if (o.table) Object.assign(extra, {
    tAlbedo: { value: o.table.albedo }, tRelief: { value: o.table.relief }, tGlow: { value: o.table.glow },
    uSize: { value: new Vector2(...o.table.size) },
  });
  m.onBeforeCompile = (s: WebGLProgramParametersWithUniforms) => {
    Object.assign(s.uniforms, extra);
    s.vertexShader = s.vertexShader
      .replace("#include <common>", "#include <common>\nattribute vec3 fx; attribute vec3 tuv; varying vec3 vObjP, vObjN, vFx, vTuv, vWorldP;")
      .replace("#include <project_vertex>", "#include <project_vertex>\nvObjP = position; vObjN = normal; vFx = fx; vTuv = tuv; vWorldP = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", /* glsl */ `#include <common>
        ${o.table ? "#define TABLE" : ""}
        varying vec3 vObjP, vObjN, vFx, vTuv, vWorldP;
        uniform sampler2D uDetail;
        uniform float uScale, uRelief, uWet;
        uniform vec3 uMoss;
        uniform mat3 normalMatrix;
        ${GLSL_UNPACK}
        #ifdef TABLE
          uniform sampler2D tAlbedo, tRelief, tGlow;
          uniform vec2 uSize;
        #endif
        ${LIGHT_PARS}
        ${o.glow ?? "vec3 tableGlow(vec4 g, vec3 p, vec3 a) { return vec3(0.0); }"}`)
      .replace("#include <color_fragment>", /* glsl */ `#include <color_fragment>
        vec3 sGrad; float sRough = roughness, sMetal = vFx.x, sAo = 1.0; vec3 sGlow = diffuseColor.rgb * vFx.y;
        {
          vec3 n = normalize(vObjN), w = pow(abs(n), vec3(5.0));
          w /= w.x + w.y + w.z;
          vec3 q = vObjP * uScale;
          vec4 a = texture2D(uDetail, q.zy + 0.31), b = texture2D(uDetail, q.xz), c = texture2D(uDetail, q.xy + 0.67);
          vec2 ga = unpackSlope(a.xy), gb = unpackSlope(b.xy), gc = unpackSlope(c.xy);
          vec2 hv = a.zw * w.x + b.zw * w.y + c.zw * w.z;
          float plain = 1.0, still = 1.0;
          vec3 carve = vec3(0.0);
          #ifdef TABLE
            plain = 1.0 - vTuv.z;
            {
              // Sampled everywhere: a texture lookup inside a branch has no defined derivatives.
              vec2 uv = vTuv.xy / uSize + 0.5;
              vec4 al = texture2D(tAlbedo, uv), re = texture2D(tRelief, uv), gl = texture2D(tGlow, uv);
              vec2 sl = unpackSlope(re.xy);
              vec3 down = mix(vec3(0.0, 0.0, 1.0), vec3(0.0, -1.0, 0.0), smoothstep(0.6, 0.9, n.z));
              carve = (vec3(1.0, 0.0, 0.0) * sl.x + down * sl.y) * vTuv.z;
              diffuseColor.rgb = mix(diffuseColor.rgb, al.rgb * mix(0.86, 1.12, hv.x), vTuv.z);
              sMetal = mix(sMetal, al.a, vTuv.z);
              sRough = mix(sRough, re.z + (hv.x - 0.5) * 0.16, vTuv.z);
              sAo = mix(1.0, re.w, vTuv.z);
              still = mix(1.0, smoothstep(0.08, 0.42, re.z), vTuv.z);
              sGlow += tableGlow(gl, vWorldP, diffuseColor.rgb) * vTuv.z;
            }
          #endif
          sGrad = (vec3(0.0, ga.y, ga.x) * w.x + vec3(gb.x, 0.0, gb.y) * w.y + vec3(gc.x, gc.y, 0.0) * w.z) * uRelief;
          float metal = step(0.5, vFx.x);
          sGrad *= mix(1.0, 0.13, metal) * mix(0.42, 1.0, plain) * still;
          vec3 stone = diffuseColor.rgb * mix(0.52, 1.28, hv.x) * mix(0.8, 1.18, hv.y);
          // Dirt settles low in the grain, and rust and wear break up metal.
          stone = mix(stone, stone * vec3(0.72, 0.62, 0.5), smoothstep(0.55, 0.3, hv.x) * 0.6);
          diffuseColor.rgb = mix(diffuseColor.rgb, stone, plain * mix(1.0, 0.55, metal));
          sRough = mix(sRough, mix(roughness + (0.5 - hv.x) * 0.25, 0.3 + hv.y * 0.35, metal), plain);
          sAo *= mix(1.0, smoothstep(0.15, 0.6, hv.x) * 0.45 + 0.55, plain);
          float green = vFx.z * smoothstep(0.35, 0.62, n.y * 0.42 + (hv.y - 0.5) * 1.5 + (0.55 - hv.x) * 0.5 + vFx.z * 0.18);
          {
            vec4 f = texture2D(uDetail, (abs(n.y) > 0.5 ? q.xz : q.xy + q.zy) * 5.3);
            diffuseColor.rgb = mix(diffuseColor.rgb, uMoss * mix(0.45, 1.9, f.z) * mix(0.75, 1.3, hv.y), green);
            sRough = mix(sRough, 0.98, green);
            sGrad = mix(sGrad, vec3(unpackSlope(f.xy), 0.0).xzy * 1.6, green);
            sMetal *= 1.0 - green;
          }
          float wet = uWet * smoothstep(0.55, 0.95, n.y) * plain * (1.0 - metal);
          wet *= 0.35 + 0.65 * smoothstep(0.62, 0.38, hv.x);
          sRough = mix(sRough, 0.14, wet);
          sGrad = mix(sGrad, sGrad * 0.25, wet);
          diffuseColor.rgb *= 1.0 - 0.45 * wet;
          sGrad = sGrad + carve;
        }`)
      .replace("#include <roughnessmap_fragment>", "float roughnessFactor = clamp(sRough, 0.05, 1.0);")
      .replace("#include <metalnessmap_fragment>", "float metalnessFactor = sMetal;")
      .replace("#include <normal_fragment_maps>", /* glsl */ `
        {
          vec3 n = normalize(vObjN);
          normal = normalize(normalMatrix * normalize(n - (sGrad - n * dot(sGrad, n))));
        }`)
      .replace("#include <emissivemap_fragment>", /* glsl */ `
        {
          // Widen highlights where relief changes faster than the pixels, so carved stone never sparkles.
          vec3 dx = dFdx(normal), dy = dFdy(normal);
          roughnessFactor = sqrt(sqrt(min(1.0, pow(roughnessFactor, 4.0) + min(0.55, (dot(dx, dx) + dot(dy, dy)) * 0.7))));
        }
        totalEmissiveRadiance += sGlow;`)
      .replace("#include <lights_fragment_begin>", "#include <lights_fragment_begin>\n" + LIGHT_APPLY)
      .replace("#include <aomap_fragment>", `reflectedLight.indirectDiffuse *= sAo; reflectedLight.indirectSpecular *= sAo * sAo; reflectedLight.directDiffuse *= mix(1.0, sAo, 0.55); reflectedLight.directSpecular = min(reflectedLight.directSpecular * sAo, vec3(${o.table ? "0.55" : "1.6"}));`);
  };
  m.customProgramCacheKey = () => "surface" + (o.table ? "T" : "") + (o.glow ?? "");
  return m;
}

const SWAY_PARS = "#include <common>\nattribute vec3 bend; uniform float uTime, uWind, uDrift; varying vec3 vWorldP;\n";
const swayGlsl = (amount: number, rate: number) => /* glsl */ `#include <begin_vertex>
  {
    #ifdef USE_INSTANCING
      vec3 root = (modelMatrix * vec4(instanceMatrix[3].xyz, 1.0)).xyz;
      float size = length(instanceMatrix[1].xyz);
    #else
      vec3 root = modelMatrix[3].xyz + position * 0.4;
      float size = 1.0;
    #endif
    float ph = root.x * 0.8 + root.z * 0.6;
    float slow = sin(uDrift * ${rate.toFixed(2)} + ph) + 0.5 * sin(uDrift * ${(rate * 1.73).toFixed(2)} + ph * 2.3);
    float flutter = sin(uDrift * ${(rate * 5.1).toFixed(2)} + position.x * 7.0 + position.y * 5.0 + ph * 9.0);
    float b = bend.x * ${amount.toFixed(3)} * uWind;
    transformed += vec3(slow * 0.8 + 0.35, flutter * 0.22 - 0.12 * abs(slow), slow * 0.45) * b / max(size, 0.2);
  }`;

/** Leaves that sway and let sunlight through. The geometry comes from `Leaves`. */
export function foliage(world: WorldUniforms, o: { sway?: number; rate?: number; env: Texture; roughness?: number; through?: Color; envIntensity?: number }) {
  const sway = swayGlsl(o.sway ?? 0.1, o.rate ?? 0.9);
  const material = new MeshStandardMaterial({
    vertexColors: true, side: DoubleSide, roughness: o.roughness ?? 0.48, envMap: o.env, envMapIntensity: o.envIntensity ?? 0.5,
  });
  const through = { value: o.through ?? new Color(1, 1.1, 0.35) };
  material.onBeforeCompile = (s: WebGLProgramParametersWithUniforms) => {
    Object.assign(s.uniforms, world, { uThrough: through });
    s.vertexShader = s.vertexShader.replace("#include <common>", SWAY_PARS + "varying vec2 vLeaf;\n").replace("#include <begin_vertex>", sway + "\nvLeaf = bend.yz;")
      .replace("#include <project_vertex>", `#include <project_vertex>
        #ifdef USE_INSTANCING
          vWorldP = (modelMatrix * instanceMatrix * vec4(transformed, 1.0)).xyz;
        #else
          vWorldP = (modelMatrix * vec4(transformed, 1.0)).xyz;
        #endif`);
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vWorldP; varying vec2 vLeaf; uniform vec3 uThrough;\n" + LIGHT_PARS)
      .replace("#include <color_fragment>", /* glsl */ `#include <color_fragment>
        float side = abs(vLeaf.x), rib = 1.0 - smoothstep(0.02, 0.10, side);
        float vein = abs(fract(vLeaf.y * 8.0 - side * 1.3) - 0.5) * 2.0;
        float veins = smoothstep(0.80, 0.98, vein) * smoothstep(1.0, 0.7, side);
        diffuseColor.rgb *= 0.78 + 0.34 * vein * (1.0 - side * 0.5);
        diffuseColor.rgb += diffuseColor.rgb * (rib * 0.9 + veins * 0.45);
        diffuseColor.rgb *= mix(1.0, 0.72, smoothstep(0.86, 1.0, side));`)
      .replace("#include <lights_fragment_begin>", "#include <lights_fragment_begin>\n" + LIGHT_APPLY + /* glsl */ `
        #if NUM_DIR_LIGHTS > 0
          reflectedLight.directDiffuse += diffuseColor.rgb * uThrough * directionalLights[0].color * uSun * dapple(vWorldP)
            * (0.10 + 0.32 * saturate(dot(-geometryNormal, directionalLights[0].direction)));
        #endif`);
  };
  material.customProgramCacheKey = () => "leaf" + sway;
  const depth = new MeshDepthMaterial({ side: DoubleSide });
  depth.onBeforeCompile = (s: WebGLProgramParametersWithUniforms) => {
    Object.assign(s.uniforms, world);
    s.vertexShader = s.vertexShader.replace("#include <common>", SWAY_PARS.replace("varying vec3 vWorldP;", "")).replace("#include <begin_vertex>", sway);
  };
  depth.customProgramCacheKey = () => "leafdepth" + sway;
  return { material, depth };
}
