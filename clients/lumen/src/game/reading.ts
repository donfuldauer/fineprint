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
  TRIGGERED: /^(?:[^.:—]*— ?)?(?:when|whenever|at)\b/i,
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
 * the list. The words stand behind bullets. Without exactly one list of that length only the number is certain.
 */
export function chosenModes(text: string, places: readonly (readonly [number, number])[]): string[] {
  const lists: string[][] = [];
  let open = false;
  for (const line of text.split("\n").map((l) => l.trim())) {
    const bullet = line.startsWith("•");
    if (bullet && !open) lists.push([]);
    if (bullet) lists.at(-1)!.push(line.slice(1).trim());
    open = bullet;
  }
  return places.map(([at, count]) => {
    const fits = lists.filter((l) => l.length === count);
    return (fits.length === 1 ? fits[0][at] : undefined) ?? `Option ${at + 1}`;
  });
}
