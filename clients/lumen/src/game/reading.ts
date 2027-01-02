// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Reads card text and the engine's labels. Nothing here needs a page or a match.
import type { ManaColor } from "../contracts";

/** Stands in for a card whose identity this viewer does not have. */
export const UNKNOWN = "a card you can't see";

export type Mana = ManaColor | "C";
const ORDER: Mana[] = ["W", "U", "B", "R", "G", "C"];
const BASIC: Record<string, ManaColor> = { plains: "W", island: "U", swamp: "B", mountain: "R", forest: "G" };
const NAMED: Record<string, Mana> = { white: "W", blue: "U", black: "B", red: "R", green: "G", colorless: "C" };

/** Every kind of mana a land makes, from its basic land types and the "Add" clauses of its text. */
export function landColors(subtypes: readonly string[], text: string): Mana[] {
  const found = new Set<Mana>();
  for (const s of subtypes) {
    const c = BASIC[s.toLowerCase()];
    if (c) found.add(c);
  }
  for (const [clause] of text.matchAll(/\badds?\b[^.\n]*/gi)) {
    for (const [, symbol] of clause.matchAll(/\{([^{}]*)\}/g))
      for (const part of symbol.toUpperCase().split("/")) if (ORDER.includes(part as Mana)) found.add(part as Mana);
    if (/\bany (one |single )?(color|type)\b|\bany combination of colors\b|\bof each color\b/i.test(clause))
      for (const c of ORDER) if (c !== "C") found.add(c);
    // "one red or green mana" in words.
    const names = Object.keys(NAMED).join("|");
    for (const [run] of clause.matchAll(new RegExp(`\\b(?:${names})\\b(?:(?:,| or| and)+ (?:${names})\\b)* mana\\b`, "gi")))
      for (const [name] of run.matchAll(new RegExp(names, "gi"))) found.add(NAMED[name.toLowerCase()]);
  }
  return ORDER.filter((c) => found.has(c));
}

/** Where a waiting trigger comes from, and what tells it apart from an equal one. */
export interface TriggerLabel {
  /** "OBJ_n" or "PLAYER_n". Null for a card that stays hidden. */
  source: string | null;
  ability: string;
  /** "OBJ_n" or "PLAYER_n", in the engine's order. */
  about: string[];
}
const reference = (kind: string, n: string) => (kind === "player" ? "PLAYER_" : "OBJ_") + n;
/** Reads "object 5 ability a1 with x=player 2". Null when the text is something else. */
export function parseTrigger(label: string): TriggerLabel | null {
  const m = /^(?:(object|player) (\d+)|hidden card) ability (\S+)(?: with (.+))?$/.exec(label);
  if (!m) return null;
  const about = [...(m[4] ?? "").matchAll(/=(player|object) (\d+)(?=,|$)/g)].map(([, kind, n]) => reference(kind, n));
  return { source: m[1] ? reference(m[1], m[2]) : null, ability: m[3], about };
}

