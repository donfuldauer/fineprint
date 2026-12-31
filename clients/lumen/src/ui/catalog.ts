// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Everything the deck builder knows about cards and decks, without any page around it: search, filters,
// order, the mana of a deck, basic lands and deck lists as text. ui/catalog.gd in Lumen Godot does the same.
import type { CardCatalog, Deck } from "@fineprint/wasm";
import type { CardFace, ManaColor } from "../contracts";

export const COLORS: ManaColor[] = ["W", "U", "B", "R", "G"];
const BIT: Record<string, number> = { W: 1, U: 2, B: 4, R: 8, G: 16, C: 32 };
const ANY = 31, NONE = 32;
export type Rows = Deck["main"];
export type Legality = "L" | "B" | "R" | "N";

/** One card, prepared for quick searches. */
export interface Entry {
  face: CardFace;
  id: string;
  /** In lower case and without accents, like the next two. */
  name: string;
  front: string;
  type: string;
  words: string;
  value: number;
  /** Bits of the printed colors. */
  colors: number;
  /** Bits for the color buttons: a land counts as the mana it makes, and a card without color as colorless. */
  shade: number;
  /** Printed colors, colors in the text and colors of made mana. */
  identity: number;
}

const fold = (s: string) => s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[\u2018\u2019]/g, "'");
const bits = (colors: readonly string[]) => colors.reduce((n, c) => n | (BIT[c] ?? 0), 0);
const symbols = (text: string) => [...text.matchAll(/\{([^{}\s]{1,6})\}/g)].map((m) => m[1].toUpperCase());

/** What a player reads on a card with two sides or two halves while there is little room. */
export const frontName = (name: string) => name.split(" // ")[0];
export const isLand = (face: CardFace) => face.types.includes("LAND");
export const isBasic = (face: CardFace) => isLand(face) && /^basic\b/i.test(face.typeLine);

/** Mana value of a printed cost. The halves of a spell count together, the back of any other card doesn't. */
export function manaValue(face: Pick<CardFace, "cost" | "types">): number {
  const halves = face.cost.split(" // ");
  const counted = face.types.some((t) => t === "INSTANT" || t === "SORCERY") ? halves : halves.slice(0, 1);
  return symbols(counted.join("")).reduce((n, s) => {
    const number = Number(s.split("/")[0]);
    return n + (Number.isFinite(number) ? number : /^[XYZ]$/.test(s) ? 0 : 1);
  }, 0);
}

export function entryOf(face: CardFace): Entry {
  const name = fold(face.name), type = fold(face.typeLine), colors = bits(face.colors), made = bits(face.landColors ?? []);
  return {
    face, id: face.id, name, front: frontName(name), type, words: name + "\n" + type + "\n" + fold(face.text),
    value: manaValue(face), colors, shade: colors || (made & ANY) || NONE,
    identity: colors | (made & ANY) | (bits(symbols(face.cost + face.text).join("").split("")) & ANY),
  };
}

/* ------------------------------------------------------------ typed search */

type Test = (e: Entry) => boolean;
/** What only the card database can tell. */
export interface Facts { legality(id: string, format: string): Legality | null; unread(id: string): boolean }
export interface Query {
  test: Test;
  /** Plain words, which also decide the order of the results. */
  phrase: string;
  /** Parts that make no sense, as typed. */
  odd: string[];
}

