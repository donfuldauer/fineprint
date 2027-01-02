// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, Deck, UpdateSummary } from "@fineprint/wasm";
import type { BattlefieldId, CardFace, CardStyle, ManaColor, Rarity } from "../contracts";
import type { DeckListing, Loadout } from "../ui/contract";
import { landColors, shownSide } from "./reading";

/** Presentation data that comes with a card database. Everything is optional for imports. */
export interface CardMeta {
  name?: string;
  description?: string;
  flavor?: string;
  cost?: string | null;
  types?: string[];
  typeLine?: string;
  power?: number | null;
  toughness?: number | null;
  keywords?: string[];
  colors?: ManaColor[];
  rarity?: Rarity;
  art?: string;
  signature?: string | null;
  sweep?: string | null;
  token?: boolean;
  land?: ManaColor | null;
  set?: string;
  mtgoId?: number;
  collectorNumber?: string;
  scryfallId?: string;
  arenaId?: number;
}
export interface Pack {
  formatId?: string;
  decks: DeckListing[];
  byFormat?: Record<string, DeckListing[]>;
  cards?: Record<string, CardMeta>;
  /** Device-local additions, never populated from a pack file. */
  saved?: Map<string, DeckListing[]>;
  /** Printed words of subtypes that the engine knows by other names. Learned from the engine and these cards. */
  kinds?: Record<string, string>;
  /** Supplied decks that the engine accepts, for formats that do not take them all. */
  fit?: Map<string, DeckListing[]>;
}
export interface Collection {
  label: string;
  database: Uint8Array;
  pack: Pack;
  showcase: boolean;
  /** The engine's receipt for this database, from this device alone. */
  receipt?: string | null;
  /** Names the decks saved for these cards. Updated cards keep the one that they had. */
  home?: string;
  /** Cards that this version of the engine can't use without an update. */
  aside?: number;
  /** A card update that still has to go into the database, and then what it changed. */
  update?: Uint8Array;
  changes?: UpdateSummary;
}

const COLORS: ManaColor[] = ["W", "U", "B", "R", "G"];
/** Longest name and text that a card shows. Anything longer is cut. */
const NAME = 256, TEXT = 4000;
const short = (v: unknown, max: number) => (typeof v === "string" ? v.slice(0, max) : "");