export interface Ability { abilityId?: string; kind?: string; textSpan?: [number, number] | null; keyword?: string | null; grantedBy?: string | null }
const KIND_LINE: Record<string, RegExp> = {
  ACTIVATED: /^[^."]*:/,
  // "II, III — " starts the chapters of a story, which trigger too.
  TRIGGERED: /^(?:(?:[^.:—]*— ?)?(?:when|whenever|at)\b|[IVX]+(?:, [IVX]+)* — )/i,
};
/**
 * The printed line of an ability, found by its stable id and its place in the text. An ability
 * another card grants is not printed here. Empty when more than one line could be meant.
 */
export function abilityText(text: string, abilities: readonly Ability[], id: string): string {
  const lines = text.split("\n").map((l) => l.trim()).filter((l) => l.replace(/\([^()]*\)/g, "").trim());
  const own = abilities.filter((a) => !a.grantedBy);
  const wanted = own.find((a) => a.abilityId === id);
  if (!wanted) return "";
  const kind = wanted.kind?.toUpperCase() ?? "", shape = KIND_LINE[kind];
  /** Which part of the text the ability stands in, counted from the top. */
  const place = (list: Ability[]) => {
    const spans = list.map((a) => a.textSpan).filter((s): s is [number, number] => Array.isArray(s) && s.length === 2)
      .map(([a, b]) => [Number(a), Number(b)]).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const groups: [number, number][] = [];
    for (const [from, to] of spans) {
      const last = groups.at(-1);
      if (last && (from === last[0] || from < last[1])) last[1] = Math.max(last[1], to);
      else groups.push([from, to]);
    }
    const start = Number(wanted.textSpan?.[0]);
    return { count: groups.length, at: wanted.textSpan ? groups.findIndex(([from, to]) => start === from || (start > from && start < to)) : -1 };
  };
  if (shape) {
    const same = own.filter((a) => a.kind?.toUpperCase() === kind), fits = lines.filter((l) => shape.test(l));
    if (same.length === 1 && fits.length === 1) return fits[0];
    const { count, at } = place(same);
    if (at >= 0 && count === fits.length) return fits[at];
  }
  const { count, at } = place(own);
  const line = at >= 0 && count === lines.length ? lines[at] : "";
  return line && (!shape || shape.test(line)) ? line : "";
}

/**
 * The words of the chosen modes of a card. Each is given by its place in its list and the length of
 * the list. The words stand behind bullets, or behind
 * a plus and a price. Without exactly one list of that length only the number is certain.
 */
export function chosenModes(text: string, places: readonly (readonly [number, number])[]): string[] {
  const lists: string[][] = [];
  let open = false;
  for (const line of text.split("\n").map((l) => l.trim())) {
    const bullet = /^(?:•|\+ (?:\{[^{}]+\})+ —)\s*/.exec(line);
    if (bullet && !open) lists.push([]);
    if (bullet) lists.at(-1)!.push(line.slice(bullet[0].length));
    open = !!bullet;
  }
  return places.map(([at, count]) => {
    const fits = lists.filter((l) => l.length === count);
    return (fits.length === 1 ? fits[0][at] : undefined) ?? `Option ${at + 1}`;
  });
}

/** Text without its reminders in parentheses. */
export const brief = (text: string) => text.replace(/ ?\([^()]*\)/g, "").trim();
const rows = (text: string) => text.split("\n").map((l) => brief(l)).filter(Boolean);
const upper = (text: string) => text.slice(0, 1).toUpperCase() + text.slice(1);

/** Name and text of the side that a card shows now. A card with one side keeps both. */
export function shownSide(name: string, text: string, now: string | undefined): { name: string; text: string } {
  const names = name.split(" // "), texts = text.split(/\n\/\/\n/), at = names.indexOf(now ?? "");
  if (at < 0 || names.length < 2) return { name, text };
  return { name: names[at], text: texts.length === names.length ? texts[at].trim() : text };
}

/** What an ability for mana makes, from the id that the engine offers it under. Empty for other ids. */
export function madeMana(id: string): string {
  const land = /^intrinsic:(\w+)$/.exec(id);
  if (land) return BASIC[land[1].toLowerCase()] ? `Add {${BASIC[land[1].toLowerCase()]}}` : "";
  const made = /(?:\.mana\.|^token\d*:)([wubrgc]+)$/i.exec(id);
  return made ? "Add " + [...made[1].toUpperCase()].map((c) => `{${c}}`).join("") : "";
}

/**
 * The printed line behind an extra or another cost that the engine names by an ability id or a
 * keyword. Two lines when the player pays one cost or the other: first the one that is added.
 */
export function costLines(text: string, abilities: readonly Ability[], label: string): string[] {
  const all = rows(text), own = /^ADDITIONAL\.(\S+)$/.exec(label);
  const extra = /^as an additional cost to cast this spell, (?:you may )?/i;
  if (own) {
    const line = brief(abilityText(text, abilities, own[1])) || all.find((l) => extra.test(l)) || "";
    return [upper(line.replace(extra, "").replace(/\.$/, "")) || "Pay the additional cost"];
  }
  const either = /^(.+) \(otherwise (.+)\)$/.exec(label);
  if (either) {
    const line = all.find((l) => extra.test(l))?.replace(extra, "").replace(/\.$/, "") ?? "";
    const parts = line.split(" or ");
    // Only a line with one "or" tells for certain which half is which.
    return (parts.length === 2 ? parts : [either[1], either[2]]).map(upper);
  }
  if (!/^[A-Z][A-Z_]+$/.test(label)) return [label];
  const word = label.toLowerCase().replace(/_/g, "[ -]");
  const line = all.find((l) => new RegExp(`^${word}\\b`, "i").test(l));
  return [line ?? upper(label.toLowerCase().replace(/_/g, " "))];
}

const COLOR_NAME: Record<string, string> = { W: "white", U: "blue", B: "black", R: "red", G: "green", C: "colorless" };
/** Words for the offered modes: colors for mana, printed lines for ids, and everything else as it is. */
export function modeWords(text: string, labels: readonly string[], places: readonly (readonly [number, number])[] | undefined): string[] {
  const lines = places?.length === labels.length ? chosenModes(text, places) : [];
  return labels.map((label, i) => {
    if (/^[WUBRGC]+$/.test(label)) {
      const colors = [...label];
      return colors.map((c) => `{${c}}`).join("") + " " + upper([...new Set(colors)].map((c) => COLOR_NAME[c]).join(" and "));
    }
    const id = /^\S*\.m(\d+)$/.exec(label);
    // "TAP" and "counters" are words of the engine.
    return id ? lines[i] ?? `Option ${Number(id[1]) + 1}` : upper(/^[A-Z_]+$/.test(label) ? label.toLowerCase().replace(/_/g, " ") : label);
  });
}

/** The lines that say how a card enters. */
export const enterLines = (text: string) => rows(text).filter((l) => /\benters?\b/i.test(l) && !/^(when|whenever)\b/i.test(l)).join("\n");
/** The only triggered line of a text. Empty when there are several. */
export function onlyTrigger(text: string): string {
  const fits = rows(text).filter((l) => KIND_LINE.TRIGGERED.test(l));
  return fits.length === 1 ? fits[0] : "";
}