const COMPARE: Record<string, (a: number, b: number) => boolean> = {
  ":": (a, b) => a === b, "=": (a, b) => a === b, "!=": (a, b) => a !== b,
  "<": (a, b) => a < b, ">": (a, b) => a > b, "<=": (a, b) => a <= b, ">=": (a, b) => a >= b,
};
const RARITY = ["common", "uncommon", "rare", "mythic"];
const NAMED: Record<string, number> = { white: 1, blue: 2, black: 4, red: 8, green: 16, colorless: 0, c: 0 };
const PERMANENT = ["CREATURE", "ARTIFACT", "ENCHANTMENT", "LAND", "LUMINARY", "PLANESWALKER", "BATTLE"];
const IS: Record<string, (e: Entry, facts: Facts) => boolean> = {
  land: (e) => isLand(e.face), basic: (e) => isBasic(e.face), spell: (e) => !isLand(e.face),
  permanent: (e) => e.face.types.some((t) => PERMANENT.includes(t)), legendary: (e) => e.type.includes("legendary"),
  colorless: (e) => !e.colors, multicolor: (e) => count(e.colors) > 1, unread: (e, facts) => facts.unread(e.id),
};
const count = (mask: number) => { let n = 0; for (; mask; mask &= mask - 1) n++; return n; };
const KEYS: Record<string, string> = {
  name: "name", n: "name", type: "type", t: "type", text: "text", o: "text", oracle: "text", color: "color", c: "color", colour: "color",
  id: "id", identity: "id", mv: "mv", cmc: "mv", mana: "mv", pow: "pow", power: "pow", tou: "tou", toughness: "tou",
  r: "rarity", rarity: "rarity", s: "set", e: "set", set: "set", legal: "legal", f: "legal", format: "legal", banned: "banned", is: "is",
};

/** One `key:value`. Null when the value makes no sense. */
function keyed(key: string, op: string, value: string, facts: Facts): Test | null {
  const plain = op === ":" || op === "=";
  const compare = COMPARE[op], number = /^\d{1,4}$/.test(value) ? Number(value) : NaN;
  switch (key) {
    case "name": return plain ? (e) => e.name.includes(value) : null;
    case "type": return plain ? (e) => e.type.includes(value) : null;
    case "text": return plain ? (e) => e.words.slice(e.name.length + e.type.length + 2).includes(value) : null;
    case "mv": return Number.isNaN(number) ? null : (e) => compare(e.value, number);
    case "pow": return Number.isNaN(number) ? null : (e) => e.face.power !== null && compare(e.face.power, number);
    case "tou": return Number.isNaN(number) ? null : (e) => e.face.toughness !== null && compare(e.face.toughness, number);
    case "rarity": {
      const at = RARITY.findIndex((r) => r.startsWith(value));
      return at < 0 ? null : (e) => compare(RARITY.indexOf(e.face.rarity), at);
    }
    case "set": return plain ? (e) => fold(e.face.set ?? "") === value : null;
    case "is": {
      const test = IS[value];
      return Object.hasOwn(IS, value) && plain ? (e) => test(e, facts) : null;
    }
    case "legal": return plain ? (e) => ["L", "R"].includes(facts.legality(e.id, value) ?? "") : null;
    case "banned": return plain ? (e) => facts.legality(e.id, value) === "B" : null;
    default: {
      // Colors. "c:rg" holds both, "id:rg" fits into both.
      const part = (e: Entry) => key === "id" ? e.identity : e.colors;
      if (/^m(ulti(color(ed)?)?)?$/.test(value)) return plain ? (e) => count(part(e)) > 1 : null;
      if (!/^[wubrg]+$/.test(value) && !(value in NAMED)) return null;
      const mask = NAMED[value] ?? bits(value.toUpperCase().split(""));
      const inside: Test = (e) => !(part(e) & ~mask), around: Test = (e) => (part(e) & mask) === mask, equal: Test = (e) => part(e) === mask;
      if (op === "=" || (op === ":" && !mask)) return equal;
      if (op === "!=") return (e) => !equal(e);
      if (op === "<=" || (op === ":" && key === "id")) return inside;
      if (op === "<") return (e) => inside(e) && !equal(e);
      return op === ">" ? (e) => around(e) && !equal(e) : around;
    }
  }
}

