// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Quality, QualityTier } from "../contracts";

const TIERS: Record<QualityTier, Omit<Quality, "tier">> = {
  low: { dpr: 1, shadows: 0, bloom: false, ao: false, msaa: 0, particles: 0.35 },
  medium: { dpr: 1.25, shadows: 1024, bloom: true, ao: false, msaa: 0, particles: 0.7 },
  high: { dpr: 1.75, shadows: 2048, bloom: true, ao: false, msaa: 4, particles: 1 },
  ultra: { dpr: 2, shadows: 4096, bloom: true, ao: true, msaa: 4, particles: 1.4 },
};
export const TIER_ORDER: QualityTier[] = ["low", "medium", "high", "ultra"];

export function quality(tier: QualityTier): Quality {
  return { tier, ...TIERS[tier] };
}

/** A first guess from the hardware. The stage lowers it if frames are slow. */
export function guessTier(gl: WebGL2RenderingContext): QualityTier {
  const info = gl.getExtension("WEBGL_debug_renderer_info");
  const name = info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : "";
  if (/swiftshader|llvmpipe|softpipe|software|basic render/i.test(name)) return "low";
  const coarse = matchMedia("(pointer: coarse)").matches;
  if (coarse) return "medium";
  if (/intel|uhd|iris|mali|adreno|powervr/i.test(name)) return "medium";
  return "high";
}
