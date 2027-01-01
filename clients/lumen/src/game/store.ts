// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { BattlefieldId, CardStyle, CompanionId, QualityTier, SleeveId } from "../contracts";
import { PORTRAITS } from "../portraits";
import type { Loadout, Settings } from "../ui/contract";

const KEY = "fineprint.lumen.v1";
const BATTLEFIELDS: BattlefieldId[] = ["ziggurat", "vesper", "neon", "meridian"];
const COMPANIONS: CompanionId[] = ["ember", "tock", "pip", "umbra"];
const SLEEVES: SleeveId[] = ["ember", "umbral", "prism", "gilded", "tidal", "static"];
const STYLES: CardStyle[] = ["standard", "borderless", "comic", "glass", "retro"];
const TIERS: QualityTier[] = ["low", "medium", "high", "ultra"];

export interface Saved { loadout: Loadout; settings: Settings }

const pick = <T>(list: readonly T[], value: unknown, or: T) => (list.includes(value as T) ? (value as T) : or);
const num = (v: unknown, min: number, max: number, or: number) =>
  typeof v === "number" && Number.isFinite(v) ? Math.min(max, Math.max(min, v)) : or;
const flag = (v: unknown, or: boolean) => (typeof v === "boolean" ? v : or);

/** Reads what an earlier visit stored. Every field is checked, because older versions may differ. */
export function restore(): Saved {
  let raw: { loadout?: Partial<Loadout>; settings?: Partial<Settings> } = {};
  try {
    raw = JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
  } catch {
    // Storage can be blocked or damaged. Defaults are fine.
  }
  const l = raw.loadout ?? {}, s = raw.settings ?? {};
  const v = (s.volumes ?? {}) as Partial<Settings["volumes"]>;
  const entries = (o: unknown) => Object.entries(o && typeof o === "object" ? o : {}).slice(0, 500);
  return {
    loadout: {
      name: (typeof l.name === "string" && l.name.trim().slice(0, 24)) || "Wayfarer",
      battlefield: pick([...BATTLEFIELDS, "auto"] as const, l.battlefield, "auto"),
      companion: l.companion === null ? null : pick(COMPANIONS, l.companion, "ember"),
      avatar: pick(PORTRAITS.map((p) => p.id), l.avatar, "ixaru"),
      sleeve: pick(SLEEVES, l.sleeve, "ember"),
      styles: Object.fromEntries(entries(l.styles).filter(([, x]) => STYLES.includes(x as CardStyle))) as Record<string, CardStyle>,
      foils: Object.fromEntries(entries(l.foils).filter(([, x]) => typeof x === "boolean")) as Record<string, boolean>,
      deck: num(l.deck, 0, 199, 0) | 0,
      bestOf: pick([1, 3] as const, l.bestOf, 1),
    },
    settings: {
      volumes: {
        master: num(v.master, 0, 1, 0.8), music: num(v.music, 0, 1, 0.55),
        effects: num(v.effects, 0, 1, 0.8), ambience: num(v.ambience, 0, 1, 0.5),
      },
      quality: pick([...TIERS, "auto"] as const, s.quality, "auto"),
      reducedMotion: flag(s.reducedMotion, matchMedia("(prefers-reduced-motion: reduce)").matches),
      textScale: num(s.textScale, 0.9, 1.4, 1),
      autoPass: flag(s.autoPass, true), autoTap: flag(s.autoTap, true),
      orderGraveyard: flag(s.orderGraveyard, false), stopOwnSpell: flag(s.stopOwnSpell, false), stopEndStep: flag(s.stopEndStep, false),
      speed: num(s.speed, 0.6, 1.6, 1), patternHalos: flag(s.patternHalos, false),
    },
  };
}
export function save(value: Saved) {
  try {
    localStorage.setItem(KEY, JSON.stringify(value));
  } catch {
    // A private window without storage still plays.
  }
}