/** Reads `t:goblin mv<=2 (c:r or c:g) -flying "draw a card"`. Never fails: what makes no sense is reported and skipped. */
export function readQuery(text: string, facts: Facts): Query {
  const whole = fold(text.trim()).replace(/\s+/g, " "), odd: string[] = [], bare: string[] = [];
  const parts = [...whole.matchAll(/(-(?=[^\s-]))?(?:(\()|(\))|(?:([a-z]+)(>=|<=|!=|[:=<>])(?=[^\s]))?(?:"([^"]*)"?|([^\s()"]+)))/g)];
  let at = 0, depth = 0;
  function any(): Test | null {
    const options: Test[] = [];
    for (;;) {
      const one = all();
      if (one) options.push(one);
      if (parts[at]?.[0] !== "or") break;
      at++;
    }
    return options.length > 1 ? (e) => options.some((t) => t(e)) : options[0] ?? null;
  }
  function all(): Test | null {
    const needed: Test[] = [];
    while (at < parts.length && parts[at][0] !== "or") {
      const [raw, not, open, close, word, op, quoted, plain] = parts[at];
      if (close) {
        if (depth) break;
        at++;
        continue;
      }
      at++;
      if (raw === "and") continue;
      let test: Test | null = null;
      if (open) {
        depth++;
        const before = bare.length;
        test = any();
        if (not) bare.length = before;
        depth--;
        if (parts[at]?.[3]) at++;
      } else {
        const value = quoted ?? plain, key = word && KEYS[word];
        if (key) {
          test = keyed(key, op, value, facts);
          if (!test) odd.push(raw);
        } else {
          const said = word ? word + op + value : value;
          if (!said) continue;
          if (!not) bare.push(said);
          test = (e) => e.words.includes(said);
        }
      }
      if (test) needed.push(not ? (e) => !test(e) : test);
    }
    return needed.length > 1 ? (e) => needed.every((t) => t(e)) : needed[0] ?? null;
  }
  const test = any() ?? (() => true);
  // A name may hold "or", brackets or a dash.
  const named = whole.length > 1 && whole !== bare.join(" ");
  return { test: named ? (e) => test(e) || e.name.includes(whole) : test, phrase: bare.length ? bare.join(" ") : "", odd };
}

/** How well plain words fit: the name itself, its start, a word of it, any part of it, the type, the text. */
export function fitOf(e: Entry, phrase: string): number {
  if (!phrase) return 0;
  if (e.name === phrase || e.front === phrase) return 0;
  const at = e.name.indexOf(phrase);
  if (at === 0) return /[a-z0-9]/.test(e.name[phrase.length]) ? 2 : 1;
  if (at > 0) return /[a-z0-9]/.test(e.name[at - 1]) ? 4 : 3;
  const parts = phrase.split(" ");
  if (parts.every((p) => e.name.includes(p))) return 5;
  return parts.every((p) => e.name.includes(p) || e.type.includes(p)) ? 6 : 7;
}

/* ------------------------------------------------------- filters and order */

export type Sort = "color" | "value" | "name" | "rarity";
export interface Filters {
  text: string;
  /** W U B R G, C for colorless and M for two or more. */
  colors: Set<string>;
  /** Only these colors, or at least one of them. */
  only: boolean;
  /** 7 stands for seven or more. */
  values: Set<number>;
  types: Set<string>;
  rarities: Set<string>;
  set: string;
  /** Leaves out what the format doesn't allow. */
  legal: boolean;
  /** Leaves out cards with unread lines. */
  read: boolean;
  sort: Sort;
}
export const noFilters = (): Filters => ({
  text: "", colors: new Set(), only: true, values: new Set(), types: new Set(), rarities: new Set(), set: "", legal: true, read: false, sort: "color",
});

const shadeOrder = (e: Entry) => isLand(e.face) ? 8 : count(e.colors) > 1 ? 6 : e.colors ? 1 + Math.log2(e.colors) : 7;
const ORDER: Record<Sort, (a: Entry, b: Entry) => number> = {
  color: (a, b) => shadeOrder(a) - shadeOrder(b) || a.value - b.value,
  value: (a, b) => Number(isLand(a.face)) - Number(isLand(b.face)) || a.value - b.value || shadeOrder(a) - shadeOrder(b),
  name: () => 0,
  rarity: (a, b) => RARITY.indexOf(b.face.rarity) - RARITY.indexOf(a.face.rarity) || shadeOrder(a) - shadeOrder(b) || a.value - b.value,
};
const byName = (a: Entry, b: Entry) => a.name < b.name ? -1 : a.name > b.name ? 1 : a.id < b.id ? -1 : 1;

/** All cards of a collection. */
export class Catalog {
  readonly entries = new Map<string, Entry>();
  readonly sets: string[];
  private orders = new Map<Sort, Entry[]>();
  private table: CardCatalog | null = null;