function deck(value: unknown): value is Deck {
  const d = value as Deck | undefined;
  const list = (v: unknown) => Array.isArray(v) && v.length <= 1000 &&
    v.every((e) => typeof e?.cardDefId === "string" && Number.isSafeInteger(e?.count) && e.count > 0);
  return !!d && list(d.main) && list(d.sideboard ?? []) &&
    (d.commandZone === undefined || (Array.isArray(d.commandZone) && d.commandZone.length <= 1000 && d.commandZone.every((c) => typeof c === "string")));
}
function metadata(source: unknown): CardMeta {
  const m = (source ?? {}) as CardMeta & { mtgo_id?: number };
  const strings = (value: unknown) => Array.isArray(value) ? value.slice(0, 64).map((t) => short(t, 80)).filter(Boolean) : [];
  const identifier = (n?: number) => typeof n === "number" && Number.isSafeInteger(n) && n > 0 ? n : undefined;
  return {
    name: short(m.name, NAME), description: short(m.description, TEXT), flavor: short(m.flavor, 512),
    cost: short(m.cost, 128), types: strings(m.types), typeLine: short(m.typeLine, 256),
    power: Number.isSafeInteger(m.power) ? m.power : null, toughness: Number.isSafeInteger(m.toughness) ? m.toughness : null,
    keywords: strings(m.keywords), colors: Array.isArray(m.colors) ? COLORS.filter((c) => m.colors!.includes(c)) : undefined,
    rarity: m.rarity && ["common", "uncommon", "rare", "mythic"].includes(m.rarity) ? m.rarity : "common",
    art: short(m.art, 60).replace(/[^a-z0-9_]/g, ""), signature: short(m.signature, 64) || null, sweep: short(m.sweep, 64) || null,
    token: m.token === true, land: m.land && COLORS.includes(m.land) ? m.land : null,
    set: short(m.set, 32), mtgoId: identifier(m.mtgoId ?? m.mtgo_id), arenaId: identifier(m.arenaId),
    collectorNumber: short(m.collectorNumber, 40), scryfallId: short(m.scryfallId, 64),
  };
}
/** Imported files are untrusted: check the shape, keep only what is understood. */
export function readPack(value: unknown): Pack {
  const data = value as Pack | null;
  const listings = (list: unknown): DeckListing[] => {
    if (!Array.isArray(list) || !list.length || list.length > 100) throw new Error("Choose a deck file with a decks array.");
    return list.map((d) => {
      if (typeof d?.name !== "string" || !deck(d.deck)) throw new Error("Each deck needs a name and main and sideboard lists.");
      return {
        id: typeof d.id === "string" ? d.id : undefined, name: short(d.name, 80), description: short(d.description, 300),
        colors: Array.isArray(d.colors) ? COLORS.filter((c) => d.colors.includes(c)) : undefined,
        hero: typeof d.hero === "string" ? d.hero : undefined,
        cover: typeof d.cover === "string" ? short(d.cover, 80) : undefined,
        deck: { ...d.deck, sideboard: d.deck.sideboard ?? [] },
      };
    });
  };
  if (!data || typeof data !== "object") throw new Error("This is not a deck file.");
  return {
    formatId: typeof data.formatId === "string" ? data.formatId : undefined,
    decks: listings(data.decks),
    byFormat: Object.fromEntries(Object.entries(data.byFormat ?? {}).map(([k, v]) => [k, listings(v)])),
    cards: data.cards && typeof data.cards === "object" && !Array.isArray(data.cards)
      ? Object.fromEntries(Object.entries(data.cards).map(([id, m]) => [id, metadata(m)]))
      : {},
  };
}

export const words = (id: string) =>
  id.replace(/^(test|demo|lumen)\./, "").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_.-]+/g, " ")
    .toLowerCase().replace(/\b\w/g, (c) => c.toUpperCase());
/** Name that the engine gives an object. Sample cards are named by their id. */
const spoken = (name: unknown) => { const s = short(name, NAME); return /^(test|demo|lumen)\./.test(s) ? words(s) : s; };
export const colorsOf = (cost: string) => COLORS.filter((c) => cost.includes(c));

/** Printed face from pack data alone, for menus. */
export function printed(id: string, pack: Pack, loadout?: Loadout): CardFace {
  const m = pack.cards?.[id] ?? {};
  const types = (m.types ?? []).map((t) => String(t).toUpperCase());
  const cost = short(m.cost, 60);
  const text = short(m.description, TEXT), typeLine = short(m.typeLine, 256);
  const made = types.includes("LAND") || m.land ? landColors(typeLine.split(/\s+/), text) : [];
  // A pack may name the color of a land that comes without text.
  if (!made.length && !text && m.land) made.push(m.land);
  const colors = m.colors ?? colorsOf(cost);
  return {
    id, name: short(m.name, NAME) || words(id), cost, colors, types,
    typeLine: typeLine || types.map((t) => t[0] + t.slice(1).toLowerCase()).join(" "),
    text, flavor: short(m.flavor, 300) || undefined,
    power: m.power ?? null, toughness: m.toughness ?? null, basePower: m.power ?? null, baseToughness: m.toughness ?? null,
    rarity: m.rarity ?? "common", art: short(m.art, 60).replace(/[^a-z0-9_]/g, "") || "",
    style: loadout?.styles[id] ?? defaultStyle(m), foil: loadout?.foils[id] ?? m.rarity === "mythic",
    landColors: made, token: !!m.token, set: short(m.set, 32).toUpperCase() || undefined,
  };
}
const defaultStyle = (m: CardMeta): CardStyle => (m.rarity === "mythic" ? "borderless" : "standard");