  constructor(faces: CardFace[]) {
    for (const face of faces) this.entries.set(face.id, entryOf(face));
    this.sets = [...new Set(faces.map((f) => f.set ?? "").filter(Boolean))].sort();
  }
  /** Legality and status arrive later than the cards. */
  learn(table: CardCatalog) { this.table = table; }
  get(id: string) { return this.entries.get(id); }

  /** Null when the database says nothing about the format. */
  legality = (id: string, format: string): Legality | null => {
    const at = this.table?.formats.indexOf(format) ?? -1;
    return at < 0 ? null : (this.table!.cards[id]?.[at] ?? "N") as Legality;
  };
  /** Does any card name this format? */
  judges(format: string) { return !!this.table?.formats.includes(format); }
  /** The engine doesn't read every line of the card. */
  unread = (id: string) => {
    const row = this.table?.cards[id];
    return !!row && !row.endsWith("F");
  };

  /** `identity` limits the cards to the colors of a leader, when legality counts. */
  find(filters: Filters, format: string, identity: number | null = null): { cards: Entry[]; odd: string[] } {
    let order = this.orders.get(filters.sort);
    if (!order) {
      const by = ORDER[filters.sort];
      order = [...this.entries.values()].filter((e) => !e.face.token && !e.face.types.includes("TOKEN")).sort((a, b) => by(a, b) || byName(a, b));
      this.orders.set(filters.sort, order);
    }
    const query = readQuery(filters.text, this);
    const wanted = bits([...filters.colors]), many = filters.colors.has("M"), judged = filters.legal && this.judges(format);
    const fits: Entry[][] = [[], [], [], [], [], [], [], []];
    for (const e of order) {
      if (many && count(e.shade & ANY) < 2) continue;
      if (wanted && (filters.only ? e.shade & ~wanted : !(e.shade & wanted))) continue;
      if (filters.values.size && (isLand(e.face) && !e.face.cost || !filters.values.has(Math.min(7, e.value)))) continue;
      if (filters.types.size && !e.face.types.some((t) => filters.types.has(t))) continue;
      if (filters.rarities.size && !filters.rarities.has(e.face.rarity)) continue;
      if (filters.set && e.face.set !== filters.set) continue;
      if (filters.read && this.unread(e.id)) continue;
      if (judged && !"LR".includes(this.legality(e.id, format) ?? "N")) continue;
      if (filters.legal && identity !== null && e.identity & ~identity) continue;
      if (query.test(e)) fits[fitOf(e, query.phrase)].push(e);
    }
    return { cards: fits.flat(), odd: query.odd };
  }

  /** What the format says about the cards of a deck. The deck stays playable, as in the import. */
  findings(deck: Deck, format: string): { id: string; text: string }[] {
    if (!this.judges(format)) return [];
    const counts = new Map<string, number>();
    for (const { cardDefId, count: n } of [...deck.main, ...deck.sideboard]) counts.set(cardDefId, (counts.get(cardDefId) ?? 0) + n);
    for (const id of deck.commandZone ?? []) if (!counts.has(id)) counts.set(id, 1);
    const out: { id: string; text: string }[] = [];
    for (const [id, n] of counts) {
      const rule = this.legality(id, format);
      if (rule === "B") out.push({ id, text: "Banned in this format." });
      else if (rule === "N") out.push({ id, text: "Not legal in this format." });
      else if (rule === "R" && n > 1) out.push({ id, text: "Restricted in this format: only one copy." });
    }
    return out;
  }
}

/* ------------------------------------------------------------------- decks */

export const total = (rows: Rows) => rows.reduce((n, row) => n + row.count, 0);

const GROUPS: [string, string][] = [
  ["CREATURE", "Creatures"], ["LAND", "Lands"], ["PLANESWALKER", "Planeswalkers"], ["LUMINARY", "Luminaries"], ["BATTLE", "Battles"],
  ["INSTANT", "Instants"], ["SORCERY", "Sorceries"], ["ARTIFACT", "Artifacts"], ["ENCHANTMENT", "Enchantments"],
];
const SHOWN = ["Creatures", "Planeswalkers", "Luminaries", "Battles", "Instants", "Sorceries", "Artifacts", "Enchantments", "Other cards", "Lands"];
export type Grouping = "type" | "value";
export interface Group { title: string; value?: number; rows: { entry: Entry | undefined; id: string; count: number }[] }

/** Rows of a pile in groups, each by mana value and then by name. */
export function grouped(rows: Rows, cards: Pick<Catalog, "get">, by: Grouping): Group[] {
  const groups = new Map<string, Group>();
  for (const { cardDefId: id, count: n } of rows) {
    const entry = cards.get(id), face = entry?.face, land = !!face && isLand(face);
    const title = by === "type" || !entry ? GROUPS.find(([t]) => face?.types.includes(t))?.[1] ?? "Other cards"
      : land && !face!.cost ? "Lands" : Math.min(7, entry.value) + (entry.value >= 7 ? " or more mana" : " mana");
    const group = groups.get(title) ?? { title, value: title === "Lands" || !entry ? undefined : Math.min(7, entry.value), rows: [] };
    group.rows.push({ entry, id, count: n });
    groups.set(title, group);
  }
  const place = (g: Group) => by === "type" ? SHOWN.indexOf(g.title) : g.value ?? 9;
  for (const g of groups.values()) g.rows.sort((a, b) => (a.entry?.value ?? 99) - (b.entry?.value ?? 99) || ((a.entry?.name ?? a.id) < (b.entry?.name ?? b.id) ? -1 : 1));
  return [...groups.values()].sort((a, b) => place(a) - place(b));
}

export interface Stats {
  /** Cards by mana value without the lands, 7 or more at the end. */
  curve: { creatures: number; others: number }[];
  /** Colored symbols in all costs. */
  needs: Record<ManaColor, number>;
  /** Lands that make each color. */
  makes: Record<ManaColor, number>;
  lands: number;
  creatures: number;
  others: number;
  /** Mean mana value of the cards that aren't lands. */
  average: number;
}
export function statsOf(rows: Rows, cards: Pick<Catalog, "get">): Stats {
  const none = () => ({ W: 0, U: 0, B: 0, R: 0, G: 0 });
  const out: Stats = { curve: Array.from({ length: 8 }, () => ({ creatures: 0, others: 0 })), needs: none(), makes: none(), lands: 0, creatures: 0, others: 0, average: 0 };
  let sum = 0;
  for (const { cardDefId, count: n } of rows) {
    const entry = cards.get(cardDefId);
    if (!entry) { out.others += n; continue; }
    const { face } = entry;
    for (const s of symbols(face.cost)) for (const c of COLORS) if (s.split("/").includes(c)) out.needs[c] += n;
    if (isLand(face)) {
      out.lands += n;
      for (const c of face.landColors ?? []) if (c !== "C") out.makes[c] += n;
      continue;
    }
    const kind = face.types.includes("CREATURE") ? "creatures" : "others";
    out[kind] += n;
    out.curve[Math.min(7, entry.value)][kind] += n;
    sum += entry.value * n;
  }
  out.average = sum / Math.max(1, out.creatures + out.others);
  return out;
}

/** The plainest basic land of each color: one that the deck already has, then one that the format allows. */
export function basicLands(cards: Catalog, deck: Deck, format: string): Partial<Record<ManaColor, Entry>> {
  const used = new Set([...deck.main, ...deck.sideboard].map((r) => r.cardDefId)), out: Partial<Record<ManaColor, Entry>> = {};
  const rank = (e: Entry) => [used.has(e.id) ? 0 : 1, "LR".includes(cards.legality(e.id, format) ?? "L") ? 0 : 1, e.type.length, e.name.length];
  for (const e of cards.entries.values()) {
    const [color, ...more] = e.face.landColors ?? [];
    if (!isBasic(e.face) || !color || color === "C" || more.length) continue;
    const other = out[color], a = rank(e), b = other && rank(other);
    const at = b ? a.findIndex((n, i) => n !== b[i]) : 0;
    if (!b || (at >= 0 ? a[at] < b[at] : e.id < other!.id)) out[color] = e;
  }
  return out;
}