/** Subtypes of the front of a card, as printed. */
const printedKinds = (typeLine: string | undefined) => (typeLine ?? "").split(" // ")[0].split("—")[1]?.trim().split(/\s+/).filter(Boolean) ?? [];
/** A few cards that together show every printed subtype, those with the fewest first. */
export function kindSamples(pack: Pack): Record<string, string[]> {
  const samples: Record<string, string[]> = {}, seen = new Set<string>();
  const all = Object.entries(pack.cards ?? {}).map(([id, m]) => [id, printedKinds(m.typeLine)] as const).filter(([, kinds]) => kinds.length);
  for (const [id, kinds] of all.sort((a, b) => a[1].length - b[1].length)) {
    if (kinds.every((k) => seen.has(k))) continue;
    for (const k of kinds) seen.add(k);
    samples[id] = [...kinds];
  }
  return samples;
}

/** Current face of a visible object. Null while its identity is hidden. */
export function faceOf(view: CardView, pack: Pack, loadout?: Loadout): CardFace | null {
  const c = view.evaluatedCharacteristics;
  if (!view.cardDefId || !c) return null;
  const base = printed(view.cardDefId, pack, loadout);
  const extra = c as typeof c & { subtypes?: string[]; basePower?: number | null; baseToughness?: number | null };
  const types = c.cardTypes.map((t) => t.toUpperCase());
  const subtypes = extra.subtypes ?? [];
  // A land that lost its own abilities makes only what its land types say.
  const able = c.abilities.some((a) => a.kind !== "KEYWORD");
  const supertypes = base.typeLine.split("—")[0].match(/\b(Token|Basic|Legendary|Snow|World|Ongoing)\b/g) ?? [];
  // A card that shows its other side reads as that side.
  const side = shownSide(base.name, base.text, (c as { name?: string | null }).name ?? undefined);
  const turned = side.name !== base.name && !base.name.startsWith(side.name + " // ");
  const line = [[...supertypes, ...types.map((t) => t[0] + t.slice(1).toLowerCase())].join(" "), subtypes.map((s) => pack.kinds?.[s] ?? s).join(" ")].filter(Boolean).join(" — ");
  return {
    ...base,
    // A token that an effect defines isn't in the pack, and its id is only a hash.
    name: short(pack.cards?.[view.cardDefId]?.name, NAME) || spoken(c.name) || base.name,
    ...(turned ? side : {}),
    cost: base.cost || (c.manaCost ?? ""),
    colors: COLORS.filter((k) => c.colors.includes(k)),
    types: types.length ? types : base.types,
    // What it is now, which may differ from what is printed.
    typeLine: types.length ? line : base.typeLine,
    power: c.power, toughness: c.toughness,
    basePower: extra.basePower ?? base.basePower, baseToughness: extra.baseToughness ?? base.baseToughness,
    loyalty: (view.counters.loyalty as number | undefined) ?? (view.counters.LOYALTY as number | undefined) ?? null,
    landColors: types.includes("LAND") ? landColors(subtypes, able ? base.text : "") : [],
  };
}
/** Lines of an enlarged card that the engine does not carry out. Nothing for a hidden or face-down card (REQ-CORE-004). */
export const unreadOf = (view: CardView | undefined, unread: ReadonlyMap<string, string[]>): string[] =>
  (view?.cardDefId && view.evaluatedCharacteristics && !view.status?.faceDown && unread.get(view.cardDefId)) || [];
export const keywordsOf = (view: CardView) =>
  [...new Set((view.evaluatedCharacteristics?.abilities ?? []).map((a) => a.keyword).filter((k): k is string => typeof k === "string"))];

/** Battlefield that belongs to a deck, when it names one. */
export const homeOf = (d: DeckListing | undefined): BattlefieldId | undefined =>
  (["ziggurat", "vesper", "neon", "meridian"] as const).find((id) => id === d?.id);