/** How many basic lands of each color fill the deck up, shared out by the symbols in the costs. */
export function suggestLands(rows: Rows, cards: Catalog, size: number): Record<ManaColor, number> {
  const rest = rows.filter((r) => { const e = cards.get(r.cardDefId); return !e || !isBasic(e.face); });
  const { needs, makes, lands, creatures, others } = statsOf(rest, cards), spells = creatures + others;
  const target = size <= 40 ? Math.round(size * 0.425) : size <= 60 ? Math.round(size * 0.4) : Math.round(size * 0.37);
  const wanted = Math.max(0, Math.min(target, Math.max(size - spells, Math.round(size / 3))) - lands);
  // A color that other lands already make needs less help.
  const weight = COLORS.map((c) => needs[c] ? Math.max(needs[c] * 0.25, needs[c] - makes[c]) : 0), sum = weight.reduce((a, b) => a + b, 0);
  const out = { W: 0, U: 0, B: 0, R: 0, G: 0 };
  if (!sum) return out;
  const exact = weight.map((w) => w * wanted / sum);
  let left = wanted;
  COLORS.forEach((c, i) => { out[c] = Math.floor(exact[i]); left -= out[c]; });
  COLORS.map((_, i) => i).filter((i) => weight[i]).sort((a, b) => exact[b] % 1 - exact[a] % 1 || a - b).slice(0, left).forEach((i) => out[COLORS[i]]++);
  return out;
}

/** The deck as text that the import, and other programs, can read. */
export function deckText(name: string, deck: Deck, cards: Pick<Catalog, "get">, separate: boolean): string {
  const leaders = deck.commandZone ?? [], line = (id: string, n: number) => n + " " + (cards.get(id)?.face.name ?? id);
  const main = deck.main.map((r) => ({ ...r, count: r.count - (separate ? 0 : leaders.filter((id) => id === r.cardDefId).length) })).filter((r) => r.count > 0);
  const part = (title: string, rows: string[]) => rows.length ? title + "\n" + rows.join("\n") : "";
  const ordered = (rows: Rows) => grouped(rows, cards, "type").flatMap((g) => g.rows.map((r) => line(r.id, r.count)));
  const crowned = new Map<string, number>();
  for (const id of leaders) crowned.set(id, (crowned.get(id) ?? 0) + 1);
  return [name.trim() && "Name " + name.trim(), part("Commander", [...crowned].map(([id, n]) => line(id, n))), part("Deck", ordered(main)), part("Sideboard", ordered(deck.sideboard))]
    .filter(Boolean).join("\n\n") + "\n";
}

/** Colors of a deck in the usual order. */
export function deckColors(deck: Deck, cards: Pick<Catalog, "get">): ManaColor[] {
  const mask = [...deck.main.map((r) => r.cardDefId), ...deck.commandZone ?? []].reduce((n, id) => n | (cards.get(id)?.colors ?? 0), 0);
  return COLORS.filter((c) => mask & BIT[c]);
}
/** The colors that a leader allows, or null without one. */
export function leaderColors(deck: Deck, cards: Pick<Catalog, "get">): number | null {
  const found = (deck.commandZone ?? []).map((id) => cards.get(id)).filter((e) => !!e);
  return found.length ? found.reduce((n, e) => n | e.identity, 0) : null;
}
/** The card on the front of the deck: the chosen one, a leader, or the rarest and dearest spell. */
export function coverOf(deck: Deck, cards: Pick<Catalog, "get">, chosen?: string): CardFace | undefined {
  const has = (id?: string) => !!id && ([...deck.main, ...deck.sideboard].some((r) => r.cardDefId === id) || !!deck.commandZone?.includes(id));
  if (has(chosen) && cards.get(chosen!)) return cards.get(chosen!)!.face;
  const leader = deck.commandZone?.map((id) => cards.get(id)).find((e) => !!e);
  if (leader) return leader.face;
  return deck.main.map((r) => cards.get(r.cardDefId)).filter((e) => !!e)
    .sort((a, b) => Number(isLand(a.face)) - Number(isLand(b.face)) || RARITY.indexOf(b.face.rarity) - RARITY.indexOf(a.face.rarity) || b.value - a.value || byName(a, b))[0]?.face;
}
